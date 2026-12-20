//! ポータブル更新の差し替え本体
//!
//! 退避付きのファイル差し替えと巻き戻し、前回の更新で入れたファイルの記録 (`.update-manifest`) を扱う

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

use crate::error::UpdateError;
use crate::paths::{PORTABLE_DATA_DIR_NAME, portable_exe_name};

// ======================================================================
// 定数
// ======================================================================

/// 差し替え中に旧ファイルを退避するフォルダ名 (差し替え先直下)
pub(super) const PORTABLE_BACKUP_DIR_NAME: &str = ".update-backup";
/// 捨てる退避フォルダの改名先 (差し替え先直下)
///
/// 退避は削除の前にこの名前へ改名する。削除が途中で止まっても、中断された更新の退避と取り違えない
pub(super) const PORTABLE_DISCARDED_BACKUP_DIR_NAME: &str = ".update-backup.done";
/// 配置前のコピーを置く作業フォルダ名 (退避フォルダ直下)
///
/// 退避の一覧には含めない
const PORTABLE_STAGING_DIR_NAME: &str = ".update-staging";
/// 更新で新たに置くファイルの一覧 (退避フォルダ直下)
///
/// 中断された更新を戻すとき、ここにあるファイルを消す
pub(super) const PORTABLE_CREATED_LIST_FILE_NAME: &str = ".update-created";
/// 前回の更新で入れた配布ファイルの一覧 (差し替え先直下)
///
/// 新版に無いファイルのうち、この一覧にあるものだけを削除する
pub(super) const PORTABLE_MANIFEST_FILE_NAME: &str = ".update-manifest";
/// ファイルが開かれていて移動・削除できなかったときの、やり直しまでの待ち時間 (合計 0.75 秒)
///
/// 本体の保存処理 (`persist`) と同じ間隔
const FILE_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];

// ======================================================================
// 差し替えと巻き戻し
// ======================================================================

/// 差し替えで行った変更の記録 (巻き戻し用)
enum AppliedChange {
    /// 既存ファイルを退避して新しい版へ置き換えた
    Replaced { dest: PathBuf, backup: PathBuf },
    /// 新規ファイルを置いた
    Created { dest: PathBuf },
    /// 新版に無い旧ファイルを退避した
    Removed { dest: PathBuf, backup: PathBuf },
}

/// 退避付きのファイル差し替えと、その巻き戻し
pub(super) struct PayloadSwap<'a> {
    source_dir: &'a Path,
    dest_dir: &'a Path,
    pub(super) backup_root: PathBuf,
    discarded_root: PathBuf,
    journal: Vec<AppliedChange>,
    /// 削除できず残した旧ファイル (次回の更新で再び削除対象にする)
    kept_stale: Vec<PathBuf>,
}

impl<'a> PayloadSwap<'a> {
    pub(super) fn new(source_dir: &'a Path, dest_dir: &'a Path) -> Self {
        Self {
            source_dir,
            dest_dir,
            backup_root: dest_dir.join(PORTABLE_BACKUP_DIR_NAME),
            discarded_root: dest_dir.join(PORTABLE_DISCARDED_BACKUP_DIR_NAME),
            journal: Vec::new(),
            kept_stale: Vec::new(),
        }
    }

    /// 前回の更新が巻き戻せずに残した退避を差し替え先へ戻す
    ///
    /// 差し替え先に同名のファイルがあれば、そちらを残す
    /// 戻せないファイルがあれば退避を残したまま失敗にする
    ///
    /// # Errors
    /// 退避を読めない、または戻せないファイルがある場合は `UpdateError::RollbackFailed`
    pub(super) fn recover_leftover_backup(&self) -> Result<(), UpdateError> {
        self.restore_backup(false)
    }

