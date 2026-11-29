use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::error::UpdateError;
use super::paths::is_portable_mode;

/// GitHub API の最新リリース (使う項目のみ)
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct LatestRelease {
    /// リリースタグ (例: `v0.1.0`)
    pub tag_name: String,
    /// プレリリースとして公開されているか (欠落時は `false`)
    #[serde(default)]
    pub prerelease: bool,
    /// リリースアセット一覧
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// GitHub リリースのアセット要素
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ReleaseAsset {
    /// アセットファイル名
    pub name: String,
    /// バイトサイズ
    #[serde(default)]
    pub size: u64,
    /// アセットの digest (例: `sha256:<hex>`)
    #[serde(default)]
    pub digest: Option<String>,
}

/// インストール形態に応じて選ぶ配布物の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePackageKind {
    /// MSI インストーラー
    Msi,
    /// ポータブル ZIP
    PortableZip,
}

impl UpdatePackageKind {
    /// 現在の実行形態から配布物種別を返す
    ///
    /// # Returns
    /// * `Self` - ポータブルなら ZIP、それ以外は MSI
    #[must_use]
    pub fn current() -> Self {
        if is_portable_mode() {
            Self::PortableZip
        } else {
            Self::Msi
        }
    }

    /// インストール先から配布物種別を返す
    ///
    /// 更新プログラムは `%TEMP%` から動くため、実行中のファイルではなく渡されたフォルダで判定する
    ///
    /// # Arguments
    /// * `install_dir` - `lokutrans.exe` のあるフォルダ
    ///
    /// # Returns
    /// * `Self` - `portable` マーカーがあれば `PortableZip`、それ以外は `Msi`
    #[must_use]
    pub fn for_install_dir(install_dir: &Path) -> Self {
        if crate::paths::is_portable_install(install_dir) {
            Self::PortableZip
        } else {
            Self::Msi
        }
    }
}

/// 適用可能な更新アセット
#[derive(Debug, Clone)]
pub struct AvailableUpdate {
    /// 現在のアプリバージョン (`SemVer`、`v` なし)
    pub current_version: String,
    /// 最新バージョン (`SemVer`、`v` なし)
    pub latest_version: String,
    /// リリースタグ (例: `v0.1.0`)
    pub tag: String,
    /// ダウンロードするアセット名
    pub asset_name: String,
    /// アセットサイズ (バイト)
    pub size: u64,
    /// 期待する SHA-256 (小文字16進 64 桁)
    pub sha256: String,
}

/// 更新確認の結果
#[derive(Debug, Clone)]
pub enum UpdateCheckOutcome {
    /// 最新版を利用中
    UpToDate {
        /// 現在のバージョン
        current_version: String,
        /// リモートの最新バージョン
        latest_version: String,
    },
    /// 新しい版が利用可能
    Available(AvailableUpdate),
    /// 確認に失敗
    Error {
        /// ユーザー向けメッセージ
        message: String,
    },
}

impl UpdateCheckOutcome {
    pub(crate) fn from_error(err: &UpdateError) -> Self {
        Self::Error {
            message: err.to_string(),
        }
    }
}

impl From<UpdateError> for UpdateCheckOutcome {
    fn from(err: UpdateError) -> Self {
        Self::from_error(&err)
    }
}

impl From<&UpdateError> for UpdateCheckOutcome {
    fn from(err: &UpdateError) -> Self {
        Self::from_error(err)
    }
}

/// 検証を終え、インストールできる状態の配布物
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreparedPackage {
    /// 検証済みの MSI
    Msi {
        /// ダウンロードした MSI
        path: PathBuf,
    },
    /// 展開済みのポータブル配布物
    Portable {
        /// 展開ルート (新しい `lokutrans.exe` があるフォルダ)
        source_dir: PathBuf,
    },
}

/// 配布物のインストール結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallOutcome {
    /// インストールが完了した
    Installed,
    /// 完了に Windows の再起動が必要
    RebootRequired,
}

/// 更新確認の起動元
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateCheckSource {
    /// 翻訳ウィンドウ
    Window,
    /// トレイメニュー
    Tray,
    /// 起動時の自動確認
    Startup,
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 型付きエラーを表示文言のまま結果へ写すこと
    #[test]
    fn outcomes_from_error_keep_display_message() {
        let error = UpdateError::CheckHttp { status: 503 };
        let expected = error.to_string();

        let UpdateCheckOutcome::Error { message } = UpdateCheckOutcome::from(&error) else {
            panic!("expected check Error");
        };
        assert_eq!(message, expected);
        let UpdateCheckOutcome::Error { message } = UpdateCheckOutcome::from(error.clone()) else {
            panic!("expected check Error");
        };
        assert_eq!(message, expected);
    }

    /// 実行形態の判定と配布物種別が一致すること
    #[test]
    fn package_kind_follows_portable_mode() {
        let expected = if is_portable_mode() {
            UpdatePackageKind::PortableZip
        } else {
            UpdatePackageKind::Msi
        };
        assert_eq!(UpdatePackageKind::current(), expected);
    }
}
