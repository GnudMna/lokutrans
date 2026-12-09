//! ポータブル更新の差し替えと、中断された更新の起動時の復元

#![expect(
    unsafe_code,
    reason = "実行ファイルのパス取得と名前付きミューテックス (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

mod payload;

use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, PROCESS_NAME_WIN32, QueryFullProcessImageNameW,
    SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{PCWSTR, PWSTR, w};

use super::UPDATE_WORK_DIR_NAME;
use super::error::UpdateError;
use super::paths::{PORTABLE_MARKER_FILE, find_portable_exe};
use super::system_exe::system32_exe;
use crate::APP_NAME;
use payload::{PayloadSwap, apply_payload, collect_payload_files};

const CLEANUP_PING_COUNT: u32 = 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROCESS_IMAGE_NAME_CHARS: usize = 32_768;

/// 更新プログラムが差し替え中であることを示すミューテックス名
///
/// 単一インスタンス用とは別の名前にし、差し替え中の印が新版の起動を妨げないようにする
const REPLACE_MUTEX: PCWSTR = if cfg!(debug_assertions) {
    w!("Local\\lokutrans-GnudMna-debug-update")
} else {
    w!("Local\\lokutrans-GnudMna-update")
};

// ======================================================================
// 差し替え中の印
// ======================================================================

/// 差し替え中であることを示すミューテックスの所有権
///
/// 生存中は起動した側が中断された更新の復元を行わない。ドロップでハンドルを閉じる
struct ReplaceLock(HANDLE);

impl ReplaceLock {
    /// 差し替え中の印を取得する
    ///
    /// # Returns
    /// * `Result<ReplaceLock, UpdateError>` - 取得した印
    ///
    /// # Errors
    /// 別の更新プログラムがすでに差し替え中の場合、またはミューテックスを作成できない場合
    fn acquire() -> Result<Self, UpdateError> {
        let handle = unsafe {
            // SAFETY: 名前は静的な NUL 終端文字列。セッション内の名前付きミューテックスで、既存があれば開いて返す
            CreateMutexW(None, false, REPLACE_MUTEX)
        }
        .map_err(|err| {
            log::warn!("差し替え中の印を作成できない: {err}");
            UpdateError::ReplaceLock
        })?;
        // 成功時も既存を開いた場合は最終エラーが ERROR_ALREADY_EXISTS になる
        // SAFETY: 引数のない最終エラーの取得で、直前の `CreateMutexW` の結果を読む
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: `handle` は直前に開いた有効なハンドルで、他に渡していない
            let _ = unsafe { CloseHandle(handle) };
            log::warn!("別の更新プログラムが差し替え中");
            return Err(UpdateError::ReplaceInProgress);
        }
        Ok(Self(handle))
    }
}