    /// 中断された更新の退避を、アプリ起動時に整合した状態へ収める
    ///
    /// 退避は改名してから消すため、`PORTABLE_BACKUP_DIR_NAME` のまま残った退避は欠けていない
    /// 実行ファイルは最後に差し替えるため、退避に実行ファイルがあり差し替え先にも実行ファイルがあれば全ファイルの差し替えは済んでいる
    /// その場合は新版のまま退避を捨てる。そうでなければ更新が新たに置いたファイルを消し、退避で差し替え先を上書きして旧版へ戻す。
    /// 捨てる途中で残った退避 (`PORTABLE_DISCARDED_BACKUP_DIR_NAME`) は消すだけにする
    ///
    /// # Returns
    /// * `Result<Option<bool>, UpdateError>` - 退避が無ければ `None`。あれば旧版へ戻したときに `true`、新版を採用したときに `false`
    ///
    /// # Errors
    /// 退避を読めない、または戻せないファイルがある場合は `UpdateError::RollbackFailed`
    pub(super) fn recover_interrupted_update(&self) -> Result<Option<bool>, UpdateError> {
        self.remove_discarded_backup();
        if !self.backup_root.exists() {
            return Ok(None);
        }
        let backups = collect_payload_files(&self.backup_root, &UpdateError::DestPrepare)
            .map_err(|_| self.rollback_failed())?;
        // 実行ファイルの退避と配置の間で止まると、退避だけあって差し替え先に実行ファイルが無い
        if backups
            .iter()
            .any(|rel| is_portable_exe_path(rel) && self.dest_dir.join(rel).is_file())
        {
            log::warn!(
                "中断された更新は差し替えまで完了していたため新版を使い、退避を捨てる: {}",
                self.backup_root.display()
            );
            self.discard_backup();
            return Ok(Some(false));
        }
        self.remove_created_files();
        self.restore_backup(true)?;
        Ok(Some(true))
    }

    fn rollback_failed(&self) -> UpdateError {
        UpdateError::RollbackFailed {
            backup_dir: self.backup_root.display().to_string(),
        }
    }

    /// 退避を差し替え先へ戻し、戻せたら退避を捨てる
    ///
    /// # Arguments
    /// * `overwrite` - 差し替え先に同名のファイルがあるとき、退避で上書きするなら `true`
    fn restore_backup(&self, overwrite: bool) -> Result<(), UpdateError> {
        if !self.backup_root.exists() {
            return Ok(());
        }
        log::warn!(
            "前回の更新の退避が残っているため差し替え先へ戻す: {}",
            self.backup_root.display()
        );

        let backups = collect_payload_files(&self.backup_root, &UpdateError::DestPrepare)
            .map_err(|_| self.rollback_failed())?;
        let mut restored = true;
        for rel in &backups {
            let dest = self.dest_dir.join(rel);
            let backup = self.backup_root.join(rel);
            if dest.exists() && !overwrite {
                log::warn!(
                    "差し替え先に同名のファイルがあるため戻さない: {}",
                    dest.display()
                );
                continue;
            }
            let result = if overwrite {
                remove_file_if_exists(&dest).and_then(|()| move_file(&backup, &dest))
            } else {
                move_file(&backup, &dest)
            };
            if let Err(err) = result {
                log::warn!("退避の復元に失敗: {}: {err}", dest.display());
                restored = false;
            }
        }
        if !restored {
            return Err(self.rollback_failed());
        }
        self.discard_backup();
        Ok(())
    }

