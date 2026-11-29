//! 翻訳するファイルの大きさが目安を超えていないかの確認
//!
//! どの形式も、超えていても翻訳は止めない。ファイルを丸ごとメモリへ読むため、
//! 大きなファイルでは時間とメモリを多く使うことを、翻訳の前に知らせるためのもの

use std::fs;
use std::path::Path;

use crate::error::format_bytes;
use crate::htmlfile::HtmlFormat;
use crate::pdf;
use crate::textfile::TextFormat;
use crate::wordfile;

// ======================================================================
// 定数
// ======================================================================

/// PDF の大きさの目安 (バイト)。画像を含むため、テキストや HTML より大きくする
const PDF_WARN_BYTES: u64 = 64 * 1024 * 1024;
/// テキスト・Markdown・字幕・HTML・XHTML の大きさの目安 (バイト)
const TEXT_WARN_BYTES: u64 = 16 * 1024 * 1024;
/// MHTML の大きさの目安 (バイト)。画像などを含むため HTML より大きくする
const MHTML_WARN_BYTES: u64 = 64 * 1024 * 1024;
/// Word 文書の大きさの目安 (バイト)。画像などを含むため PDF とそろえる
const WORD_WARN_BYTES: u64 = 64 * 1024 * 1024;

// ======================================================================
// 型
// ======================================================================

/// 目安を超えた大きさのファイルの警告
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeWarning {
    /// ファイルのバイト数
    pub size: u64,
    /// 目安のバイト数
    pub threshold: u64,
}

impl SizeWarning {
    /// 利用者へ見せる警告の文言を返す
    ///
    /// # Arguments
    /// * `self` - 警告
    ///
    /// # Returns
    /// * `String` - サイズと目安を添えた文言
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "ファイルが大きいため (サイズ {} / 目安 {})、時間とメモリを多く使います。メモリが足りないと失敗することがあります",
            format_bytes(self.size),
            format_bytes(self.threshold)
        )
    }
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 形式ごとの目安を超えたファイルか調べる
///
/// 警告するだけで、翻訳は止めない。対応していない形式と、大きさを読めないファイルは警告しない
///
/// # Arguments
/// * `path` - 調べるファイル
///
/// # Returns
/// * `Option<SizeWarning>` - 目安を超えていれば警告
#[must_use]
pub fn size_warning(path: &Path) -> Option<SizeWarning> {
    let threshold = threshold_for(path)?;
    let size = fs::metadata(path).ok()?.len();
    warn_if_over(size, threshold)
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 拡張子から、そのファイルの大きさの目安を決める
fn threshold_for(path: &Path) -> Option<u64> {
    if pdf::is_pdf(path) {
        Some(PDF_WARN_BYTES)
    } else if TextFormat::from_path(path).is_some() {
        Some(TEXT_WARN_BYTES)
    } else if wordfile::is_word_file(path) {
        Some(WORD_WARN_BYTES)
    } else {
        HtmlFormat::from_path(path).map(|format| match format {
            HtmlFormat::Mhtml => MHTML_WARN_BYTES,
            HtmlFormat::Html | HtmlFormat::Xhtml => TEXT_WARN_BYTES,
        })
    }
}

/// 大きさが目安を超えていれば警告にする (ちょうど目安は警告しない)
fn warn_if_over(size: u64, threshold: u64) -> Option<SizeWarning> {
    (size > threshold).then_some(SizeWarning { size, threshold })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// 拡張子ごとに目安が決まり、対応していない形式には無いこと
    #[test]
    fn threshold_depends_on_format() {
        assert_eq!(threshold_for(Path::new("a.pdf")), Some(PDF_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.TXT")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.md")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.srt")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.vtt")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.html")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.xhtml")), Some(TEXT_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.mhtml")), Some(MHTML_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.docx")), Some(WORD_WARN_BYTES));
        assert_eq!(threshold_for(Path::new("a.doc")), None);
    }

    /// 目安ちょうどは警告せず、1 バイトでも超えれば警告すること
    #[test]
    fn warns_only_above_threshold() {
        assert_eq!(warn_if_over(TEXT_WARN_BYTES, TEXT_WARN_BYTES), None);
        assert_eq!(
            warn_if_over(TEXT_WARN_BYTES + 1, TEXT_WARN_BYTES),
            Some(SizeWarning {
                size: TEXT_WARN_BYTES + 1,
                threshold: TEXT_WARN_BYTES,
            })
        );
    }

    /// 小さいファイルと存在しないファイルは警告しないこと
    #[test]
    fn small_and_missing_files_do_not_warn() {
        let guard = TempDir::new("filesize");
        let small = guard.path().join("a.txt");
        fs::write(&small, "hello").expect("write");
        assert_eq!(size_warning(&small), None);
        assert_eq!(size_warning(&guard.path().join("none.pdf")), None);
    }

    /// 警告の文言にサイズと目安が入ること
    #[test]
    fn message_names_size_and_threshold() {
        let warning = SizeWarning {
            size: 100 * 1024 * 1024,
            threshold: PDF_WARN_BYTES,
        };
        let message = warning.message();
        assert!(message.contains("100 MB"));
        assert!(message.contains("64 MB"));
    }
}
