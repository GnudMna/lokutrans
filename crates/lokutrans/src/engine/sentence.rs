//! 翻訳前の文分割
//!
//! 句点・ピリオドで文を分け、翻訳後は方向に応じた区切りで結合する
//! 英語は略語・URL・省略記号・小数点では切らない
//! 日本語は閉じ括弧や `！` `？` の直後に引用を受ける語が続けば切らない

use crate::detect::TranslationDirection;

/// 日本語の文末記号
const JA_ENDERS: [char; 4] = ['。', '．', '！', '？'];
/// 英語の文末記号
const EN_ENDERS: [char; 3] = ['.', '!', '?'];
/// 文末のあとに文へ含める閉じ記号
const CLOSERS: [char; 10] = ['"', '\'', '”', '’', '」', '』', ')', ']', '）', '】'];

/// 閉じ記号の直後にあれば、引用を受けて文が続くとみなす語
///
/// `は` `が` `で` などは、`はい` `でも` のような文頭の語と紛れるので含めない
const QUOTATIVES: [&str; 6] = ["と", "って", "など", "なんて", "の", "を"];

/// 閉じ記号の無い `！` `？` の直後の `と` に続けば、引用を受けるとみなすひらがなの語
///
/// `とても` `ところで` のような文頭の語と紛れるので、ひらがなが続く `と` はここにある語に限る
const HIRAGANA_AFTER_TO: [&str; 9] = [
    "いう",
    "いった",
    "は",
    "ばかり",
    "ぼく",
    "わたし",
    "つぶや",
    "ささや",
    "どな",
];

/// `と` の後ろがこれなら、引用を受けず次の文の接続語とみなす語
const CONNECTIVES_AFTER_TO: [&str; 8] = [
    "はいえ",
    "はいっても",
    "はいうものの",
    "は言え",
    "は言っても",
    "は言うものの",
    "いうわけで",
    "いうことで",
];

/// `とはいえ` `とは言え` の後ろがこれなら、接続語でなく否定形 (`とは言えない`) とみなす語
const NEGATIONS_AFTER_IE: [&str; 4] = ["ない", "なかっ", "なく", "ません"];

/// 略語判定でトークン先頭から落とす開き括弧・引用符
///
/// 直引用符は開きと閉じが同形なので、`CLOSERS` と重なる
const OPENERS: [char; 11] = ['(', '[', '{', '"', '\'', '“', '‘', '「', '『', '（', '【'];

/// ピリオド直前がこれなら略語として切らない (小文字)
///
/// 肩書きや `e.g.` のように、文末に来ない語だけを置く
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "mz", "dr", "prof", "sr", "jr", "st", "vs", "gen", "col", "rev", "sgt",
    "e.g", "i.e", "n.b", "p.s", "cf",
];

/// 文末にも来る略語 (小文字)
///
/// 直後に文頭らしい語が続くときだけ文末とみなし、それ以外は略語として切らない
const SENTENCE_FINAL_ABBREVIATIONS: &[&str] = &[
    "etc", "inc", "ltd", "corp", "co", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep",
    "sept", "oct", "nov", "dec", "u.s", "u.k", "u.n", "ph.d", "a.m", "p.m", "al", "approx",
];

/// 文頭に来やすい語 (小文字)
///
/// 固有名詞と紛れやすい語は含めない
const SENTENCE_STARTERS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "he", "she", "it", "we", "they", "i",
    "you", "there", "here", "in", "on", "at", "if", "but", "and", "so", "then", "however", "when",
    "what", "who", "how", "why", "as", "for", "our", "my", "his", "her", "their", "its", "to",
    "with", "after", "before", "now", "also", "yes",
];

/// 長い文を分けるときに必ず区切る記号 (読点・全角カンマ・全角セミコロン)
const CLAUSE_DELIMITERS: [char; 3] = ['、', '，', '；'];
/// 直後が空白か末尾のときだけ区切る記号 (`1,000` のような数字の区切りでは切らない)
const SPACED_CLAUSE_DELIMITERS: [char; 2] = [',', ';'];