    /// 前回の更新で入れたファイルの一覧を読む
    ///
    /// 無い・読めないときは空を返し、旧ファイルは削除しない
    ///
    /// # Returns
    /// * `Vec<PathBuf>` - 差し替え先ルートからの相対パス
    pub(super) fn read_manifest(&self) -> Vec<PathBuf> {
        let path = self.dest_dir.join(PORTABLE_MANIFEST_FILE_NAME);
        match fs::read_to_string(&path) {
            Ok(text) => text.lines().filter_map(parse_manifest_entry).collect(),
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    log::warn!("更新の記録を読めない: {}: {err}", path.display());
                }
                Vec::new()
            }
        }
    }

    /// 今回入れたファイルの一覧を書く
    ///
    /// 書けなくても更新は止めない。次回は旧ファイルを削除しないだけになる
    ///
    /// # Arguments
    /// * `source_files` - 今回の展開元の相対パス一覧
    fn write_manifest(&self, source_files: &[PathBuf]) {
        self.write_manifest_entries(source_files.iter().chain(&self.kept_stale));
    }

    fn write_manifest_entries<'p>(&self, entries: impl IntoIterator<Item = &'p PathBuf>) {
        let path = self.dest_dir.join(PORTABLE_MANIFEST_FILE_NAME);
        let body = manifest_body(entries);
        if let Err(err) = write_atomic(&path, body.as_bytes()) {
            log::warn!("更新の記録を書けない: {}: {err}", path.display());
        }
    }

    /// 新たに置くファイルの一覧を退避フォルダへ書く
    ///
    /// 差し替えより前に書き、中断された更新を戻すときに消すファイルを分かるようにする
    ///
    /// # Arguments
    /// * `source_files` - 今回の展開元の相対パス一覧
    ///
    /// # Errors
    /// 書き込みに失敗した場合は `UpdateError::DestPrepare`
    fn record_created(&self, source_files: &[PathBuf]) -> Result<(), UpdateError> {
        let body = manifest_body(
            source_files
                .iter()
                .filter(|rel| !self.dest_dir.join(rel).is_file()),
        );
        if body.is_empty() {
            return Ok(());
        }
        let path = self.backup_root.join(PORTABLE_CREATED_LIST_FILE_NAME);
        write_atomic(&path, body.as_bytes()).map_err(|err| {
            log::warn!(
                "新たに置くファイルの一覧を書けない: {}: {err}",
                path.display()
            );
            UpdateError::DestPrepare
        })
    }

    /// 中断された更新が新たに置いたファイルを消す
    ///
    /// 消せないファイルは更新の記録に加え、次回の更新で削除対象にする
    fn remove_created_files(&self) {
        let path = self.backup_root.join(PORTABLE_CREATED_LIST_FILE_NAME);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    log::warn!(
                        "新たに置いたファイルの一覧を読めない: {}: {err}",
                        path.display()
                    );
                }
                return;
            }
        };
        let mut kept = Vec::new();
        for rel in text.lines().filter_map(parse_manifest_entry) {
            let dest = self.dest_dir.join(&rel);
            match remove_file_if_exists(&dest) {
                Ok(()) => remove_empty_parents(&dest, self.dest_dir),
                Err(err) => {
                    log::warn!(
                        "中断された更新が置いたファイルを削除できない (残す): {}: {err}",
                        dest.display()
                    );
                    kept.push(rel);
                }
            }
        }
        if kept.is_empty() {
            return;
        }
        let mut entries = self.read_manifest();
        for rel in kept {
            if !entries
                .iter()
                .any(|entry| path_key(entry) == path_key(&rel))
            {
                entries.push(rel);
            }
        }
        self.write_manifest_entries(&entries);
    }

    /// 展開元のファイルを差し替え先へ置く
    ///
    /// 先に作業フォルダへコピーし、旧ファイルの退避と本名への配置は rename だけで行う
    ///
    /// # Arguments
    /// * `rel` - 配布物ルートからの相対パス
    ///
    /// # Errors
    /// 親ディレクトリの作成・退避・コピーのいずれかに失敗した場合
    fn install(&mut self, rel: &Path) -> Result<(), UpdateError> {
        let from = self.source_dir.join(rel);
        let to = self.dest_dir.join(rel);
        let copy_error = || UpdateError::FileCopy {
            name: rel.display().to_string(),
        };

        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                log::warn!(
                    "差し替え先親ディレクトリの作成に失敗: {}: {err}",
                    parent.display()
                );
                UpdateError::DirReplace
            })?;
        }

        // 時間のかかるコピーは退避の前に済ませ、旧ファイルが無い時間を rename 2 回の間だけにする
        let staged = self.staging_root().join(rel);
        let staged_result = staged
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::copy(&from, &staged));
        if let Err(err) = staged_result {
            log::warn!(
                "ファイルコピー失敗: {} -> {}: {err}",
                from.display(),
                staged.display()
            );
            crate::paths::remove_file_best_effort(&staged);
            return Err(copy_error());
        }

        if to.is_file() {
            let backup = self.backup_root.join(rel);
            if let Err(err) = move_file(&to, &backup) {
                log::warn!("旧ファイルの退避に失敗: {}: {err}", to.display());
                crate::paths::remove_file_best_effort(&staged);
                return Err(copy_error());
            }
            self.journal.push(AppliedChange::Replaced {
                dest: to.clone(),
                backup,
            });
        } else {
            self.journal
                .push(AppliedChange::Created { dest: to.clone() });
        }

        rename_with_retry(&staged, &to).map_err(|err| {
            log::warn!(
                "ファイルの配置に失敗: {} -> {}: {err}",
                staged.display(),
                to.display()
            );
            crate::paths::remove_file_best_effort(&staged);
            copy_error()
        })
    }

    /// コピーしたファイルを配置前に置く作業フォルダ
    ///
    /// 差し替え先と同じボリュームに置き、退避と一緒に捨てる
    fn staging_root(&self) -> PathBuf {
        self.backup_root.join(PORTABLE_STAGING_DIR_NAME)
    }

    /// 新版に無い旧ファイルを退避する
    ///
    /// 残っても動作に影響しないため、失敗しても更新は止めない
    ///
    /// # Arguments
    /// * `rel` - 差し替え先ルートからの相対パス
    fn remove_stale(&mut self, rel: &Path) {
        let dest = self.dest_dir.join(rel);
        // 利用者が先に消していれば何もしない
        if !dest.is_file() {
            return;
        }
        let backup = self.backup_root.join(rel);
        match move_file(&dest, &backup) {
            Ok(()) => self.journal.push(AppliedChange::Removed { dest, backup }),
            Err(err) => {
                log::warn!("旧ファイルの削除に失敗 (残す): {}: {err}", dest.display());
                self.kept_stale.push(rel.to_path_buf());
            }
        }
    }

    /// 記録を逆順にたどって更新前の状態へ戻す
    ///
    /// # Returns
    /// * `bool` - すべて戻せた場合は `true`
    pub(super) fn rollback(&self) -> bool {
        let mut restored = true;
        for change in self.journal.iter().rev() {
            let result = match change {
                AppliedChange::Created { dest } => remove_file_if_exists(dest),
                AppliedChange::Replaced { dest, backup } => {
                    remove_file_if_exists(dest).and_then(|()| move_file(backup, dest))
                }
                AppliedChange::Removed { dest, backup } => move_file(backup, dest),
            };
            if let Err(err) = result {
                log::warn!("巻き戻しに失敗: {err}");
                restored = false;
            }
        }
        restored
    }

    /// 成功後に入れたファイルを記録し、退避を捨てて、旧ファイルの削除で空いたフォルダを片付ける
    ///
    /// 記録を先に書き、退避を捨てる前に落ちても新版の記録が残るようにする
    ///
    /// # Arguments
    /// * `source_files` - 今回の展開元の相対パス一覧
    pub(super) fn finish(&self, source_files: &[PathBuf]) {
        self.write_manifest(source_files);
        self.discard_backup();
        for change in &self.journal {
            if let AppliedChange::Removed { dest, .. } = change {
                remove_empty_parents(dest, self.dest_dir);
            }
        }
    }

    /// 退避を捨てる
    ///
    /// 削除の前に `PORTABLE_DISCARDED_BACKUP_DIR_NAME` へ改名し、削除が途中で止まっても中断と取り違えないようにする
    /// 改名できなければ退避を欠けないまま残し、次回の起動時に改めて判定させる
    pub(super) fn discard_backup(&self) {
        // 前回消し切れなかった分があると改名できないため、先に消す
        self.remove_discarded_backup();
        match fs::rename(&self.backup_root, &self.discarded_root) {
            Ok(()) => self.remove_discarded_backup(),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => log::warn!(
                "退避フォルダを捨てられない (残す): {}: {err}",
                self.backup_root.display()
            ),
        }
    }

    fn remove_discarded_backup(&self) {
        if let Err(err) = fs::remove_dir_all(&self.discarded_root)
            && err.kind() != io::ErrorKind::NotFound
        {
            log::warn!(
                "退避フォルダの削除に失敗: {}: {err}",
                self.discarded_root.display()
            );
        }
    }
}

