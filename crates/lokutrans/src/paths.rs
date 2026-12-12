//! インストール形態に応じたデータ配置
//!
//! MSI など通常インストールは OS のアプリデータへ置く
//! 実行ファイル隣に `portable` マーカーがあるときは、更新で残す `data/` 配下へまとめる

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

// ======================================================================
// 定数
// ======================================================================

/// アプリのデータフォルダ名
///
/// 開発ビルド (debug) は製品版と同時に動かしても設定・履歴・ログを壊し合わないよう `lokutrans-dev` に分ける
pub const APP_DIR_NAME: &str = if cfg!(debug_assertions) {
    "lokutrans-dev"
} else {
    "lokutrans"
};
/// 実行ファイル隣に置くポータブルマーカーと、ポータブル時のユーザーデータディレクトリ名
///
/// 更新の差し替えと同じ名前を使うよう、更新処理のクレートで定める
pub use lokutrans_updater::{PORTABLE_DATA_DIR_NAME, PORTABLE_MARKER_FILE};
/// 設定ファイル名
pub const CONFIG_FILE_NAME: &str = "config.toml";
/// 用語集ファイル名
pub const GLOSSARY_FILE_NAME: &str = "glossary.toml";
/// 翻訳履歴ファイル名 (DPAPI で暗号化したバイナリ)
pub const HISTORY_FILE_NAME: &str = "history.dat";
/// ログファイル名
pub const LOG_FILE_NAME: &str = "lokutrans.log";
/// トースト用アイコンファイル名
pub const ICON_FILE_NAME: &str = "icon.png";
/// モデルキャッシュのディレクトリ名
pub const MODELS_DIR_NAME: &str = "models";

// ======================================================================
// 実行形態の判定
// ======================================================================

/// 実行ファイルがあるディレクトリを返す
///
/// # Returns
/// * `Option<PathBuf>` - 実行ファイルの親ディレクトリ。取得失敗時は `None`
#[must_use]
pub fn install_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// 実行ファイル隣に `portable` マーカーがあればポータブル配布とみなす
///
/// 判定は初回呼び出し時の一度だけで、以後はプロセス終了まで固定する
/// 実行中にマーカーを増減しても保存先は切り替わらない
///
/// # Returns
/// * `bool` - ポータブルなら `true`
#[must_use]
pub fn is_portable_mode() -> bool {
    portable_root().is_some()
}

/// ポータブル配布のときだけ実行ファイルのディレクトリを返す
///
/// 初回呼び出し時に一度だけマーカーを確かめ、結果を保持する
///
/// # Returns
/// * `Option<&'static Path>` - ポータブルなら実行ファイルのディレクトリ。通常インストールなら `None`
fn portable_root() -> Option<&'static Path> {
    static PORTABLE_ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    PORTABLE_ROOT
        .get_or_init(|| install_dir().filter(|dir| is_portable_install(dir)))
        .as_deref()
}

/// 指定したインストール先がポータブル配布のときだけそのディレクトリを返す
fn portable_root_of(install_dir: Option<&Path>) -> Option<&Path> {
    install_dir.filter(|dir| is_portable_install(dir))
}

/// 指定したインストール先がポータブル配布か判定する
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ
///
/// # Returns
/// * `bool` - `portable` マーカーがあれば `true`
#[must_use]
pub fn is_portable_install(install_dir: &Path) -> bool {
    install_dir.join(PORTABLE_MARKER_FILE).is_file()
}

// ======================================================================
// 通常インストールのパス
// ======================================================================

/// 通常インストールの設定ディレクトリ (Windows では `%APPDATA%\lokutrans`)
///
/// # Returns
/// * `PathBuf` - OS の設定ディレクトリ配下のアプリフォルダ
#[must_use]
pub fn installed_config_dir() -> PathBuf {
    os_config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DIR_NAME)
}