/// 後ろが数字・開き括弧のときだけ略語とする語 (No. 5 や Eq. (3) は切らない。No. I は切る)
const NUMERIC_ABBREVIATIONS: &[&str] = &[
    "no", "vol", "fig", "figs", "pp", "ch", "sec", "eq", "eqs", "ref", "refs",
];

fn is_ja_ender(ch: char) -> bool {
    JA_ENDERS.contains(&ch)
}

fn is_en_ender(ch: char) -> bool {
    EN_ENDERS.contains(&ch)
}

/// 日英いずれかの文末記号か
pub(crate) fn is_ender(ch: char) -> bool {
    is_ja_ender(ch) || is_en_ender(ch)
}

/// 文末のあとに文へ含める閉じ記号か
pub(crate) fn is_closer(ch: char) -> bool {
    CLOSERS.contains(&ch)
}

fn is_opener(ch: char) -> bool {
    OPENERS.contains(&ch)
}

fn char_after(text: &str, idx: usize, ch: char) -> Option<char> {
    text[idx + ch.len_utf8()..].chars().next()
}

fn char_before(text: &str, idx: usize) -> Option<char> {
    text[..idx].chars().next_back()
}

/// 空白で区切った、`idx` を含むトークンの範囲
fn token_bounds(text: &str, idx: usize) -> (usize, usize) {
    let start = text[..idx]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(i, ch)| i + ch.len_utf8());
    let end = text[idx..]
        .find(|ch: char| ch.is_whitespace())
        .map_or(text.len(), |rel| idx + rel);
    (start, end)
}

fn token_at(text: &str, idx: usize) -> &str {
    let (start, end) = token_bounds(text, idx);
    &text[start..end]
}

fn token_is_url_or_email(token: &str) -> bool {
    let trimmed = token.trim_end_matches(|ch: char| {
        is_ender(ch) || is_closer(ch) || ch == ',' || ch == ';' || ch == ':'
    });
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || (trimmed.contains('@') && trimmed.contains('.'))
}

fn next_non_ws(text: &str, from: usize) -> Option<char> {
    text[from..].chars().find(|ch| !ch.is_whitespace())
}

fn ascii_dot_run_len(text: &str, idx: usize) -> usize {
    text[idx..].chars().take_while(|&ch| ch == '.').count()
}

fn ender_run_continues(text: &str, idx: usize, ch: char) -> bool {
    char_after(text, idx, ch).is_some_and(is_ender)
}

/// 数字に続く `No.` など、次が数字か `(` `[` なら略語 (`Eq. (3)` `Ref. [12]`)
fn is_numeric_abbreviation(stem: &str, after: Option<char>) -> bool {
    NUMERIC_ABBREVIATIONS.contains(&stem)
        && after.is_some_and(|ch| ch.is_ascii_digit() || matches!(ch, '(' | '['))
}