/// 展開元の内容を差し替え先へ反映する
///
/// 新たに置くファイルの記録 → 実行ファイル以外 → 旧ファイルの削除 → 実行ファイルの順に処理する
/// 削除するのは、前回の更新で入れたファイルのうち展開元に無いものだけ
///
/// # Arguments
/// * `swap` - 差し替え状態
/// * `source_files` - 展開元の相対パス一覧
/// * `installed_files` - 前回の更新で入れた相対パス一覧
///
/// # Errors
/// 新たに置くファイルの記録、またはいずれかのファイルの差し替えに失敗した場合
pub(super) fn apply_payload(
    swap: &mut PayloadSwap<'_>,
    source_files: &[PathBuf],
    installed_files: &[PathBuf],
) -> Result<(), UpdateError> {
    let source_keys: HashSet<String> = source_files.iter().map(|rel| path_key(rel)).collect();
    let (exe_files, other_files): (Vec<_>, Vec<_>) = source_files
        .iter()
        .partition(|rel| is_portable_exe_path(rel));

    swap.record_created(source_files)?;
    for rel in other_files {
        swap.install(rel)?;
    }
    for rel in installed_files
        .iter()
        .filter(|rel| !source_keys.contains(&path_key(rel)))
    {
        swap.remove_stale(rel);
    }
    // 実行ファイルを最後にすることで、途中で止まっても旧版を起動できる
    for rel in exe_files {
        swap.install(rel)?;
    }
    Ok(())
}

