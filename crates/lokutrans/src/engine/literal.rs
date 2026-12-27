//! 訳さず・書き換えずに残す URL とメールアドレスの検出
//!
//! URL は `://` を含むものと `www.` で始まるもの
//! テキスト翻訳の退避・用語集の照合・ファイル翻訳の退避で同じ範囲を使う

use crate::glossary::{is_mark, is_word_char};

// ======================================================================
// 定数
// ======================================================================

/// URL の末尾から外す記号 (文末の句読点、閉じ記号、Markdown の強調やコードの記号)
///
/// 閉じ括弧は、URL の中に対になる開き括弧があれば外さない
const URL_TRAILING: [char; 15] = [
    '.', ',', ';', ':', '!', '?', '\'', '"', ')', ']', '}', '`', '*', '_', '~',
];
/// URL の途中に現れない ASCII の記号
const URL_STOPS: [char; 3] = ['<', '>', '"'];
/// メールアドレスの `@` より前に使う、単語を作る文字以外の記号
const EMAIL_LOCAL_SYMBOLS: [char; 4] = ['.', '%', '+', '-'];

// ======================================================================
// パブリック関数
// ======================================================================

/// URL とメールアドレスの範囲 (開始, 終了のバイト位置) を、重ならない昇順で返す
///
/// 重なる範囲 (`https://www.example.com` のスキームと `www.`) は 1 つにまとめる
///
/// # Arguments
/// * `text` - 調べる文
///
/// # Returns
/// * `Vec<(usize, usize)>` - URL とメールアドレスの範囲
#[must_use]
pub(crate) fn literal_ranges(text: &str) -> Vec<(usize, usize)> {
    let schemes = text.match_indices("://").filter_map(|(at, separator)| {
        url_range(text, scheme_start(text, at)?, at + separator.len())
    });
    let hosts = text.char_indices().filter_map(|(at, _)| {
        let head = text.as_bytes().get(at..at + 4)?;
        let starts_host = head.eq_ignore_ascii_case(b"www.")
            && !text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ch != '_' && is_word_char(ch));
        starts_host.then(|| url_range(text, at, at + 4))?
    });
    let emails = text
        .match_indices('@')
        .filter_map(|(at, _)| email_range(text, at));
    let mut ranges: Vec<(usize, usize)> = schemes.chain(hosts).chain(emails).collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start < last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

// ======================================================================
// プライベート関数
// ======================================================================

