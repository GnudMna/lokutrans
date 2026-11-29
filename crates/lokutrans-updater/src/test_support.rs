//! ユニットテスト共通の補助
//!
//! 一時ディレクトリをテストごとに一意な名前で作り、スコープを抜けると片付ける

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// ======================================================================
// 一時ディレクトリ
// ======================================================================

/// テスト用の一時ディレクトリ
///
/// `%TEMP%/lokutrans-updater-tests` 配下に作り、`Drop` で中身ごと消す
/// テストが panic しても片付く
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// 一意な名前の空ディレクトリを作る
    ///
    /// 同一プロセス内の並列テストでも衝突しないよう、プロセス ID と連番を付ける
    ///
    /// # Arguments
    /// * `name` - ディレクトリ名の接頭辞
    ///
    /// # Returns
    /// * `Self` - 作成済みの一時ディレクトリ
    ///
    /// # Panics
    /// ディレクトリを作れない場合
    pub(crate) fn new(name: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let path = std::env::temp_dir()
            .join("lokutrans-updater-tests")
            .join(format!("{name}-{}-{seq}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    /// ディレクトリのパスを返す
    ///
    /// # Arguments
    /// * `self` - 一時ディレクトリ
    ///
    /// # Returns
    /// * `&Path` - 作成済みディレクトリ
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// 配下のパスを返す (作成はしない)
    ///
    /// # Arguments
    /// * `self` - 一時ディレクトリ
    /// * `relative` - 相対パス
    ///
    /// # Returns
    /// * `PathBuf` - 結合したパス
    pub(crate) fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.path.join(relative)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 作成したディレクトリを破棄時に中身ごと消すこと
    #[test]
    fn temp_dir_is_removed_on_drop() {
        let dir = TempDir::new("support-drop");
        let kept = dir.path().to_path_buf();
        std::fs::create_dir_all(dir.join("nested")).expect("nested");
        std::fs::write(dir.join("nested").join("file.txt"), b"x").expect("write");
        assert!(kept.is_dir());

        drop(dir);
        assert!(!kept.exists());
    }

    /// 同じ接頭辞でも別のディレクトリになること
    #[test]
    fn temp_dir_names_are_unique() {
        let first = TempDir::new("support-unique");
        let second = TempDir::new("support-unique");
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir());
        assert!(second.path().is_dir());
    }
}