/// 配布物のファイルを相対パスで列挙する
///
/// 最上位の `data` と、退避フォルダ・更新の記録・新たに置くファイルの一覧は含めない
///
/// # Arguments
/// * `root` - 列挙するルート
/// * `read_error` - 列挙に失敗したときに返すエラー
///
/// # Returns
/// * `Result<Vec<PathBuf>, UpdateError>` - ソート済みの相対パス
pub(super) fn collect_payload_files(
    root: &Path,
    read_error: &UpdateError,
) -> Result<Vec<PathBuf>, UpdateError> {
    let mut files = Vec::new();
    collect_files_in(root, root, read_error, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_files_in(
    root: &Path,
    dir: &Path,
    read_error: &UpdateError,
    out: &mut Vec<PathBuf>,
) -> Result<(), UpdateError> {
    let entries = fs::read_dir(dir).map_err(|err| {
        log::warn!("ディレクトリ列挙失敗: {}: {err}", dir.display());
        read_error.clone()
    })?;
    for entry in entries {
        let entry = entry.map_err(|err| {
            log::warn!("ディレクトリエントリ取得失敗: {err}");
            read_error.clone()
        })?;
        if dir == root && is_reserved_top_level(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_files_in(root, &path, read_error, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_path_buf());
        }
    }
    Ok(())
}

fn is_reserved_top_level(name: &OsStr) -> bool {
    name.to_str().is_some_and(|value| {
        value.eq_ignore_ascii_case(PORTABLE_DATA_DIR_NAME)
            || value.eq_ignore_ascii_case(PORTABLE_BACKUP_DIR_NAME)
            || value.eq_ignore_ascii_case(PORTABLE_DISCARDED_BACKUP_DIR_NAME)
            || value.eq_ignore_ascii_case(PORTABLE_STAGING_DIR_NAME)
            || value.eq_ignore_ascii_case(PORTABLE_MANIFEST_FILE_NAME)
            // 書き込み途中で落ちて残った一時ファイル (`.update-created.<pid>-<seq>.tmp`) も含める
            || value
                .get(..PORTABLE_CREATED_LIST_FILE_NAME.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(PORTABLE_CREATED_LIST_FILE_NAME))
    })
}

/// 更新の記録の 1 行を相対パスへ戻す
///
/// 親フォルダへ出るパス・絶対パス・予約名は受け付けない
///
/// # Arguments
/// * `line` - `/` 区切りの相対パス
///
/// # Returns
/// * `Option<PathBuf>` - 安全な相対パス。不正なら `None`
pub(super) fn parse_manifest_entry(line: &str) -> Option<PathBuf> {
    if line.contains(['\\', ':']) || line.split('/').any(str::is_empty) {
        return None;
    }
    let rel: PathBuf = line.split('/').collect();
    let mut components = rel.components();
    let Some(Component::Normal(first)) = components.next() else {
        return None;
    };
    if is_reserved_top_level(first) || !components.all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    Some(rel)
}

/// 相対パスの一覧を更新の記録の本文 (1 行 1 パス) にする
///
/// UTF-8 で表せないパスは書かない
fn manifest_body<'p>(entries: impl IntoIterator<Item = &'p PathBuf>) -> String {
    entries
        .into_iter()
        .filter_map(|rel| manifest_line(rel))
        .map(|line| line + "\n")
        .collect()
}

/// 相対パスを更新の記録の 1 行 (`/` 区切り) にする
///
/// # Arguments
/// * `rel` - 相対パス
///
/// # Returns
/// * `Option<String>` - UTF-8 で表せない場合は `None`
fn manifest_line(rel: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = rel
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect();
    parts.map(|parts| parts.join("/"))
}

fn is_portable_exe_path(rel: &Path) -> bool {
    rel.components().count() == 1
        && rel
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.eq_ignore_ascii_case(&portable_exe_name()))
}

