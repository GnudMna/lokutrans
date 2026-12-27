//! Windows ログイン時の自動起動
//!
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` に実行ファイルを登録する
//! 設定の意図は `AppConfig.start_on_login`。ON なら起動のたびにパスを書き直す
//! タスク マネージャーでの無効化は、設定を ON に切り替えたときだけ解除する

use std::io;
use std::path::{Path, PathBuf};

use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::error::{AutostartError, Error};

// ======================================================================
// 定数
// ======================================================================

/// `Run` キー (ユーザー単位)
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// タスク マネージャーのスタートアップ無効化フラグ
const APPROVED_KEY_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// 配布ビルドの値名
const VALUE_NAME_RELEASE: &str = "Lokutrans";
/// 開発ビルドの値名 (インストール版の登録を上書きしない)
const VALUE_NAME_DEBUG: &str = "Lokutrans (dev)";

// ======================================================================
// パブリック関数
// ======================================================================

/// このビルドが使う `Run` 値名を返す
///
/// 開発ビルドは別名にし、インストール版のログイン起動を奪わない
///
/// # Returns
/// * `&'static str` - レジストリ値名
#[must_use]
pub const fn value_name() -> &'static str {
    value_name_for(cfg!(debug_assertions))
}

/// 起動時に設定どおりのログイン時起動をレジストリへ同期する
///
/// ON なら現在の実行ファイルを登録し、OFF なら現在の実行ファイルを指す値だけを消す
/// 別形態 (MSI 版とポータブル版) の登録や、値が無いときは何もせず成功とする
/// タスク マネージャーでの無効化 (`StartupApproved`) は利用者の選択として触らない
///
/// # Arguments
/// * `enabled` - ログイン時に起動するか
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 実行ファイルの場所が取れない、またはレジストリの読み書きに失敗した場合
pub fn apply(enabled: bool) -> Result<(), Error> {
    write_registry(enabled, false)
}

/// 利用者が設定を切り替えたときにログイン時起動をレジストリへ反映する
///
/// `apply` と同じ処理に加え、ON への切り替えではタスク マネージャーでの無効化を解除する
///
/// # Arguments
/// * `enabled` - ログイン時に起動するか
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 実行ファイルの場所が取れない、またはレジストリの読み書きに失敗した場合
pub fn set_enabled(enabled: bool) -> Result<(), Error> {
    write_registry(enabled, enabled)
}

/// 実行ファイルパスを `Run` 値用のコマンド行にする
///
/// 空白を含むパスでも起動するよう、常に二重引用符で囲む
///
/// # Arguments
/// * `exe` - 実行ファイルのパス
///
/// # Returns
/// * `Result<String, Error>` - `"C:\path\lokutrans.exe"` 形式
///
/// # Errors
/// パスが UTF-8 でない場合
pub(crate) fn command_line(exe: &Path) -> Result<String, Error> {
    let path = registry_path(exe);
    let text = path
        .to_str()
        .ok_or_else(|| Error::from(AutostartError::PathNotUtf8))?;
    Ok(format!("\"{text}\""))
}

// ======================================================================
// プライベート関数
// ======================================================================

const fn value_name_for(debug: bool) -> &'static str {
    if debug {
        VALUE_NAME_DEBUG
    } else {
        VALUE_NAME_RELEASE
    }
}

fn current_exe_for_registry() -> Result<PathBuf, Error> {
    let exe =
        std::env::current_exe().map_err(|error| AutostartError::ExePath(error.to_string()))?;
    Ok(registry_path(&exe))
}

/// `\\?\C:\...` を通常のドライブパスへ戻す
///
/// `Run` は拡張パス接頭辞を好まない
fn registry_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.len() >= 2
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

fn write_registry(enabled: bool, clear_approval: bool) -> Result<(), Error> {
    let own_command = command_line(&current_exe_for_registry()?)?;
    apply_to_keys(
        RUN_KEY_PATH,
        APPROVED_KEY_PATH,
        value_name(),
        &own_command,
        enabled,
        clear_approval,
    )
}

/// `Run` 値が自分のコマンド行を指すか
///
/// 引用符と大文字小文字の違いは無視する
fn is_own_command(value: &str, own_command: &str) -> bool {
    let normalize = |text: &str| text.trim().trim_matches('"').to_lowercase();
    normalize(value) == normalize(own_command)
}

/// 登録または削除を行う
///
/// 削除は値が自分のコマンド行を指すときだけ行う
/// MSI 版とポータブル版は値名を共有するため、別形態の登録を消さない
fn apply_to_keys(
    run_key_path: &str,
    approved_key_path: &str,
    name: &str,
    own_command: &str,
    enabled: bool,
    clear_approval: bool,
) -> Result<(), Error> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (run, _) = hkcu
        .create_subkey(run_key_path)
        .map_err(|error| map_reg(&error))?;
    if enabled {
        run.set_value(name, &own_command)
            .map_err(|error| map_reg(&error))?;
    } else {
        match run.get_value::<String, _>(name) {
            Ok(value) if is_own_command(&value, own_command) => delete_value(&run, name)?,
            // 別形態の登録、または値なし
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(map_reg(&error)),
        }
    }
    if clear_approval
        && let Ok(approved) = hkcu.open_subkey_with_flags(
            approved_key_path,
            winreg::enums::KEY_SET_VALUE | winreg::enums::KEY_READ,
        )
    {
        delete_value(&approved, name)?;
    }
    Ok(())
}

fn delete_value(key: &RegKey, name: &str) -> Result<(), Error> {
    match key.delete_value(name) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(map_reg(&error)),
    }
}

