//! 行末ハイフンが単語の分割か複合語の一部かの判定
//!
//! 辞書を持たないので、複合語として頻出する形だけを残し、それ以外は分割とみなす
//! PDF 抽出とテキストの折り返し結合の両方が使う

// ======================================================================
// 定数
// ======================================================================

/// 前半にあれば複合語とみなす語 (`well-known` / `long-term`)
const COMPOUND_HEADS: [&str; 18] = [
    "well", "ill", "self", "non", "all", "high", "low", "long", "short", "real", "full", "half",
    "open", "cross", "least", "most", "state", "double",
];
/// 後半にあれば複合語とみなす語 (`state-of-the-art` の `art` / `rule-based` の `based`)
const COMPOUND_TAILS: [&str; 24] = [
    "known", "based", "free", "like", "wide", "level", "time", "term", "scale", "art", "date",
    "line", "off", "out", "of", "to", "the", "in", "on", "by", "fold", "shot",
    // フランス語 (`peut-être` / `vis-à-vis`)
    "être", "à",
];
/// 前半が複合語の頭でも、続く語がこれなら語尾の分割とみなす
const WORD_ENDINGS: [&str; 10] = [
    "ly", "er", "ers", "est", "ing", "ed", "ness", "s", "es", "ion",
];

// ======================================================================
// パブリック関数
// ======================================================================

/// 行末ハイフンを取り除いて前後の行をつなぐべきかを返す
///
/// 前半が英字で終わり、複合語として頻出する形 (多段の複合語・`well-known` など) でなければ取り除く
///
/// # Arguments
/// * `before` - ハイフンを除いた、行末までの本文
/// * `next` - 次の行 (小文字始まりを前提とする)
///
/// # Returns
/// * `bool` - ハイフンを取り除くなら `true`、残して空白なしでつなぐなら `false`
#[must_use]
pub(crate) fn should_remove(before: &str, next: &str) -> bool {
    if !before.chars().next_back().is_some_and(char::is_alphabetic) {
        return false;
    }
    let token = before.rsplit(char::is_whitespace).next().unwrap_or(before);
    // 直前の語がすでにハイフンを含む多段の複合語 (`state-of-the-`)
    if token.contains('-') {
        return false;
    }
    let head = token.to_ascii_lowercase();
    // 1 文字の接頭辞 (`e-mail` / `x-ray`)
    if head.chars().count() == 1 {
        return false;
    }
    let tail = leading_letters(next).to_ascii_lowercase();
    if COMPOUND_TAILS.contains(&tail.as_str()) {
        return false;
    }
    !COMPOUND_HEADS.contains(&head.as_str()) || WORD_ENDINGS.contains(&tail.as_str())
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 先頭の連続するラテン文字 (アクセント付きを含む) を返す
///
/// 空白なしで続く日本語や韓国語などは、語に含めない
fn leading_letters(text: &str) -> &str {
    let end = text
        .find(|ch: char| {
            !(ch.is_alphabetic() && matches!(ch, '\0'..='\u{024f}' | '\u{1e00}'..='\u{1eff}'))
        })
        .unwrap_or(text.len());
    &text[..end]
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 語の途中で分けられたハイフンは取り除くこと
    #[test]
    fn removes_hyphen_inside_a_word() {
        assert!(should_remove("Machine trans", "lation is useful."));
        assert!(should_remove("inter", "rupt sources"));
        assert!(should_remove("in", "formation"));
    }

    /// 複合語のハイフンは残すこと
    #[test]
    fn keeps_hyphen_of_compound_words() {
        // 前半が複合語の頭
        assert!(!should_remove("a well", "known method"));
        assert!(!should_remove("the long", "term plan"));
        // 後半が複合語の尾
        assert!(!should_remove("rule", "based systems"));
        // 多段の複合語
        assert!(!should_remove("a state-of-the", "art model"));
        // 1 文字の接頭辞
        assert!(!should_remove("send an e", "mail"));
    }

    /// 複合語の頭でも語尾が続くときは分割とみなすこと
    #[test]
    fn removes_hyphen_before_word_ending() {
        assert!(should_remove("it was high", "ly unlikely"));
    }

    /// 複合語の後半に日本語や韓国語が続いても、ハイフンを残すこと
    #[test]
    fn keeps_hyphen_of_compound_followed_by_other_scripts() {
        assert!(!should_remove("これは rule", "basedの手法です"));
        assert!(!should_remove("AI", "basedの機能"));
        assert!(!should_remove("rule", "based입니다"));
        assert!(!should_remove("rule", "basedметод"));
    }

    /// 前半が英字で終わらないときは取り除かないこと
    #[test]
    fn keeps_hyphen_after_non_letter() {
        assert!(!should_remove("a 10", "year plan"));
        assert!(!should_remove("", "year"));
    }
}