impl Drop for ReplaceLock {
    fn drop(&mut self) {
        // SAFETY: ハンドルはこの型が所有し、ここで一度だけ閉じる
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// 更新プログラムが差し替え中かを返す
///
/// # Returns
/// * `bool` - 実行中なら `true`
fn is_replace_in_progress() -> bool {
    let opened = unsafe {
        // SAFETY: 名前は静的な NUL 終端文字列で、既存のミューテックスを開くだけ
        OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, REPLACE_MUTEX)
    };
    match opened {
        Ok(handle) => {
            // SAFETY: `handle` は直前に開いた有効なハンドルで、ここで一度だけ閉じる
            let _ = unsafe { CloseHandle(handle) };
            true
        }
        Err(_) => false,
    }
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 差し替え元・先がポータブル更新の前提を満たすか検証する
///
/// 更新プログラムは、アプリへ終了を依頼する前にこれで確かめる
///
/// # Arguments
/// * `source_dir` - 展開ルート (新しい `lokutrans.exe` があるフォルダ)
/// * `install_dir` - 差し替え先
///
/// # Errors
/// 展開元が更新作業フォルダの外にある、差し替え先がポータブルフォルダではないなど
pub(crate) fn validate_portable(source_dir: &Path, install_dir: &Path) -> Result<(), UpdateError> {
    validate_replace_request(source_dir, install_dir)
}

/// 展開済みの配布物を実行フォルダへ反映する
///
/// アプリの終了後に更新プログラムから呼ぶ。失敗した場合は差し替え前の状態へ戻す
/// 差し替え中の印を持ち、その間に起動された旧版が退避を書き戻さないようにする
///
/// # Arguments
/// * `source_dir` - 展開ルート
/// * `install_dir` - 差し替え先
///
/// # Errors
/// 検証・差し替えのいずれかに失敗した場合
pub(crate) fn install_portable(source_dir: &Path, install_dir: &Path) -> Result<(), UpdateError> {
    validate_portable(source_dir, install_dir)?;
    let _lock = ReplaceLock::acquire()?;
    copy_portable_payload(source_dir, install_dir)
}

/// 中断されたポータブル更新の退避が残っていれば、起動時に整合した状態へ収める
///
/// 更新プログラムが差し替えの途中で強制終了されると、旧 exe と一部の新ファイルが混在したまま残る。
/// ポータブルでないとき、退避が無いとき、差し替えの実行中は何もしない
/// (実行中の退避は復元対象ではなく更新プログラムの作業中のもの)。
/// 失敗しても起動は止めず、結果をログに残して利用者へ通知する文言を返す
///
/// # Returns
/// * `Option<String>` - 利用者へ知らせる文言。知らせる必要が無ければ `None`
#[must_use]
pub fn recover_interrupted_portable_update() -> Option<String> {
    if !super::is_portable_mode() {
        return None;
    }
    if is_replace_in_progress() {
        log::info!("更新プログラムが差し替え中のため、中断された更新の復元を行わない");
        return None;
    }
    let install_dir = current_exe_dir().ok()?;
    recover_interrupted_update_at(&install_dir)
}

fn recover_interrupted_update_at(install_dir: &Path) -> Option<String> {
    let swap = PayloadSwap::new(install_dir, install_dir);
    match swap.recover_interrupted_update() {
        Ok(None | Some(false)) => None,
        Ok(Some(true)) => Some(
            "前回の更新が途中で中断されたため、更新前の状態へ戻しました。更新をやり直してください"
                .to_string(),
        ),
        Err(err) => {
            log::warn!("中断された更新の復元に失敗: {err}");
            Some(format!(
                "前回の更新が途中で中断され、元の状態へ戻せませんでした。\
                 アプリを正しく使えない場合は最新版を展開し直してください: {err}"
            ))
        }
    }
}

/// ポータブル更新の配布物をインストール先へコピーする
///
/// 上書き・削除する旧ファイルは `PORTABLE_BACKUP_DIR_NAME` へ退避してから差し替え、
/// 途中で失敗した場合は退避分を戻して更新前の状態へ巻き戻す。
/// 前回の更新で入れたファイルのうち、展開元に無いものだけを削除する
/// (`PORTABLE_MANIFEST_FILE_NAME` に記録。利用者が置いたファイルと `data` は残す)。
/// 前回の更新が巻き戻せずに残した退避があれば、先に差し替え先へ戻す。
/// 実行ファイルは最後に差し替えるため、途中で止まっても旧版は起動できる
///
/// # Arguments
/// * `source_dir` - 展開元
/// * `dest_dir` - 差し替え先
///
/// # Errors
/// コピーに失敗した場合。巻き戻し、または前回の退避の復元に失敗した場合は `UpdateError::RollbackFailed`
pub(crate) fn copy_portable_payload(source_dir: &Path, dest_dir: &Path) -> Result<(), UpdateError> {
    if !source_dir.is_dir() {
        return Err(UpdateError::SourceMissing);
    }
    if !dest_dir.is_dir() {
        log::warn!("差し替え先がディレクトリではない: {}", dest_dir.display());
        return Err(UpdateError::DestPrepare);
    }

    let source_files = collect_payload_files(source_dir, &UpdateError::SourceRead)?;

    let mut swap = PayloadSwap::new(source_dir, dest_dir);
    swap.recover_leftover_backup()?;
    let installed_files = swap.read_manifest();

    match apply_payload(&mut swap, &source_files, &installed_files) {
        Ok(()) => {
            swap.finish(&source_files);
            Ok(())
        }
        Err(err) => {
            log::warn!("ポータブル差し替えに失敗したため巻き戻す: {err}");
            if swap.rollback() {
                swap.discard_backup();
                Err(err)
            } else {
                Err(UpdateError::RollbackFailed {
                    backup_dir: swap.backup_root.display().to_string(),
                })
            }
        }
    }
}

fn validate_replace_request(source_dir: &Path, install_dir: &Path) -> Result<(), UpdateError> {
    let work_root = canonicalize_dir(&update_work_root()).map_err(|_| {
        log::warn!("更新作業フォルダが存在しない");
        UpdateError::SourceDirInvalid
    })?;
    let source = canonicalize_dir(source_dir).map_err(|_| {
        log::warn!("展開元を解決できない: {}", source_dir.display());
        UpdateError::SourceDirInvalid
    })?;
    let install = canonicalize_dir(install_dir).map_err(|_| {
        log::warn!("差し替え先を解決できない: {}", install_dir.display());
        UpdateError::InstallDirInvalid
    })?;

    if source == install {
        return Err(UpdateError::SameReplaceDirs);
    }
    if !is_strict_descendant(&source, &work_root) {
        log::warn!("展開元が更新作業フォルダの外: {}", source.display());
        return Err(UpdateError::SourceDirInvalid);
    }
    if is_path_under(&install, &work_root) {
        log::warn!("差し替え先が更新作業フォルダ配下: {}", install.display());
        return Err(UpdateError::InstallDirInvalid);
    }
    if find_portable_exe(&source).is_none() {
        log::warn!("展開元に lokutrans.exe が無い: {}", source.display());
        return Err(UpdateError::HelperExeMissing);
    }
    if !looks_like_portable_install(&install) {
        log::warn!(
            "差し替え先がポータブルフォルダではない: {}",
            install.display()
        );
        return Err(UpdateError::InstallDirInvalid);
    }

    Ok(())
}

/// 更新作業フォルダ (`%TEMP%` 直下) を返す
///
/// # Returns
/// * `PathBuf` - ダウンロード・展開・更新プログラムの複製を置くフォルダ
pub(crate) fn update_work_root() -> PathBuf {
    std::env::temp_dir().join(UPDATE_WORK_DIR_NAME)
}

/// 存在するフォルダの正規化したパスを返す
///
/// # Errors
/// フォルダでない、または正規化できない場合
pub(crate) fn canonicalize_dir(path: &Path) -> Result<PathBuf, UpdateError> {
    if !path.is_dir() {
        return Err(UpdateError::PathInvalid);
    }
    fs::canonicalize(path).map_err(|_| UpdateError::PathInvalid)
}

fn is_path_under(path: &Path, ancestor: &Path) -> bool {
    path.starts_with(ancestor)
}

/// `path` が `ancestor` の配下 (同じパスを除く) か
pub(crate) fn is_strict_descendant(path: &Path, ancestor: &Path) -> bool {
    is_path_under(path, ancestor) && path != ancestor
}

fn looks_like_portable_install(install_dir: &Path) -> bool {
    find_portable_exe(install_dir).is_some() && install_dir.join(PORTABLE_MARKER_FILE).is_file()
}

fn current_exe_dir() -> Result<PathBuf, UpdateError> {
    let exe = std::env::current_exe().map_err(|err| {
        log::warn!("実行ファイルパスの取得に失敗: {err}");
        UpdateError::ExePath
    })?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or(UpdateError::ExeDir)
}

fn path_to_string(path: &Path) -> Result<String, UpdateError> {
    path.to_str()
        .map(str::to_string)
        .ok_or(UpdateError::PathInvalid)
}

fn path_for_cmd_rmdir(path: &Path) -> Result<String, UpdateError> {
    let canonical = canonicalize_dir(path)?;
    let raw = path_to_string(&canonical)?;
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or(raw);
    if stripped
        .chars()
        .any(|ch| matches!(ch, '"' | '&' | '|' | '%' | '<' | '>' | '\r' | '\n'))
    {
        log::warn!("削除対象パスに不正な文字がある");
        return Err(UpdateError::PathInvalid);
    }
    Ok(stripped)
}

/// プロセスの実行ファイルのパスを返す
///
/// # Arguments
/// * `handle` - `PROCESS_QUERY_LIMITED_INFORMATION` 付きで開いたプロセスハンドル
///
/// # Returns
/// * `Option<PathBuf>` - 取得できない場合は `None`
pub(crate) fn process_image_path(handle: HANDLE) -> Option<PathBuf> {
    let mut buf = vec![0u16; PROCESS_IMAGE_NAME_CHARS];
    let mut size = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    // SAFETY: `handle` は `PROCESS_QUERY_LIMITED_INFORMATION` で開いた有効なハンドル。
    // `buf` は `size` 文字分の書き込み可能な領域で、API は `size` 以内にしか書かない
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &raw mut size,
        )
    }
    .ok()?;
    let len = usize::try_from(size).unwrap_or(0).min(buf.len());
    Some(PathBuf::from(OsString::from_wide(&buf[..len])))
}