/// `://` の位置 `end` で終わるスキームの先頭を返す
fn scheme_start(text: &str, end: usize) -> Option<usize> {
    let head = text[..end]
        .trim_end_matches(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'));
    let scheme = &text[head.len()..end];
    let first = scheme.find(|ch: char| ch.is_ascii_alphabetic())?;
    Some(head.len() + first)
}

/// `start` から始まる URL の範囲を返す
///
/// 空白と、日本語などの語を空白で区切らない文字の手前で終える。アクセント付きの文字などは URL に含める
/// 対になる `[` が無い `]` の手前でも終える (Markdown の `[URL](宛先)`)
/// URL の中に対になる閉じ括弧が無い `(` `[` の手前でも終える (`URL(PDF版)`)
///
/// # Arguments
/// * `text` - 調べる文
/// * `start` - URL の先頭のバイト位置
/// * `body` - `://` や `www.` の次のバイト位置
///
/// # Returns
/// * `Option<(usize, usize)>` - URL の範囲。`body` より後ろが無ければ `None`
fn url_range(text: &str, start: usize, body: usize) -> Option<(usize, usize)> {
    let rest = &text[body..];
    let mut brackets = 0_usize;
    let length = rest
        .find(|ch: char| {
            match ch {
                '[' => brackets += 1,
                ']' if brackets == 0 => return true,
                ']' => brackets -= 1,
                _ => {}
            }
            let part = if ch.is_ascii() {
                ch.is_ascii_graphic() && !URL_STOPS.contains(&ch)
            } else {
                is_word_char(ch) || is_mark(ch)
            };
            !part
        })
        .unwrap_or(rest.len());
    let length = trimmed_len(&rest[..unclosed_start(&rest[..length])]);
    (length > 0).then_some((start, body + length))
}

/// 対になる閉じ括弧の無い最初の `(` `[` の位置を返す。無ければ本体の長さ
fn unclosed_start(body: &str) -> usize {
    let mut parens = Vec::new();
    let mut brackets = Vec::new();
    for (at, ch) in body.char_indices() {
        match ch {
            '(' => parens.push(at),
            '[' => brackets.push(at),
            ')' => {
                parens.pop();
            }
            ']' => {
                brackets.pop();
            }
            _ => {}
        }
    }
    parens
        .first()
        .into_iter()
        .chain(brackets.first())
        .copied()
        .min()
        .unwrap_or(body.len())
}

/// URL の本体から、末尾の記号を外した長さを返す
fn trimmed_len(body: &str) -> usize {
    let count = |target: char| body.chars().filter(|&ch| ch == target).count();
    let (open_paren, mut close_paren) = (count('('), count(')'));
    let (open_bracket, mut close_bracket) = (count('['), count(']'));
    let mut end = body.len();
    while let Some(last) = body[..end].chars().next_back() {
        if !URL_TRAILING.contains(&last) {
            break;
        }
        match last {
            ')' if open_paren >= close_paren => break,
            ']' if open_bracket >= close_bracket => break,
            ')' => close_paren -= 1,
            ']' => close_bracket -= 1,
            _ => {}
        }
        end -= last.len_utf8();
    }
    end
}

/// `at` の `@` を含むメールアドレスの範囲を返す
///
/// ドメインは `.` を含み、末尾が 2 文字以上の文字であること
fn email_range(text: &str, at: usize) -> Option<(usize, usize)> {
    let local = text[..at].trim_end_matches(|ch: char| {
        is_word_char(ch) || is_mark(ch) || EMAIL_LOCAL_SYMBOLS.contains(&ch)
    });
    let rest = &text[at + 1..];
    let length = rest
        .find(|ch: char| !(is_word_char(ch) || is_mark(ch) || matches!(ch, '.' | '-')))
        .unwrap_or(rest.len());
    let domain = rest[..length].trim_end_matches(['.', '-', '_']);
    let (_, top) = domain.rsplit_once('.')?;
    let valid =
        local.len() < at && top.chars().count() >= 2 && top.chars().all(char::is_alphabetic);
    valid.then_some((local.len(), at + 1 + domain.len()))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 範囲の文字列を返す
    fn literals(text: &str) -> Vec<&str> {
        literal_ranges(text)
            .into_iter()
            .map(|(start, end)| &text[start..end])
            .collect()
    }

    /// URL とメールアドレスを、重ならない範囲で返すこと
    #[test]
    fn finds_urls_and_emails_without_overlap() {
        assert_eq!(
            literals("See https://www.example.com, www.example.org or a.b@example.com."),
            [
                "https://www.example.com",
                "www.example.org",
                "a.b@example.com"
            ]
        );
        assert_eq!(
            literals("詳細はhttps://example.com/docsを参照"),
            ["https://example.com/docs"]
        );
    }

    /// 対になる括弧は URL に含め、対にならない閉じ括弧は含めないこと
    #[test]
    fn keeps_only_balanced_brackets() {
        assert_eq!(
            literals("(see https://example.com/a_(b))"),
            ["https://example.com/a_(b)"]
        );
        assert_eq!(
            literals("https://example.com/?q[]=1&r[0]"),
            ["https://example.com/?q[]=1&r[0]"]
        );
        assert_eq!(
            literals("[https://example.com/a](https://example.com/b)"),
            ["https://example.com/a", "https://example.com/b"]
        );
        // 直後に続く日本語の括弧書きの `(` は含めない
        assert_eq!(
            literals("https://a.com(詳細) と https://b.com/[注]"),
            ["https://a.com", "https://b.com/"]
        );
        // `(` の直後が英数字でも、閉じ括弧が URL の中に無ければ手前で終える
        assert_eq!(
            literals("https://a.com(PDF版) と https://b.com/x_(y)[1版]"),
            ["https://a.com", "https://b.com/x_(y)"]
        );
    }
}