/// Windows のパスは大文字小文字を区別しないため、比較用に小文字へそろえる
fn path_key(rel: &Path) -> String {
    rel.to_string_lossy().to_lowercase()
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    rename_with_retry(from, to)
}

fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    retry_while_locked(|| fs::rename(from, to))
}

/// ほかのプロセスがファイルを開いているための失敗は、間を空けて数回やり直す
///
/// ウイルス対策や検索インデクサが一瞬開いているだけで、更新が失敗しないようにする
/// 依存を持たせないため、本体の `persist::replace_file` と同じ処理をここにも置く
///
/// # Arguments
/// * `operation` - 移動や削除
///
/// # Errors
/// 共有違反・アクセス拒否以外で失敗した場合、またはやり直しても失敗する場合 (OS のエラーコードは保つ)
fn retry_while_locked(mut operation: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut delays = FILE_RETRY_DELAYS.iter();
    loop {
        match operation() {
            Err(error) if is_transient_lock(&error) => {
                let Some(&delay) = delays.next() else {
                    return Err(error);
                };
                std::thread::sleep(delay);
            }
            result => return result,
        }
    }
}

/// 共有違反かアクセス拒否なら `true`
fn is_transient_lock(error: &io::Error) -> bool {
    error
        .raw_os_error()
        .and_then(|code| u32::try_from(code).ok())
        .is_some_and(|code| code == ERROR_SHARING_VIOLATION.0 || code == ERROR_ACCESS_DENIED.0)
}

/// 一時ファイルへ書いて同期してから差し替える
///
/// 途中で止まっても、元の内容か新しい内容のどちらかが残る
///
/// # Errors
/// フォルダの作成・書き込み・同期・差し替えのいずれかに失敗した場合
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let written = fs::File::create(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| rename_with_retry(&tmp, path));
    if written.is_err() {
        crate::paths::remove_file_best_effort(&tmp);
    }
    written
}

fn remove_file_if_exists(path: &Path) -> io::Result<()> {
    match retry_while_locked(|| fs::remove_file(path)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// `file` の親フォルダを `root` の手前まで、空であれば削除する
fn remove_empty_parents(file: &Path, root: &Path) {
    let mut current = file.parent();
    while let Some(dir) = current {
        if dir == root || fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}