/// 少し待ってからフォルダを消す `cmd.exe` を起動する
///
/// 呼び出したプロセスの終了後に、そのプロセスが使っていたフォルダを消すのに使う
///
/// # Arguments
/// * `dir` - 削除するフォルダ
pub(crate) fn schedule_dir_delete(dir: &Path) {
    let Ok(dir_str) = path_for_cmd_rmdir(dir) else {
        log::warn!(
            "更新一時フォルダの削除をスキップ (パス不正): {}",
            dir.display()
        );
        return;
    };
    let (cmd, ping) = match (system32_exe("cmd.exe"), system32_exe("PING.EXE")) {
        (Ok(cmd), Ok(ping)) => (cmd, ping),
        (Err(err), _) | (_, Err(err)) => {
            log::warn!("更新一時フォルダの削除をスキップ (コマンドのパス解決に失敗): {err}");
            return;
        }
    };
    // スクリプト内では引用符で囲まずに渡すため、区切りや特殊文字を含むパスは使わない
    let Some(ping_str) = ping.to_str().filter(|ping| {
        !ping
            .chars()
            .any(|ch| ch.is_whitespace() || "\"&|%<>^()".contains(ch))
    }) else {
        log::warn!(
            "更新一時フォルダの削除をスキップ (ping のパス不正): {}",
            ping.display()
        );
        return;
    };
    let mut command = dir_delete_command(&cmd, ping_str, &dir_str, CLEANUP_PING_COUNT);
    if let Err(err) = command.spawn() {
        log::warn!("更新一時フォルダの削除予約に失敗: {err}");
    }
}

