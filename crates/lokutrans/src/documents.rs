//! 配布物に同梱する文書の場所の解決と表示、訳したファイルの表示
//!
//! 利用者向けドキュメント・`LICENSE`・`THIRD_PARTY_NOTICES` を、MSI とポータブルのどちらの配置からも探す
//! 開発ビルドなど同梱されていない環境では見つからないものとして扱う

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::update::system_exe::{system32_exe, windows_dir_exe};

// ======================================================================
// 定数
// ======================================================================

/// MSI の実行ファイルを置くサブフォルダ名 (文書は一つ上の階層に置く)
const MSI_BIN_DIR_NAME: &str = "bin";

// ======================================================================
// 型
// ======================================================================

/// 配布物に同梱する文書
///
/// 画面とは `user-docs` / `license` / `third-party-notices` の名前でやり取りする
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum BundledDocument {
    /// 利用者向けドキュメント (`docs/index.html`)
    UserDocs,
    /// アプリ本体のライセンス (`LICENSE`)
    License,
    /// 第三者ソフトウェアのライセンス表示 (`THIRD_PARTY_NOTICES`)
    ThirdPartyNotices,
}

impl BundledDocument {
    /// 配布フォルダの直下からの相対パス
    ///
    /// # Arguments
    /// * `self` - 同梱ドキュメントの種類
    ///
    /// # Returns
    /// * `&'static str` - `/` 区切りの相対パス
    #[must_use]
    pub fn relative_path(self) -> &'static str {
        match self {
            Self::UserDocs => "docs/index.html",
            Self::License => "LICENSE",
            Self::ThirdPartyNotices => "THIRD_PARTY_NOTICES",
        }
    }

    /// 同梱先を探し、実在するファイルのパスを返す
    ///
    /// # Arguments
    /// * `self` - 同梱ドキュメントの種類
    ///
    /// # Returns
    /// * `Option<PathBuf>` - 見つかったパス。同梱されていなければ `None`
    #[must_use]
    pub fn locate(self) -> Option<PathBuf> {
        self.locate_in(paths::install_dir().as_deref()?)
    }

    /// 指定した実行ファイルのフォルダに対する同梱先を探す
    ///
    /// ポータブルは実行ファイルと同じフォルダ、MSI は `bin` の一つ上のフォルダに置く
    ///
    /// # Arguments
    /// * `install_dir` - 実行ファイルがあるディレクトリ
    ///
    /// # Returns
    /// * `Option<PathBuf>` - 見つかったパス。同梱されていなければ `None`
    #[must_use]
    pub fn locate_in(self, install_dir: &Path) -> Option<PathBuf> {
        let root = if paths::is_portable_install(install_dir) {
            install_dir
        } else if install_dir
            .file_name()
            .is_some_and(|name| name == MSI_BIN_DIR_NAME)
        {
            install_dir.parent()?
        } else {
            install_dir
        };
        // `/` 区切りのまま join すると区切りが混在し、explorer.exe が文書として解釈できない
        let path = self
            .relative_path()
            .split('/')
            .fold(root.to_path_buf(), |path, part| path.join(part));
        path.is_file().then_some(path)
    }

    /// 既定のアプリで開く
    ///
    /// ドキュメントはブラウザ、ライセンスはメモ帳で開く。拡張子の無いファイルでも
    /// 「アプリの選択」を出さずに読めるよう、テキストは関連付けに頼らない
    ///
    /// # Arguments
    /// * `path` - `locate` が返したパス
    ///
    /// # Returns
    /// * `io::Result<()>` - 成功時は `()`
    ///
    /// # Errors
    /// システムフォルダを取得できない、またはプロセスを起動できない場合
    pub fn open(self, path: &Path) -> io::Result<()> {
        match self {
            Self::UserDocs => spawn_explorer(path),
            Self::License | Self::ThirdPartyNotices => Command::new(system32_exe("notepad.exe")?)
                .arg(path)
                .spawn()
                .map(drop),
        }
    }
}

// ======================================================================
// 訳したファイル
// ======================================================================

/// ファイルを関連付けられたアプリで開く
///
/// # Arguments
/// * `path` - 開くファイル
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// システムフォルダを取得できない、またはプロセスを起動できない場合
pub fn open_file(path: &Path) -> io::Result<()> {
    spawn_explorer(path)
}

/// 空白の無いパスでも引用符で囲んで explorer.exe に渡す
///
/// 標準の引用は空白があるときだけ行われ、explorer はカンマを区切りと解釈するため
/// `a,b.docx` のようなパスが別の意味になる。パスに `"` は含まれない
///
/// # Arguments
/// * `path` - 開くファイル
///
/// # Errors
/// システムフォルダを取得できない、またはプロセスを起動できない場合
fn spawn_explorer(path: &Path) -> io::Result<()> {
    Command::new(windows_dir_exe("explorer.exe")?)
        .raw_arg(format!("\"{}\"", path.display()))
        .spawn()
        .map(drop)
}

