//! 入力のトークン見積もり
//!
//! 実 `SentencePiece` ではなく文字種の目安。モデルを読み込む前の長文注意に使う
//! 読み込み済みのモデルではトークナイザで数える (`InferenceBackend::count_tokens`)

use super::TRANSLATE_SPLIT_TOKENS;
use super::segment::SegmentPlan;
use crate::layout::TextLayout;

/// ラテン連続を `SentencePiece` に近いトークン数へ換算する
///
/// # Arguments
/// * `len` - 連続する ASCII 英字の数
///
/// # Returns
/// * `usize` - 4 字で 1 トークン。空なら 0
fn latin_run_tokens(len: usize) -> usize {
    if len == 0 { 0 } else { len.div_ceil(4) }
}

/// 文字種から `SentencePiece` に近いトークン数を見積もる
///
/// ラテン連続は 4 字で 1 トークン、それ以外の非空白は 1 字 1 トークン
/// 実際より多めに見積もり、切り捨てを取りこぼしにくくする
///
/// # Arguments
/// * `text` - 見積もる文
///
/// # Returns
/// * `usize` - 見積もりトークン数
#[must_use]
pub fn estimate_spm_tokens(text: &str) -> usize {
    let mut tokens = 0_usize;
    let mut latin_run = 0_usize;
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            latin_run = latin_run.saturating_add(1);
            continue;
        }
        tokens = tokens.saturating_add(latin_run_tokens(latin_run));
        latin_run = 0;
        if ch.is_whitespace() {
            continue;
        }
        tokens = tokens.saturating_add(1);
    }
    tokens.saturating_add(latin_run_tokens(latin_run))
}

/// 訳す前に、分けても出力上限へ届きそうな文の数を返す
///
/// 長い文は読点・カンマ・セミコロンで分けて訳すため、区切りの無い部分が
/// 512 トークン相当を超える文だけを数える。トークン数は見積もり
///
/// # Arguments
/// * `text` - 入力全体
///
/// # Returns
/// * `usize` - 長い文の数
#[must_use]
pub fn count_long_sentences(text: &str) -> usize {
    let layout = TextLayout::parse(text);
    let sentences = layout.sentences();
    SegmentPlan::new(
        &sentences,
        TRANSLATE_SPLIT_TOKENS,
        false,
        estimate_spm_tokens,
    )
    .count_oversized(estimate_spm_tokens)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// ラテンは 4 字で 1 トークン、仮名は 1 字 1 トークンであること
    #[test]
    fn estimate_spm_tokens_counts_latin_and_kana() {
        assert_eq!(estimate_spm_tokens(""), 0);
        assert_eq!(estimate_spm_tokens("abcd"), 1);
        assert_eq!(estimate_spm_tokens("abcde"), 2);
        assert_eq!(estimate_spm_tokens("あ"), 1);
        assert_eq!(estimate_spm_tokens("a あ"), 2);
        assert_eq!(estimate_spm_tokens("   "), 0);
    }

    /// 短い文は長い文に数えないこと
    #[test]
    fn count_long_sentences_ignores_short_text() {
        assert_eq!(count_long_sentences("短い文です。"), 0);
        assert_eq!(count_long_sentences(&"あ".repeat(511)), 0);
        assert_eq!(count_long_sentences(&"a".repeat(2044)), 0);
    }

    /// 出力上限相当の 1 文を長い文と数えること
    #[test]
    fn count_long_sentences_flags_decode_limit() {
        assert_eq!(count_long_sentences(&"あ".repeat(512)), 1);
        assert_eq!(count_long_sentences(&"a".repeat(2048)), 1);
        let mixed = format!("{}。短い。", "い".repeat(512));
        assert_eq!(count_long_sentences(&mixed), 1);
    }

    /// 読点やカンマで分けられる長い文は数えないこと
    #[test]
    fn count_long_sentences_ignores_splittable_sentence() {
        let half = "あ".repeat(300);
        assert_eq!(count_long_sentences(&format!("{half}、{half}。")), 0);
        let words = "word ".repeat(400);
        assert_eq!(count_long_sentences(&format!("{words}, {words}.")), 0);
    }
}
