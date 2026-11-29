//! 訳す文字列の空白と文字種の判定

use crate::detect::is_japanese_char;

// ======================================================================
// 関数
// ======================================================================

/// 文字や数字を含むか
pub(super) fn has_word(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// 前に空白を置かない文字か (句読点・閉じ括弧・日本語)
pub(super) fn is_tight_after(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '"'
    ) || is_wide(ch)
}

/// HTML の空白か (ノーブレークスペースを除く)
pub(super) const fn is_html_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// 日本語の文字か全角の記号か
fn is_wide(ch: char) -> bool {
    is_japanese_char(ch) || matches!(ch, '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
}

/// 空白の並びを 1 つの空白に詰める
///
/// 改行をまたいで日本語の文字が続くときは、空白を入れずにつなぐ
/// ノーブレークスペースはモデルが扱いにくいため、ふつうの空白にする
pub(super) fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending: Option<bool> = None;
    for ch in text.chars() {
        if is_html_space(ch) || ch == '\u{a0}' {
            let newline = matches!(ch, '\n' | '\r');
            pending = Some(pending.unwrap_or(false) || newline);
            continue;
        }
        if let Some(newline) = pending.take() {
            let joins = newline && out.chars().next_back().is_some_and(is_wide) && is_wide(ch);
            if !joins {
                out.push(' ');
            }
        }
        out.push(ch);
    }
    if pending.is_some() {
        out.push(' ');
    }
    out
}