/// `from` 以降の最初の語が文頭に来やすい語か
///
/// 直後が `.` の語 (`A.` のような頭文字) は文頭とみなさない
fn next_word_starts_sentence(text: &str, from: usize) -> bool {
    let rest = text[from..].trim_start().trim_start_matches(is_opener);
    let end = rest
        .find(|ch: char| !ch.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    if end == 0 || rest[end..].starts_with('.') {
        return false;
    }
    SENTENCE_STARTERS.contains(&rest[..end].to_ascii_lowercase().as_str())
}

/// ピリオド直前のトークンから、先頭の開き括弧・引用符を除いた語
fn abbreviation_stem_before(text: &str, idx: usize) -> &str {
    let (start, _) = token_bounds(text, idx);
    text[start..idx].trim_start_matches(is_opener)
}

fn is_abbreviation_period(text: &str, idx: usize, after_end: usize) -> bool {
    let stem = abbreviation_stem_before(text, idx);
    if stem.is_empty() {
        return false;
    }
    let lower = stem.to_ascii_lowercase();
    let next = next_non_ws(text, after_end);
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    if SENTENCE_FINAL_ABBREVIATIONS.contains(&lower.as_str()) {
        return !next_word_starts_sentence(text, after_end);
    }
    is_numeric_abbreviation(&lower, next)
}

/// 単一大文字 + ピリオドのあとに大文字が続く (J. K. Rowling)
///
/// 続く語が文頭らしい語 (`So do I. Then ...`) なら頭文字とせず文末にする
fn is_initial_period(text: &str, idx: usize, after_end: usize) -> bool {
    let stem = abbreviation_stem_before(text, idx);
    let mut chars = stem.chars();
    let Some(letter) = chars.next() else {
        return false;
    };
    if chars.next().is_some() || !letter.is_ascii_uppercase() {
        return false;
    }
    next_non_ws(text, after_end).is_some_and(|ch| ch.is_ascii_uppercase())
        && !next_word_starts_sentence(text, after_end)
}

/// 文の途中を示す小文字か
///
/// 全角の英字は和文の文頭に置くことがあり、ジョージア文字は大文字を使い分けないので除く
pub(crate) fn starts_lowercase(ch: char) -> bool {
    ch.is_lowercase() && !matches!(ch, '\u{10d0}'..='\u{10ff}' | '\u{ff41}'..='\u{ff5a}')
}

/// 半角・全角の数字か
pub(crate) fn is_digit(ch: char) -> bool {
    ch.is_ascii_digit() || ('０'..='９').contains(&ch)
}

/// ピリオドの前後がどちらも数字 (小数点・版番号)
///
/// 半角 `.` は半角数字、全角 `．` は半角・全角どちらの数字も対象にする
fn period_is_decimal(text: &str, idx: usize, ch: char) -> bool {
    let before = char_before(text, idx);
    let after = char_after(text, idx, ch);
    let digit: fn(char) -> bool = if ch == '．' {
        is_digit
    } else {
        |c| c.is_ascii_digit()
    };
    matches!(
        (before, after),
        (Some(prev), Some(next)) if digit(prev) && digit(next)
    )
}

/// 英語の `.` `!` `?` がトークン末 (閉じ記号の手前) にあるか
fn is_last_in_token(text: &str, idx: usize, ch: char) -> bool {
    let mut pos = idx + ch.len_utf8();
    while pos < text.len() {
        let Some(next) = text[pos..].chars().next() else {
            break;
        };
        if is_closer(next) {
            pos += next.len_utf8();
            continue;
        }
        return next.is_whitespace() || is_ender(next);
    }
    true
}

fn is_sentence_end(text: &str, idx: usize, ch: char) -> bool {
    if !is_ender(ch) {
        return false;
    }
    if ender_run_continues(text, idx, ch) {
        return false;
    }

    if ch == '.' {
        let run_start = dot_run_start(text, idx);
        if ascii_dot_run_len(text, run_start) >= 2 {
            return false;
        }
    }

    if ch == '．' && period_is_decimal(text, idx, ch) {
        return false;
    }

    if is_ja_ender(ch) {
        return true;
    }

    let token = token_at(text, idx);
    if token_is_url_or_email(token) && !is_last_in_token(text, idx, ch) {
        return false;
    }

    if !is_last_in_token(text, idx, ch) {
        return false;
    }

    if ch == '.' {
        if period_is_decimal(text, idx, ch) {
            return false;
        }
        let after = idx + ch.len_utf8();
        if is_abbreviation_period(text, idx, after) || is_initial_period(text, idx, after) {
            return false;
        }
        if next_non_ws(text, after).is_some_and(starts_lowercase) {
            return false;
        }
    }

    true
}

fn dot_run_start(text: &str, idx: usize) -> usize {
    let prefix = &text[..idx];
    let dots = prefix.chars().rev().take_while(|&ch| ch == '.').count();
    if dots == 0 { idx } else { prefix.len() - dots }
}

fn absorb_closers(text: &str, mut pos: usize) -> usize {
    while pos < text.len() {
        let Some(ch) = text[pos..].chars().next() else {
            break;
        };
        if !is_closer(ch) {
            break;
        }
        pos += ch.len_utf8();
    }
    pos
}

/// 閉じ記号の後ろが、引用を受ける語で始まるか
pub(crate) fn continues_after_quote(rest: &str) -> bool {
    QUOTATIVES.iter().any(|word| rest.starts_with(word))
}

fn is_hiragana(ch: char) -> bool {
    matches!(ch, '\u{3041}'..='\u{309f}')
}

/// `とはいえ` `とは言え` の後ろが否定形で始まるか
///
/// `ず` は `ずっと` のような別の語と紛れるので、後ろが `に` `じ` `と` かひらがな以外のときに限る
fn starts_with_negation(tail: &str) -> bool {
    NEGATIONS_AFTER_IE.iter().any(|neg| tail.starts_with(neg))
        || tail.strip_prefix('ず').is_some_and(|rest| {
            rest.chars()
                .next()
                .is_none_or(|ch| matches!(ch, 'に' | 'じ' | 'と') || !is_hiragana(ch))
        })
}

/// 閉じ記号の無い `！` `？` の後ろが、引用を受ける語で始まるか
fn continues_after_exclamation(rest: &str) -> bool {
    if rest.starts_with("って") || rest.starts_with("などと") {
        return true;
    }
    rest.strip_prefix('と').is_some_and(|after| {
        // `とはいえ` `ということで` などは文頭に置くので除く
        !CONNECTIVES_AFTER_TO.iter().any(|word| {
            after
                .strip_prefix(word)
                .is_some_and(|tail| !(word.ends_with('え') && starts_with_negation(tail)))
        }) && (HIRAGANA_AFTER_TO.iter().any(|word| after.starts_with(word))
            || after.chars().next().is_some_and(|ch| !is_hiragana(ch)))
    })
}

/// 句点・ピリオドなどで文に分割する
///
/// 空の入力は空の配列を返す
/// 文末記号が無い場合は全体を 1 文とする
/// 略語・URL・省略記号・小数点のピリオドでは切らない
/// 閉じ記号や `！` `？` の直後に `と` などが続く引用でも切らない
///
/// # Arguments
/// * `text` - 分割する入力
///
/// # Returns
/// * `Vec<&str>` - 文のスライス (空入力は空)
#[must_use]
pub fn split_sentences(text: &str) -> Vec<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut result = Vec::new();
    let mut start = 0;

    for (idx, ch) in text.char_indices() {
        if idx < start {
            continue;
        }
        if !is_sentence_end(text, idx, ch) {
            continue;
        }

        let after = idx + ch.len_utf8();
        let next = absorb_closers(text, after);
        let quoted = if next > after {
            continues_after_quote(&text[next..])
        } else {
            matches!(ch, '！' | '？') && continues_after_exclamation(&text[next..])
        };
        if quoted {
            continue;
        }
        let piece = text[start..next].trim();
        if !piece.is_empty() {
            result.push(piece);
        }
        start = next;
    }

    let rest = text[start..].trim();
    if !rest.is_empty() {
        result.push(rest);
    }

    if result.is_empty() {
        vec![trimmed]
    } else {
        result
    }
}