/// Web ページを既定のブラウザで開く
///
/// `https://` で始まる URL だけを受け付ける。ファイルやほかのプロトコルを開かないため
///
/// # Arguments
/// * `url` - 開くページ
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// `https://` で始まらない、システムフォルダを取得できない、またはプロセスを起動できない場合
pub fn open_web_page(url: &str) -> io::Result<()> {
    if !is_web_page(url) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("https のページではありません: {url}"),
        ));
    }
    Command::new(windows_dir_exe("explorer.exe")?)
        .arg(url)
        .spawn()
        .map(drop)
}

/// エクスプローラーでファイルを選んだ状態のフォルダを開く
///
/// # Arguments
/// * `path` - 選ぶファイル
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// システムフォルダを取得できない、またはプロセスを起動できない場合
pub fn reveal_file(path: &Path) -> io::Result<()> {
    // `/select,` とパスの組は 1 つの引数として渡す。標準の引用だと全体が囲まれて解釈されない
    Command::new(windows_dir_exe("explorer.exe")?)
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(drop)
}

/// 開いてよい Web ページの URL か
///
/// # Arguments
/// * `url` - 調べる URL
///
/// # Returns
/// * `bool` - `https://` で始まり、引数の区切りになる空白や引用符を含まなければ `true`
fn is_web_page(url: &str) -> bool {
    url.starts_with("https://")
        && !url
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '"')
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::TempDir;

    fn touch(root: &Path, relative: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, b"x").expect("write");
    }

    /// https のページだけを開く対象にすること
    #[test]
    fn only_https_pages_are_opened() {
        assert!(is_web_page("https://huggingface.co/staka/fugumt-en-ja"));
        assert!(!is_web_page("http://example.com/"));
        assert!(!is_web_page("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_web_page(r"C:\Windows\notepad.exe"));
        assert!(!is_web_page("https://example.com/ \"-x\""));
        assert!(open_web_page("file:///C:/").is_err());
    }

    /// ポータブルは実行ファイルと同じフォルダの文書を返すこと
    #[test]
    fn portable_finds_documents_beside_exe() {
        let guard = TempDir::new("documents-portable");
        let root = guard.path();
        fs::write(root.join(paths::PORTABLE_MARKER_FILE), b"").expect("marker");
        touch(root, "docs/index.html");
        touch(root, "LICENSE");

        assert_eq!(
            BundledDocument::UserDocs.locate_in(root),
            Some(root.join("docs/index.html"))
        );
        assert_eq!(
            BundledDocument::License.locate_in(root),
            Some(root.join("LICENSE"))
        );
        // 生成されていない文書は見つからない
        assert_eq!(BundledDocument::ThirdPartyNotices.locate_in(root), None);
    }

    /// 見つけたパスに `/` が混ざらないこと
    ///
    /// 混在すると explorer.exe が文書ではなく「ドキュメント」フォルダを開く
    #[test]
    fn located_path_has_no_forward_slash() {
        let guard = TempDir::new("documents-separator");
        let root = guard.path();
        fs::write(root.join(paths::PORTABLE_MARKER_FILE), b"").expect("marker");
        touch(root, "docs/index.html");

        let path = BundledDocument::UserDocs.locate_in(root).expect("located");
        assert!(!path.to_string_lossy().contains('/'), "{}", path.display());
    }

    /// MSI は `bin` の一つ上のフォルダの文書を返すこと
    #[test]
    fn msi_finds_documents_above_bin() {
        let guard = TempDir::new("documents-msi");
        let root = guard.path();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("bin");
        touch(root, "THIRD_PARTY_NOTICES");

        assert_eq!(
            BundledDocument::ThirdPartyNotices.locate_in(&bin),
            Some(root.join("THIRD_PARTY_NOTICES"))
        );
        // 実行ファイル側には探しに行かない
        touch(&bin, "LICENSE");
        assert_eq!(BundledDocument::License.locate_in(&bin), None);
    }

    /// ポータブルは親フォルダの文書を拾わないこと
    #[test]
    fn portable_ignores_parent_documents() {
        let guard = TempDir::new("documents-portable-parent");
        let root = guard.path();
        let app = root.join("app");
        fs::create_dir_all(&app).expect("app");
        fs::write(app.join(paths::PORTABLE_MARKER_FILE), b"").expect("marker");
        touch(root, "LICENSE");

        assert_eq!(BundledDocument::License.locate_in(&app), None);
    }
}