/// `ping` で待ってからフォルダを消す `cmd.exe` コマンドを組み立てる
///
/// `args` で渡すと内側の `"` が `\"` にエスケープされ cmd.exe が解釈できないため、
/// コマンドラインは `raw_arg` でそのまま渡す。`/S` で外側の引用符だけを外させ、`/D` で自動実行 (`AutoRun`) を無効にする
///
/// # Arguments
/// * `cmd` - `cmd.exe` のフルパス
/// * `ping` - `ping` のフルパス (引用符・空白・特殊文字を含まないこと)
/// * `dir` - 削除するフォルダ (`path_for_cmd_rmdir` で検証済みであること)
/// * `ping_count` - 待機に使う `ping` の回数
///
/// # Returns
/// * `Command` - 未起動のコマンド
fn dir_delete_command(cmd: &Path, ping: &str, dir: &str, ping_count: u32) -> Command {
    let script = format!("{ping} 127.0.0.1 -n {ping_count} >nul & rmdir /s /q \"{dir}\"");
    let mut command = Command::new(cmd);
    command
        .raw_arg(format!("/D /S /C \"{script}\""))
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// 更新の画面を出せない状況で、失敗をメッセージボックスで知らせる
///
/// # Arguments
/// * `message` - 本文
pub(crate) fn show_error_box(message: &str) {
    let title = wide_null(&format!("{APP_NAME} の更新"));
    let body = wide_null(message);
    // SAFETY: `body` と `title` は NUL 終端で、この呼び出しのあいだ生きている。親ウィンドウは持たない
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests;