/// 文を読点・カンマ・セミコロンで節に分ける
///
/// 区切り記号は前の節に含め、節をつなげると元の文に戻る
/// 半角のカンマとセミコロンは直後が空白か末尾のときだけ区切る
///
/// # Arguments
/// * `text` - 分ける 1 文
///
/// # Returns
/// * `Vec<&str>` - 連続した節のスライス (空入力は空)
#[must_use]
pub(crate) fn split_clauses(text: &str) -> Vec<&str> {
    let mut clauses = Vec::new();
    let mut start = 0;
    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        let spaced = SPACED_CLAUSE_DELIMITERS.contains(&ch)
            && text[end..].chars().next().is_none_or(char::is_whitespace);
        if CLAUSE_DELIMITERS.contains(&ch) || spaced {
            clauses.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        clauses.push(&text[start..]);
    }
    clauses
}

/// 翻訳結果を方向に応じた区切りで結合する
///
/// # Arguments
/// * `direction` - 訳文が日本語・中国語・タイ語なら空文字、それ以外は空白でつなぐ
/// * `parts` - 文ごとの翻訳結果
///
/// # Returns
/// * `String` - 結合した翻訳文
#[must_use]
pub fn join_translations(direction: TranslationDirection, parts: &[String]) -> String {
    if direction.target_language().joins_without_space() {
        parts.join("")
    } else {
        parts.join(" ")
    }
}