/// 通常インストールのローカルデータ (Windows では `%LOCALAPPDATA%\lokutrans`)
///
/// # Returns
/// * `PathBuf` - OS のローカルデータ配下のアプリフォルダ
#[must_use]
pub fn installed_data_dir() -> PathBuf {
    os_data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DIR_NAME)
}

fn os_config_dir() -> Option<PathBuf> {
    env_dir("APPDATA")
}

fn os_data_local_dir() -> Option<PathBuf> {
    env_dir("LOCALAPPDATA")
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// 通常インストールの設定ファイル
///
/// # Returns
/// * `PathBuf` - `installed_config_dir` 配下の `config.toml`
#[must_use]
pub fn installed_config_file() -> PathBuf {
    installed_config_dir().join(CONFIG_FILE_NAME)
}

/// 通常インストールの用語集ファイル
///
/// # Returns
/// * `PathBuf` - `installed_config_dir` 配下の `glossary.toml`
#[must_use]
pub fn installed_glossary_file() -> PathBuf {
    installed_config_dir().join(GLOSSARY_FILE_NAME)
}

/// 通常インストールの履歴ファイル
///
/// # Returns
/// * `PathBuf` - `installed_config_dir` 配下の `history.dat`
#[must_use]
pub fn installed_history_file() -> PathBuf {
    installed_config_dir().join(HISTORY_FILE_NAME)
}

/// 通常インストールのモデルルート
///
/// # Returns
/// * `PathBuf` - `installed_data_dir` 配下の `models`
#[must_use]
pub fn installed_models_root() -> PathBuf {
    installed_data_dir().join(MODELS_DIR_NAME)
}

// ======================================================================
// 現在の実行形態のパス
// ======================================================================

/// 設定・ログ・モデルを置くディレクトリ
///
/// ポータブル時は `{exe}/data`、それ以外は OS のローカルアプリデータ
///
/// # Returns
/// * `PathBuf` - 実行形態に応じたデータディレクトリ
#[must_use]
pub fn data_dir() -> PathBuf {
    data_dir_with(portable_root())
}

/// 指定インストール先に対するデータディレクトリ
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - ポータブルなら `{install}/data`、それ以外は OS のローカルアプリデータ
#[must_use]
pub fn data_dir_for(install_dir: Option<&Path>) -> PathBuf {
    data_dir_with(portable_root_of(install_dir))
}

fn data_dir_with(portable_root: Option<&Path>) -> PathBuf {
    match portable_root {
        Some(dir) => dir.join(PORTABLE_DATA_DIR_NAME),
        None => installed_data_dir(),
    }
}

/// 設定ファイルの既定パス
///
/// ポータブル時は `{exe}/data/config.toml`、それ以外は `%APPDATA%\lokutrans\config.toml`
///
/// # Returns
/// * `PathBuf` - 設定ファイルのパス
#[must_use]
pub fn config_file() -> PathBuf {
    config_file_with(portable_root())
}

/// 指定インストール先に対する設定ファイル
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - 設定ファイルのパス
#[must_use]
pub fn config_file_for(install_dir: Option<&Path>) -> PathBuf {
    config_file_with(portable_root_of(install_dir))
}

fn config_file_with(portable_root: Option<&Path>) -> PathBuf {
    match portable_root {
        Some(dir) => dir.join(PORTABLE_DATA_DIR_NAME).join(CONFIG_FILE_NAME),
        None => installed_config_file(),
    }
}

/// 用語集ファイルの既定パス
///
/// ポータブル時は `{exe}/data/glossary.toml`、それ以外は `%APPDATA%\lokutrans\glossary.toml`
///
/// # Returns
/// * `PathBuf` - 用語集ファイルのパス
#[must_use]
pub fn glossary_file() -> PathBuf {
    glossary_file_with(portable_root())
}

/// 指定インストール先に対する用語集ファイル
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - 用語集ファイルのパス
#[must_use]
pub fn glossary_file_for(install_dir: Option<&Path>) -> PathBuf {
    glossary_file_with(portable_root_of(install_dir))
}

fn glossary_file_with(portable_root: Option<&Path>) -> PathBuf {
    match portable_root {
        Some(dir) => dir.join(PORTABLE_DATA_DIR_NAME).join(GLOSSARY_FILE_NAME),
        None => installed_glossary_file(),
    }
}

/// 履歴ファイルの既定パス
///
/// ポータブル時は `{exe}/data/history.dat`、それ以外は `%APPDATA%\lokutrans\history.dat`
///
/// # Returns
/// * `PathBuf` - 履歴ファイルのパス
#[must_use]
pub fn history_file() -> PathBuf {
    history_file_with(portable_root())
}

/// 指定インストール先に対する履歴ファイル
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - 履歴ファイルのパス
#[must_use]
pub fn history_file_for(install_dir: Option<&Path>) -> PathBuf {
    history_file_with(portable_root_of(install_dir))
}

fn history_file_with(portable_root: Option<&Path>) -> PathBuf {
    match portable_root {
        Some(dir) => dir.join(PORTABLE_DATA_DIR_NAME).join(HISTORY_FILE_NAME),
        None => installed_history_file(),
    }
}

/// ログファイルの既定パス
///
/// # Returns
/// * `PathBuf` - データディレクトリ配下のログファイル
#[must_use]
pub fn log_file() -> PathBuf {
    data_dir().join(LOG_FILE_NAME)
}

/// 指定インストール先に対するログファイル
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - ログファイルのパス
#[must_use]
pub fn log_file_for(install_dir: Option<&Path>) -> PathBuf {
    data_dir_for(install_dir).join(LOG_FILE_NAME)
}

/// モデルキャッシュのルート
///
/// # Returns
/// * `PathBuf` - データディレクトリ配下の `models`
#[must_use]
pub fn models_root() -> PathBuf {
    data_dir().join(MODELS_DIR_NAME)
}

/// 指定インストール先に対するモデルルート
///
/// # Arguments
/// * `install_dir` - 実行ファイルがあるディレクトリ (`None` なら通常インストール)
///
/// # Returns
/// * `PathBuf` - モデルキャッシュのルート
#[must_use]
pub fn models_root_for(install_dir: Option<&Path>) -> PathBuf {
    data_dir_for(install_dir).join(MODELS_DIR_NAME)
}

/// トースト用アイコンの保存先
///
/// # Returns
/// * `PathBuf` - データディレクトリ配下の `icon.png`
#[must_use]
pub fn notify_icon_file() -> PathBuf {
    data_dir().join(ICON_FILE_NAME)
}

// ======================================================================
// ファイル操作
// ======================================================================

/// `dest` が無く `src` がファイルならコピーする
///
/// # Arguments
/// * `src` - コピー元
/// * `dest` - コピー先
///
/// # Returns
/// * `io::Result<bool>` - コピーしたら `true`
///
/// # Errors
/// ディレクトリ作成またはファイルコピーに失敗した場合
pub(crate) fn copy_file_if_absent(src: &Path, dest: &Path) -> io::Result<bool> {
    if dest.is_file() || !src.is_file() || src == dest {
        return Ok(false);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dest)?;
    Ok(true)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// マーカーが無いフォルダは通常インストールとして扱うこと
    #[test]
    fn installed_layout_uses_os_app_dirs() {
        let root_guard = TempDir::new("paths-installed");
        let root = root_guard.path().to_path_buf();

        assert!(!is_portable_install(&root));
        assert_eq!(config_file_for(Some(&root)), installed_config_file());
        assert_eq!(data_dir_for(Some(&root)), installed_data_dir());
        assert_eq!(
            models_root_for(Some(&root)),
            installed_data_dir().join(MODELS_DIR_NAME)
        );
        assert_eq!(
            log_file_for(Some(&root)),
            installed_data_dir().join(LOG_FILE_NAME)
        );
    }

    /// 通常インストール先は `%APPDATA%` / `%LOCALAPPDATA%` に従うこと
    #[test]
    fn installed_dirs_follow_appdata_env() {
        let appdata = std::env::var_os("APPDATA").expect("APPDATA");
        let local = std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA");
        assert_eq!(
            installed_config_dir(),
            PathBuf::from(appdata).join(APP_DIR_NAME)
        );
        assert_eq!(
            installed_data_dir(),
            PathBuf::from(local).join(APP_DIR_NAME)
        );
    }

    /// マーカーがあれば exe 隣の `data/` にまとめること
    #[test]
    fn portable_layout_uses_sibling_data_dir() {
        let root_guard = TempDir::new("paths-portable");
        let root = root_guard.path().to_path_buf();
        fs::write(root.join(PORTABLE_MARKER_FILE), b"").expect("marker");

        assert!(is_portable_install(&root));
        let data = root.join(PORTABLE_DATA_DIR_NAME);
        assert_eq!(data_dir_for(Some(&root)), data);
        assert_eq!(config_file_for(Some(&root)), data.join(CONFIG_FILE_NAME));
        assert_eq!(
            glossary_file_for(Some(&root)),
            data.join(GLOSSARY_FILE_NAME)
        );
        assert_eq!(history_file_for(Some(&root)), data.join(HISTORY_FILE_NAME));
        assert_eq!(models_root_for(Some(&root)), data.join(MODELS_DIR_NAME));
        assert_eq!(log_file_for(Some(&root)), data.join(LOG_FILE_NAME));
    }

    /// 解決済みのポータブル判定はマーカーの有無を再確認しないこと
    ///
    /// 実行中にマーカーが消えても保存先を切り替えない
    #[test]
    fn resolved_portable_root_ignores_marker_changes() {
        let root_guard = TempDir::new("paths-fixed");
        let root = root_guard.path().to_path_buf();

        assert!(!is_portable_install(&root));
        assert_eq!(
            data_dir_with(Some(&root)),
            root.join(PORTABLE_DATA_DIR_NAME)
        );
        assert_eq!(
            config_file_with(Some(&root)),
            root.join(PORTABLE_DATA_DIR_NAME).join(CONFIG_FILE_NAME)
        );
        assert_eq!(data_dir_with(None), installed_data_dir());
    }

    /// 既定パスの取得は保持した判定と一致すること
    #[test]
    fn default_paths_follow_cached_portable_root() {
        assert_eq!(data_dir(), data_dir_with(portable_root()));
        assert_eq!(config_file(), config_file_with(portable_root()));
        assert_eq!(glossary_file(), glossary_file_with(portable_root()));
        assert_eq!(history_file(), history_file_with(portable_root()));
        assert_eq!(is_portable_mode(), portable_root().is_some());
    }

    /// ポータブルでも既存の `data/config.toml` は上書きコピーしないこと
    #[test]
    fn copy_file_if_absent_keeps_existing_dest() {
        let root_guard = TempDir::new("paths-copy-keep");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src.toml");
        let dest = root.join("dest.toml");
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(&src, b"from-src").expect("src");
        fs::write(&dest, b"keep-me").expect("dest");

        assert!(!copy_file_if_absent(&src, &dest).expect("copy"));
        assert_eq!(fs::read(&dest).expect("read"), b"keep-me");
    }

    /// 無い宛先へはファイルをコピーすること
    #[test]
    fn copy_file_if_absent_copies_when_dest_missing() {
        let root_guard = TempDir::new("paths-copy-new");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src.toml");
        let dest = root.join("data").join("config.toml");
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(&src, b"migrated").expect("src");

        assert!(copy_file_if_absent(&src, &dest).expect("copy"));
        assert_eq!(fs::read(&dest).expect("read"), b"migrated");
    }
}