fn map_reg(error: &io::Error) -> Error {
    AutostartError::Registry(error.to_string()).into()
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// テスト用キーの名前に使う一意な接尾辞を返す
    ///
    /// 並列テストは同じ時刻を取得し得るため、プロセス内の連番で区別する
    /// 時刻は、中断した過去の実行が残したキーを避けるために付ける
    fn unique_suffix() -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        format!("{}-{seq}-{nanos}", std::process::id())
    }

    /// 配布ビルドは `Lokutrans`、開発ビルドは別名であること
    #[test]
    fn value_name_differs_for_debug_and_release() {
        assert_eq!(value_name_for(false), "Lokutrans");
        assert_eq!(value_name_for(true), "Lokutrans (dev)");
        assert_eq!(value_name(), value_name_for(cfg!(debug_assertions)));
    }

    /// 空白を含むパスを引用符で囲むこと
    #[test]
    fn command_line_quotes_path_with_spaces() {
        let exe = Path::new(r"C:\Program Files\lokutrans\lokutrans.exe");
        assert_eq!(
            command_line(exe).expect("utf8"),
            r#""C:\Program Files\lokutrans\lokutrans.exe""#
        );
    }

    /// 拡張パス接頭辞を落としてから引用符で囲むこと
    #[test]
    fn command_line_strips_extended_prefix() {
        let exe = Path::new(r"\\?\C:\Lokutrans\lokutrans.exe");
        assert_eq!(
            command_line(exe).expect("utf8"),
            r#""C:\Lokutrans\lokutrans.exe""#
        );
    }

    /// UNC の拡張パスは接頭辞を落とさないこと
    #[test]
    fn registry_path_keeps_unc_extended_prefix() {
        let exe = Path::new(r"\\?\UNC\server\share\lokutrans.exe");
        assert_eq!(registry_path(exe), exe);
    }

    /// テスト用キーへ書いて消し、無い値の削除は成功すること
    #[test]
    fn apply_to_keys_roundtrips_and_delete_missing_is_ok() {
        let suffix = unique_suffix();
        let run_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Run");
        let approved_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Approved");
        let name = "Lokutrans-test";
        let command = r#""C:\tmp\lokutrans.exe""#;

        apply_to_keys(&run_path, &approved_path, name, command, true, false).expect("enable");
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run = hkcu.open_subkey(&run_path).expect("run");
        let got: String = run.get_value(name).expect("value");
        assert_eq!(got, command);

        apply_to_keys(&run_path, &approved_path, name, command, false, false).expect("disable");
        let run = hkcu.open_subkey(&run_path).expect("run after delete");
        let missing: Result<String, _> = run.get_value(name);
        assert!(missing.is_err());

        apply_to_keys(&run_path, &approved_path, name, command, false, false)
            .expect("delete missing");

        let _ = hkcu.delete_subkey_all(format!(r"Software\lokutrans\autostart-tests\{suffix}"));
    }

    /// OFF のとき別の実行ファイルを指す登録は消さないこと
    #[test]
    fn disable_keeps_value_pointing_to_other_exe() {
        let suffix = unique_suffix();
        let run_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Run");
        let approved_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Approved");
        let name = "Lokutrans-test";
        let own = r#""C:\portable\lokutrans.exe""#;
        let other = r#""C:\Program Files\Lokutrans\lokutrans.exe""#;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run, _) = hkcu.create_subkey(&run_path).expect("run");
        run.set_value(name, &other).expect("other value");

        // 別形態の登録は残す
        apply_to_keys(&run_path, &approved_path, name, own, false, false).expect("disable");
        let got: String = run.get_value(name).expect("kept");
        assert_eq!(got, other);

        // 自分の登録 (大文字小文字違い) は消す
        run.set_value(name, &r#""C:\PORTABLE\lokutrans.exe""#)
            .expect("own value");
        apply_to_keys(&run_path, &approved_path, name, own, false, false).expect("disable own");
        let missing: Result<String, _> = run.get_value(name);
        assert!(missing.is_err());

        let _ = hkcu.delete_subkey_all(format!(r"Software\lokutrans\autostart-tests\{suffix}"));
    }

    /// 起動時の同期は無効化フラグを残し、利用者の ON 切り替えだけが解除すること
    #[test]
    fn approval_flag_is_cleared_only_when_requested() {
        let suffix = unique_suffix();
        let run_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Run");
        let approved_path = format!(r"Software\lokutrans\autostart-tests\{suffix}\Approved");
        let name = "Lokutrans-test";
        let command = r#""C:\tmp\lokutrans.exe""#;

        // タスク マネージャーで無効化された状態を作る
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (approved, _) = hkcu.create_subkey(&approved_path).expect("approved");
        approved
            .set_value(name, &"disabled")
            .expect("disabled flag");

        // 起動時の同期ではフラグを残す
        apply_to_keys(&run_path, &approved_path, name, command, true, false).expect("startup");
        let approved = hkcu
            .open_subkey(&approved_path)
            .expect("approved after sync");
        let flag: Result<String, _> = approved.get_value(name);
        assert!(flag.is_ok());

        // 利用者の ON 切り替えではフラグを消す
        apply_to_keys(&run_path, &approved_path, name, command, true, true).expect("toggle on");
        let approved = hkcu
            .open_subkey(&approved_path)
            .expect("approved after toggle");
        let flag: Result<String, _> = approved.get_value(name);
        assert!(flag.is_err());

        let _ = hkcu.delete_subkey_all(format!(r"Software\lokutrans\autostart-tests\{suffix}"));
    }
}
