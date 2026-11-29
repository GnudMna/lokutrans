//! GitHub Releases によるアプリ更新の確認・適用
//!
//! 常駐アプリ (`lokutrans`) は更新の有無を確かめ、適用は `launch_updater` で
//! 更新プログラム (`lokutrans-updater.exe`) に任せる。更新プログラム (`app`) は、
//! ダウンロードからインストール・再起動・結果の表示までを担う。
//! 更新プログラムは単体で `%TEMP%` へコピーして動かすため、翻訳エンジンなど本体の依存を持たない
//!
//! GitHub API が返す各アセットに `digest` (`sha256:<hex>`) が含まれることを前提とする
//! ダウンロード中は宣言サイズ超過または絶対上限で打ち切り、完了後にサイズと SHA-256 を検証する
//! 適用前に `<asset>.minisig` の minisign 署名を埋め込み公開鍵で検証し、
//! 信頼コメントのバージョン・アセット名が更新先と一致することも確認する
//! 通信は名前解決・接続・送信・応答待ち・無通信に上限を付けた `Agent` で行う

#[cfg(not(windows))]
compile_error!("lokutrans は Windows 専用です");

mod app;
mod check;
pub mod digest;
mod error;
mod http;
mod installed;
mod msi;
mod named_event;
pub mod net;
mod paths;
mod prepare;
mod replace;
mod resident;
mod session;
mod signature;
pub mod system_exe;
mod types;
mod validate;
mod verify;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod test_support;

pub use app::run_updater;
pub use check::{check_for_update, check_for_update_at};
pub use error::UpdateError;
pub use paths::{
    APP_EXE_NAME, PORTABLE_DATA_DIR_NAME, PORTABLE_MARKER_FILE, is_portable_install,
    is_portable_mode,
};
pub use prepare::cleanup_stale_update_work_dirs;
pub use replace::recover_interrupted_portable_update;
pub use session::{
    UPDATER_EXE_NAME, UpdaterSession, UpdaterSessionEnd, launch_updater, notify_startup_complete,
};
pub use types::{AvailableUpdate, UpdateCheckOutcome, UpdateCheckSource, UpdatePackageKind};

// ======================================================================
// 定数
// ======================================================================

/// アプリの表示名 (更新の画面やメッセージボックスの題名に使う)
pub(crate) const APP_NAME: &str = "Lokutrans";

/// 常駐アプリが多重起動の検出に使うミューテックス名
///
/// 更新プログラムは、これが無くなったことで常駐アプリの終了を確かめる
pub const INSTANCE_MUTEX_NAME: &str = if cfg!(debug_assertions) {
    "lokutrans-GnudMna-debug"
} else {
    "lokutrans-GnudMna"
};

/// 常駐アプリと更新プログラムが使う名前付きイベントの接頭辞 (開発版は製品版と分ける)
pub(crate) const OBJECT_NAME_PREFIX: &str = INSTANCE_MUTEX_NAME;

/// GitHub REST API のベース URL (最新リリースの照会)
pub(crate) const GITHUB_API_BASE_URL: &str = "https://api.github.com";
/// GitHub のベース URL (リリースアセットのダウンロード)
pub(crate) const GITHUB_BASE_URL: &str = "https://github.com";
/// GitHub リポジトリ所有者
pub(crate) const RELEASE_OWNER: &str = "GnudMna";
/// GitHub リポジトリ名
pub(crate) const RELEASE_REPO: &str = "lokutrans";
/// 更新作業ディレクトリ名 (`%TEMP%` 直下)
pub(crate) const UPDATE_WORK_DIR_NAME: &str = "lokutrans-update";

// ======================================================================
// パブリック関数
// ======================================================================

/// ビルド時に埋め込まれたアプリバージョンを返す
///
/// 本体とワークスペースの版を共有しているため、本体の版と一致する
///
/// # Returns
/// * `&'static str` - `CARGO_PKG_VERSION`
#[must_use]
pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