/// 文ごとに方向が違う翻訳結果を結合する
///
/// 前後がどちらも空白を挟まない言語 (日本語など) の訳のときだけ詰め、ほかの言語の訳が絡む境目は空白でつなぐ
/// 方向がすべて同じなら `join_translations` と同じ結果になる
///
/// # Arguments
/// * `directions` - 文ごとの翻訳方向。`parts` と同じ順
/// * `parts` - 文ごとの翻訳結果
///
/// # Returns
/// * `String` - 結合した翻訳文
#[must_use]
pub fn join_directed_translations(directions: &[TranslationDirection], parts: &[String]) -> String {
    let mut joined = String::new();
    let mut previous: Option<TranslationDirection> = None;
    for (index, part) in parts.iter().enumerate() {
        // 方向が足りない分は直前と同じとして扱う
        let direction = directions.get(index).copied().or(previous);
        if let (Some(before), Some(current)) = (previous, direction)
            && !(before.target_language().joins_without_space()
                && current.target_language().joins_without_space())
        {
            joined.push(' ');
        }
        joined.push_str(part);
        previous = direction;
    }
    joined
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// ピリオドの次が ASCII 以外の小文字でも、文を区切らないこと
    #[test]
    fn does_not_split_before_non_ascii_lowercase() {
        for text in ["Des pommes, etc. étaient là.", "Это т. е. пример."] {
            assert_eq!(split_sentences(text).len(), 1, "{text}");
        }
        // 全角の英字や、大文字の別を持たないジョージア文字の前では区切る
        for text in ["Done. ａ案にする。", "ეს არის. ეს არის."] {
            assert_eq!(split_sentences(text).len(), 2, "{text}");
        }
    }

    /// 日本語の句点で文を分割すること
    #[test]
    fn splits_japanese_sentences() {
        assert_eq!(
            split_sentences("これは猫です。かわいいです。"),
            vec!["これは猫です。", "かわいいです。"]
        );
    }

    /// 英語のピリオドで文を分割すること
    #[test]
    fn splits_english_sentences() {
        assert_eq!(
            split_sentences("This is a cat. It is cute."),
            vec!["This is a cat.", "It is cute."]
        );
    }

    /// 小数点では分割しないこと
    #[test]
    fn does_not_split_on_decimals() {
        assert_eq!(
            split_sentences("It is 3.14 meters."),
            vec!["It is 3.14 meters."]
        );
    }

    /// 略語のピリオドでは分割しないこと
    #[test]
    fn does_not_split_on_abbreviations() {
        assert_eq!(
            split_sentences("Dr. Smith arrived. Next came Mrs. Jones."),
            vec!["Dr. Smith arrived.", "Next came Mrs. Jones."]
        );
        assert_eq!(
            split_sentences("See e.g. the notes. Then stop."),
            vec!["See e.g. the notes.", "Then stop."]
        );
        assert_eq!(
            split_sentences("The U.S. officials agreed."),
            vec!["The U.S. officials agreed."]
        );
    }

    /// `No.` のあとに数字があるときだけ略語とすること
    #[test]
    fn no_abbreviation_requires_a_digit() {
        assert_eq!(
            split_sentences("See No. 5 in the list."),
            vec!["See No. 5 in the list."]
        );
        assert_eq!(
            split_sentences("No. I disagree."),
            vec!["No.", "I disagree."]
        );
    }

    /// URL とメールの途中では分割しないこと
    #[test]
    fn does_not_split_inside_urls_or_emails() {
        assert_eq!(
            split_sentences("Visit https://example.com/a?q=1. Thanks."),
            vec!["Visit https://example.com/a?q=1.", "Thanks."]
        );
        assert_eq!(
            split_sentences("Go to www.example.com now."),
            vec!["Go to www.example.com now."]
        );
        assert_eq!(
            split_sentences("Write user@example.com please."),
            vec!["Write user@example.com please."]
        );
    }

    /// ASCII の省略記号では分割しないこと
    #[test]
    fn does_not_split_on_ellipsis() {
        assert_eq!(
            split_sentences("Wait... I think so. Done."),
            vec!["Wait... I think so.", "Done."]
        );
    }

    /// 頭文字のピリオドでは分割しないこと
    #[test]
    fn does_not_split_on_initials() {
        assert_eq!(
            split_sentences("I saw J. K. Rowling yesterday."),
            vec!["I saw J. K. Rowling yesterday."]
        );
    }

    /// 文末にも来る略語は、文頭らしい語が続くときだけ分割すること
    #[test]
    fn splits_after_sentence_final_abbreviations() {
        // 文頭らしい語が続けば文末
        assert_eq!(
            split_sentences("We bought apples, pears, etc. The shop closed."),
            vec!["We bought apples, pears, etc.", "The shop closed."]
        );
        assert_eq!(
            split_sentences("He works at Acme Inc. Then he left."),
            vec!["He works at Acme Inc.", "Then he left."]
        );
        assert_eq!(
            split_sentences("She joined Smith & Co. It grew fast."),
            vec!["She joined Smith & Co.", "It grew fast."]
        );
        assert_eq!(
            split_sentences("It ended in Dec. We went home."),
            vec!["It ended in Dec.", "We went home."]
        );
        assert_eq!(
            split_sentences("Meet at 5 p.m. The bus leaves."),
            vec!["Meet at 5 p.m.", "The bus leaves."]
        );
        // 固有名詞・数字・小文字が続けば略語
        assert_eq!(
            split_sentences("Ask Acme Inc. Smith about it."),
            vec!["Ask Acme Inc. Smith about it."]
        );
        assert_eq!(
            split_sentences("It was on Dec. 25 in the U.S. Army."),
            vec!["It was on Dec. 25 in the U.S. Army."]
        );
        assert_eq!(
            split_sentences("Fruit, etc. are sold here."),
            vec!["Fruit, etc. are sold here."]
        );
    }

    /// 文末の `I.` や `Plan A.` のような単一大文字で分割すること
    #[test]
    fn splits_after_sentence_final_single_letter() {
        assert_eq!(
            split_sentences("You like it. So do I. Then we left."),
            vec!["You like it.", "So do I.", "Then we left."]
        );
        assert_eq!(
            split_sentences("We chose Plan A. The team agreed."),
            vec!["We chose Plan A.", "The team agreed."]
        );
        // 頭文字が連続する人名は分けない
        assert_eq!(
            split_sentences("A. A. Milne wrote it. Then we read it."),
            vec!["A. A. Milne wrote it.", "Then we read it."]
        );
    }

    /// 論文に頻出する `et al.` `cf.` `Eq.` `Ref.` では分割しないこと
    #[test]
    fn does_not_split_on_citation_abbreviations() {
        assert_eq!(
            split_sentences("Smith et al. (2020) proposed a method."),
            vec!["Smith et al. (2020) proposed a method."]
        );
        assert_eq!(
            split_sentences("As shown in Eq. (3), the loss is small."),
            vec!["As shown in Eq. (3), the loss is small."]
        );
        assert_eq!(
            split_sentences("See Ref. [12] for details."),
            vec!["See Ref. [12] for details."]
        );
        assert_eq!(
            split_sentences("This follows cf. Smith and Jones."),
            vec!["This follows cf. Smith and Jones."]
        );
        assert_eq!(
            split_sentences("See Eqs. (3) and (4) and Figs. 2 and 3."),
            vec!["See Eqs. (3) and (4) and Figs. 2 and 3."]
        );
        // 文末の `et al.` は文頭らしい語が続けば分割する
        assert_eq!(
            split_sentences("It was proposed by Smith et al. The method works."),
            vec!["It was proposed by Smith et al.", "The method works."]
        );
        // 後ろが数字や括弧でない `Ref.` は文末
        assert_eq!(
            split_sentences("I saw the Ref. Then I left."),
            vec!["I saw the Ref.", "Then I left."]
        );
    }

    /// 開き括弧・引用符の直後の略語では分割しないこと
    #[test]
    fn does_not_split_on_abbreviations_after_openers() {
        // 丸括弧の直後の略語
        assert_eq!(
            split_sentences("I met (Dr. Smith) yesterday."),
            vec!["I met (Dr. Smith) yesterday."]
        );
        // 引用符の直後の略語
        assert_eq!(
            split_sentences("He said \"Dr. Smith is here.\" Then he left."),
            vec!["He said \"Dr. Smith is here.\"", "Then he left."]
        );
        assert_eq!(
            split_sentences("She said “Mr. Jones left.” Then we ate."),
            vec!["She said “Mr. Jones left.”", "Then we ate."]
        );
        // 括弧の直後の頭文字
        assert_eq!(
            split_sentences("Ask (J. K. Rowling)."),
            vec!["Ask (J. K. Rowling)."]
        );
        // 開き記号のあとの `No.` は後ろが数字のときだけ略語
        assert_eq!(
            split_sentences("See (No. 5) now."),
            vec!["See (No. 5) now."]
        );
    }

    /// 連続する `!` は 1 文末にまとめること
    #[test]
    fn collapses_repeated_exclamations() {
        assert_eq!(
            split_sentences("Wow!!! Next sentence."),
            vec!["Wow!!!", "Next sentence."]
        );
    }

    /// 句点のあとの閉じ鍵を同じ文に残すこと
    #[test]
    fn keeps_closing_quote_with_sentence() {
        assert_eq!(
            split_sentences("「猫です。」次の文です。"),
            vec!["「猫です。」", "次の文です。"]
        );
    }

    /// 閉じ括弧の直後に引用を受ける語が続くときは分割しないこと
    #[test]
    fn does_not_split_before_quotative_after_closer() {
        for text in [
            "「そうです。」と彼は言った。",
            "「行くの？」って聞かれた。",
            "『走れ！』という声がした。",
            "“無理です。”と断った。",
            "（予定です。）とのことです。",
            "「帰れ。」などと言われた。",
            "「まさか。」なんて思わなかった。",
            "「ありがとう。」の一言が嬉しい。",
            "「やめて。」を繰り返した。",
        ] {
            assert_eq!(split_sentences(text), vec![text], "{text}");
        }
        // 閉じ括弧がないか、間に空白があれば分割する
        for text in ["そうです。と彼は言った。", "「そうです。」 と彼は言った。"]
        {
            assert_eq!(split_sentences(text).len(), 2, "{text}");
        }
    }

    /// `！` `？` の直後に引用を受ける語が続くときは分割しないこと
    #[test]
    fn does_not_split_before_quotative_after_exclamation() {
        for text in [
            "やった！と彼は叫んだ。",
            "本当？と聞いた。",
            "行くぞ！という声がした。",
            "なぜ？とは思った。",
            "無理！って断った。",
            "本当？とは言えなかった。",
            "本当？とはいえない。",
            "最高！とは言えません。",
            "本当？とは言えず、黙った。",
            "本当？とはいえずに帰った。",
            "本当？とは言えずとも近い。",
            "やれ！などと言う。",
        ] {
            assert_eq!(split_sentences(text), vec![text], "{text}");
        }
        // `と` で始まる別の語、句点のあと、空白を挟むときは分割する
        for text in [
            "すごい！とても嬉しい。",
            "本当？ところで次の件です。",
            "無理？とはいえ続けます。",
            "無理？とはいえずっと続けます。",
            "無理？とはいえずいぶん進みました。",
            "無理？とはいっても続けます。",
            "無理？とはいうものの続けます。",
            "無理？とは言え続けます。",
            "完成！ということで解散です。",
            "完成！というわけで解散です。",
            "終わった。と彼は言った。",
            "やった！ と彼は叫んだ。",
        ] {
            assert_eq!(split_sentences(text).len(), 2, "{text}");
        }
    }

    /// 空文字は空の配列になること
    #[test]
    fn empty_text_returns_no_sentences() {
        assert_eq!(split_sentences("   ").len(), 0);
    }

    /// 日訳は空文字でつなぎ、英訳は空白でつなぐこと
    #[test]
    fn joins_by_direction() {
        let parts = vec!["Hello".to_owned(), "world".to_owned()];
        assert_eq!(
            join_translations(TranslationDirection::EnJa, &parts),
            "Helloworld"
        );
        assert_eq!(
            join_translations(TranslationDirection::JaEn, &parts),
            "Hello world"
        );
        assert_eq!(join_translations(TranslationDirection::EnJa, &[]), "");
    }

    /// 方向が混在する結合は、英語の訳が絡む境目だけ空白を入れること
    #[test]
    fn joins_mixed_directions_by_boundary() {
        use TranslationDirection::{EnJa, JaEn};
        let parts: Vec<String> = ["日", "本", "En", "日"].map(str::to_owned).into();
        assert_eq!(
            join_directed_translations(&[EnJa, EnJa, JaEn, EnJa], &parts),
            "日本 En 日"
        );
        // 方向がすべて同じなら `join_translations` と一致する
        assert_eq!(
            join_directed_translations(&[EnJa; 4], &parts),
            join_translations(EnJa, &parts)
        );
        assert_eq!(
            join_directed_translations(&[JaEn; 4], &parts),
            join_translations(JaEn, &parts)
        );
        assert_eq!(join_directed_translations(&[], &[]), "");
    }

    /// 日本語の感嘆符と疑問符で分割すること
    #[test]
    fn splits_japanese_exclamation_and_question() {
        assert_eq!(
            split_sentences("すごい！本当？続き。"),
            vec!["すごい！", "本当？", "続き。"]
        );
    }

    /// 文末記号が無い入力は 1 文にすること
    #[test]
    fn text_without_enders_is_one_sentence() {
        assert_eq!(split_sentences("句点のない一文"), vec!["句点のない一文"]);
    }

    /// 全角ピリオドで日本語を分割すること
    #[test]
    fn splits_on_fullwidth_period() {
        assert_eq!(
            split_sentences("これは文です．次の文です．"),
            vec!["これは文です．", "次の文です．"]
        );
    }

    /// 全角ピリオドが数字に挟まれる小数・版番号では分割しないこと
    #[test]
    fn does_not_split_on_fullwidth_decimals() {
        assert_eq!(
            split_sentences("約３．５倍に増えた。"),
            vec!["約３．５倍に増えた。"]
        );
        assert_eq!(
            split_sentences("価格は１．５倍です。"),
            vec!["価格は１．５倍です。"]
        );
        assert_eq!(
            split_sentences("Version 3．5 is out."),
            vec!["Version 3．5 is out."]
        );
        // 数字の片側だけなら文末として切る
        assert_eq!(
            split_sentences("答えは３．次の文です．"),
            vec!["答えは３．", "次の文です．"]
        );
    }

    /// 読点・全角カンマ・全角セミコロンで節に分け、記号を前の節に残すこと
    #[test]
    fn split_clauses_keeps_delimiters_with_previous_clause() {
        assert_eq!(
            split_clauses("晴れていて、風もなく，暖かい；外へ出た。"),
            vec!["晴れていて、", "風もなく，", "暖かい；", "外へ出た。"]
        );
        assert_eq!(split_clauses("").len(), 0);
        assert_eq!(split_clauses("区切りなし"), vec!["区切りなし"]);
    }

    /// 半角のカンマとセミコロンは直後が空白か末尾のときだけ区切ること
    #[test]
    fn split_clauses_skips_digit_grouping_commas() {
        assert_eq!(
            split_clauses("It costs 1,000 yen, and; it is cheap;"),
            vec!["It costs 1,000 yen,", " and;", " it is cheap;"]
        );
    }

    /// 節をつなげると元の文に戻ること
    #[test]
    fn split_clauses_concatenates_back_to_input() {
        let text = "A, b; c、d，e";
        assert_eq!(split_clauses(text).concat(), text);
    }
}
