//! 翻訳するファイルの内容
//!
//! ファイルを 1 度だけ読み、その内容を途中経過の識別子と翻訳の両方に使う
//! 読んだ後にファイルが書き換わっても、識別子と訳した内容が食い違わないようにするため

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::DEFAULT_MAX_PART_BYTES;
use crate::error::{Error, TextFileError};

// ======================================================================
// 型
// ======================================================================

/// 読み込んだ、翻訳するファイル
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// ファイルのパス (形式の判別と保存先に使う)
    path: PathBuf,
    /// ファイルの内容
    bytes: Vec<u8>,
    /// ZIP の部品 1 つを展開してよい上限 (バイト。Word 文書で使う)
    max_part_bytes: u64,
}

impl SourceFile {
    /// ファイルを丸ごと読み込む
    ///
    /// 元のファイルを開いたままにしない (同じパスへ上書き保存できる)
    /// 大きさでは断らない (大きなファイルの警告は `filesize::size_warning` が翻訳の前に出す)
    ///
    /// # Arguments
    /// * `path` - 読み込むファイル
    ///
    /// # Returns
    /// * `Result<Self, Error>` - 読み込んだファイル
    ///
    /// # Errors
    /// 読み込めない場合
    pub fn read(path: &Path) -> Result<Self, Error> {
        let bytes = fs::read(path).map_err(|error| TextFileError::Read {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        Ok(Self::new(path, bytes))
    }

    /// 読み込み済みの内容から作る
    ///
    /// # Arguments
    /// * `path` - ファイルのパス
    /// * `bytes` - ファイルの内容
    ///
    /// # Returns
    /// * `Self` - 翻訳するファイル
    #[must_use]
    pub fn new(path: &Path, bytes: Vec<u8>) -> Self {
        Self {
            path: path.to_path_buf(),
            bytes,
            max_part_bytes: DEFAULT_MAX_PART_BYTES,
        }
    }

    /// 展開してよい部品の上限を差し替える
    ///
    /// # Arguments
    /// * `self` - 翻訳するファイル
    /// * `max_part_bytes` - ZIP の部品 1 つを展開してよい上限 (バイト)
    ///
    /// # Returns
    /// * `Self` - 上限を差し替えたファイル
    #[must_use]
    pub const fn with_max_part_bytes(mut self, max_part_bytes: u64) -> Self {
        self.max_part_bytes = max_part_bytes;
        self
    }

    /// ZIP の部品 1 つを展開してよい上限
    ///
    /// # Arguments
    /// * `self` - 翻訳するファイル
    ///
    /// # Returns
    /// * `u64` - 上限 (バイト)
    #[must_use]
    pub const fn max_part_bytes(&self) -> u64 {
        self.max_part_bytes
    }

    /// ファイルのパス
    ///
    /// # Arguments
    /// * `self` - 翻訳するファイル
    ///
    /// # Returns
    /// * `&Path` - パス
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// ファイルの内容
    ///
    /// # Arguments
    /// * `self` - 翻訳するファイル
    ///
    /// # Returns
    /// * `&[u8]` - 内容
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// 存在しないファイルを型付きエラーで断り、あるファイルは中身を返すこと
    #[test]
    fn read_reports_missing_files() {
        let guard = TempDir::new("source-read");
        let missing = guard.path().join("none.txt");
        assert!(matches!(
            SourceFile::read(&missing),
            Err(Error::TextFile(TextFileError::Read { .. }))
        ));
        let present = guard.path().join("a.txt");
        fs::write(&present, "hello").expect("write");
        let source = SourceFile::read(&present).expect("read");
        assert_eq!(source.path(), present);
        assert_eq!(source.bytes(), b"hello");
    }
}
