//! ポータブル配布の判定と実行ファイル検出
//!
//! マーカーとデータフォルダの名前は本体 (`lokutrans::paths`) もここから参照する

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

// ======================================================================
// 定数
// ======================================================================

/// 本体の実行ファイル名
pub const APP_EXE_NAME: &str = "lokutrans.exe";
/// 実行ファイル隣に置くポータブルマーカー
pub const PORTABLE_MARKER_FILE: &str = "portable";
/// ポータブル時のユーザーデータディレクトリ名 (差し替え時は上書きしない)
pub const PORTABLE_DATA_DIR_NAME: &str = "data";

// ======================================================================
// パブリック関数
// ======================================================================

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

/// 実行ファイル隣に `portable` マーカーがあればポータブル配布とみなす
///
/// 判定は初回呼び出し時の一度だけで、以後はプロセス終了まで固定する
///
/// # Returns
/// * `bool` - ポータブルなら `true`
#[must_use]
pub fn is_portable_mode() -> bool {
    static PORTABLE: OnceLock<bool> = OnceLock::new();
    *PORTABLE.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(is_portable_install))
            .unwrap_or(false)
    })
}

/// 本体の実行ファイル名 (`lokutrans.exe`) を返す
///
/// # Returns
/// * `String` - 実行ファイル名
pub(crate) fn portable_exe_name() -> String {
    APP_EXE_NAME.to_owned()
}

/// `dir` 直下に実行ファイルがあるか探す
///
/// # Arguments
/// * `source_dir` - 展開先ディレクトリ
///
/// # Returns
/// * `Option<PathBuf>` - 見つかった実行ファイル
pub(crate) fn find_portable_exe(source_dir: &Path) -> Option<PathBuf> {
    let expected = portable_exe_name();
    let direct = source_dir.join(&expected);
    if direct.is_file() {
        return Some(direct);
    }

    let entries = std::fs::read_dir(source_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if name.eq_ignore_ascii_case(&expected) {
            return Some(path);
        }
    }
    None
}

// ======================================================================
// テスト
// ======================================================================

/// 後始末としてファイルを消す。失敗しても処理は続けるが、`NotFound` 以外はログに残す
pub(crate) fn remove_file_best_effort(path: impl AsRef<Path>) {
    let path = path.as_ref();
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("ファイルを消せません: {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// 展開直下の exe を検出できるようにすること
    #[test]
    fn find_portable_exe_finds_case_insensitive_name() {
        let root_guard = TempDir::new("portable-find");
        let root = root_guard.path().to_path_buf();
        std::fs::write(root.join("LOKUTRANS.EXE"), b"x").expect("exe");

        let found = find_portable_exe(&root).expect("found");
        let name = found.file_name().and_then(|value| value.to_str()).unwrap();
        assert!(name.eq_ignore_ascii_case(&portable_exe_name()));
    }

    /// `portable` マーカーの有無でポータブル配布を判定すること
    #[test]
    fn portable_install_follows_marker() {
        let dir = TempDir::new("portable-marker");
        assert!(!is_portable_install(dir.path()));

        std::fs::write(dir.join(PORTABLE_MARKER_FILE), b"").expect("marker");
        assert!(is_portable_install(dir.path()));
    }
}
