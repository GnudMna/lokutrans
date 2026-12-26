//! 訳文に混ぜない記法の保護
//!
//! Markdown のインラインコード・リンク先・画像のパス・インライン HTML・脚注の参照・参照リンクの名前と、
//! URL をプレースホルダへ退避し、訳したあとに元へ戻す
//! 字幕では、装飾のタグ (`<i>` `<v 名前>` `<00:01.000>`)・`{\an8}` の指定・`&amp;` などの文字参照を退避する
//! 近くに並ぶ退避箇所は 1 つにまとめる。プレースホルダが多いほどモデルが崩しやすいため
//! プレースホルダは用語集と同じ綴りの流儀 (`Zxqa` など) で、モデルが訳さずに写しやすい
//! 戻せなかった段落は、構造を壊さないよう原文のまま残す

use std::collections::{BTreeMap, HashMap, HashSet};

use super::TextFormat;
use crate::glossary::{choose_prefix, match_placeholder_at, near_placeholder_at, placeholder};

// ======================================================================
// 定数
// ======================================================================

/// 対になる括弧を探す範囲の上限 (バイト)
///
/// 閉じていない括弧が多い入力で、探索が二乗に膨らむのを防ぐ
const MAX_BRACKET_SCAN: usize = 2_000;
/// 文字参照の名前・数値の長さの上限 (`&` と `;` を除く)
const MAX_REFERENCE_LEN: usize = 8;
/// 退避する URL の先頭
const URL_SCHEMES: [&str; 2] = ["http://", "https://"];
/// URL の末尾から落とす記号 (文末の句読点や閉じ記号)
const URL_TRAILING: [char; 14] = [
    '.', ',', ';', ':', '!', '?', '\'', '"', '*', '_', '~', ')', ']', '}',
];
/// URL の途中に現れない文字
const URL_STOPS: [char; 5] = ['<', '>', '"', '[', ']'];
/// 中身も含めて丸ごと退避する、コードを表すインライン HTML のタグ
const CODE_TAGS: [&str; 5] = ["kbd", "code", "samp", "var", "tt"];
/// 退避箇所の間に挟まっていても、1 つにまとめる記号 (`Ctrl`+`C` のような並び)
const MERGE_GAP_CHARS: [char; 4] = [' ', '+', '/', '-'];
/// 退避箇所を 1 つにまとめる間隔の上限 (文字数)
const MAX_MERGE_GAP: usize = 3;

// ======================================================================
// 型
// ======================================================================

/// 退避した箇所の役割
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpanKind {
    /// コード・URL・タグなど、ほかの記法とつながらないもの
    Plain,
    /// 参照リンクの名前 (`[docs]`)。直前の `]` に続けて書く
    Label,
    /// リンクや画像の宛先 (`[text](ここ)`)。`](` と `)` の間に書く
    Destination,
}

/// 退避した 1 か所
#[derive(Debug, Clone, PartialEq, Eq)]
struct Span {
    /// 役割
    kind: SpanKind,
    /// 訳文へ入れたプレースホルダ
    token: String,
    /// 戻す元の文字列
    original: String,
    /// 前が英数字なので、プレースホルダの前に空白を足した
    pad_before: bool,
    /// 後ろが英数字なので、プレースホルダの後ろに空白を足した
    pad_after: bool,
}

/// 記法を退避した段落
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protected {
    /// プレースホルダに置き換えた、モデルへ渡す文字列
    text: String,
    /// 退避した箇所 (出現順)
    spans: Vec<Span>,
    /// 退避した部分を除いて、訳す文字が残っているか
    has_text: bool,
    /// リンクや画像の宛先を退避したか
    has_links: bool,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 訳さない記法をプレースホルダへ退避する
///
/// Markdown 以外 (プレーンテキスト) では URL だけを、字幕では URL とタグ・文字参照を退避する
///
/// # Arguments
/// * `source` - 段落の原文
/// * `format` - ファイルの種類
/// * `labels` - 参照リンクの定義にある名前 (小文字)
///
/// # Returns
/// * `Protected` - 退避後の文字列と戻すための対応
#[must_use]
pub fn protect(source: &str, format: TextFormat, labels: &HashSet<String>) -> Protected {
    let ranges = find_ranges(source, format, labels);
    let prefix = choose_prefix(source);
    let mut text = String::with_capacity(source.len());
    let mut spans = Vec::with_capacity(ranges.len());
    let mut has_text = false;
    let mut cursor = 0;
    for (index, &(start, end)) in ranges.iter().enumerate() {
        let outside = &source[cursor..start];
        has_text |= outside.chars().any(char::is_alphanumeric);
        text.push_str(outside);
        let pad_before = source[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric());
        let pad_after = source[end..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric());
        let token = placeholder(prefix, index);
        let original = &source[start..end];
        let kind = if source[..start].ends_with("](") && source[end..].starts_with(')') {
            SpanKind::Destination
        } else if original.starts_with('[') && original.ends_with(']') {
            SpanKind::Label
        } else {
            SpanKind::Plain
        };
        if pad_before {
            text.push(' ');
        }
        text.push_str(&token);
        if pad_after {
            text.push(' ');
        }
        spans.push(Span {
            kind,
            token,
            original: original.to_owned(),
            pad_before,
            pad_after,
        });
        cursor = end;
    }
    let rest = &source[cursor..];
    has_text |= rest.chars().any(char::is_alphanumeric);
    text.push_str(rest);
    let has_links = spans.iter().any(|span| span.kind == SpanKind::Destination);
    Protected {
        text,
        spans,
        has_text,
        has_links,
    }
}

/// 文中の URL の範囲 (開始, 終了のバイト位置) を、重ならない昇順で返す
///
/// 近くに並ぶ URL は 1 つにまとめる。HTML の本文で URL を訳さずに残すために使う
///
/// # Arguments
/// * `source` - 調べる文字列
///
/// # Returns
/// * `Vec<(usize, usize)>` - URL の範囲
#[must_use]
pub(crate) fn url_ranges(source: &str) -> Vec<(usize, usize)> {
    find_ranges(source, TextFormat::Plain, &HashSet::new())
}

/// `start` の `<` から始まる字幕のタグの終端 (`>` の次) を返す
///
/// 装飾 (`<i>` `</i>` `<c.red>` `<v 名前>`) とタイムスタンプ (`<00:01.000>`) を対象にし、
/// `<3` のように閉じない `<` は含めない
///
/// # Arguments
/// * `bytes` - 調べる文字列
/// * `start` - `<` の位置
///
/// # Returns
/// * `Option<usize>` - タグの終端。タグでなければ `None`
pub(super) fn subtitle_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let next = *bytes.get(start + 1)?;
    if !(next.is_ascii_alphanumeric() || next == b'/') {
        return None;
    }
    let limit = (start + MAX_BRACKET_SCAN).min(bytes.len());
    for (offset, &byte) in bytes[start + 1..limit].iter().enumerate() {
        match byte {
            b'>' => return Some(start + 1 + offset + 1),
            b'<' | b'\n' => return None,
            _ => {}
        }
    }
    None
}

/// `start` の `{` から始まる字幕の位置指定 (`{\an8}`) の終端 (`}` の次) を返す
///
/// # Arguments
/// * `bytes` - 調べる文字列
/// * `start` - `{` の位置
///
/// # Returns
/// * `Option<usize>` - 指定の終端。`{\` で始まらない、または同じ行で閉じなければ `None`
pub(super) fn subtitle_override_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start + 1) != Some(&b'\\') {
        return None;
    }
    let limit = (start + MAX_BRACKET_SCAN).min(bytes.len());
    for (offset, &byte) in bytes[start + 2..limit].iter().enumerate() {
        match byte {
            b'}' => return Some(start + 2 + offset + 1),
            b'{' | b'\n' => return None,
            _ => {}
        }
    }
    None
}

impl Protected {
    /// モデルへ渡す文字列を返す
    ///
    /// # Arguments
    /// * `self` - 退避後の段落
    ///
    /// # Returns
    /// * `&str` - プレースホルダを含む文字列
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 退避した部分を除いて、訳す文字が残っているか
    ///
    /// # Arguments
    /// * `self` - 退避後の段落
    ///
    /// # Returns
    /// * `bool` - 文字や数字が残っていれば `true`
    #[must_use]
    pub const fn has_text(&self) -> bool {
        self.has_text
    }

    /// 訳文のプレースホルダを元の記法へ戻す
    ///
    /// モデルが大文字小文字を変えたり、文字の間に空白を挟んだりしても探す
    /// 見つからないものがあれば、そのプレースホルダに限って 1 文字だけ崩れた綴り (`Xxqa` など) も当てて探し直す
    /// リンクの `[` をモデルが落としたときは補い、`] (` のような余計な空白は詰める
    /// 退避した箇所が 1 つでも見つからない、またはリンクの括弧を整えられなければ戻せないので `None` を返す
    ///
    /// # Arguments
    /// * `self` - 退避後の段落
    /// * `translated` - エンジンの出力
    ///
    /// # Returns
    /// * `Option<String>` - 記法を戻した訳文。戻せなければ `None`
    #[must_use]
    pub fn restore(&self, translated: &str) -> Option<String> {
        if self.spans.is_empty() {
            return Some(translated.to_owned());
        }
        let translated = if self.has_links {
            close_unmatched_links(translated)?
        } else {
            translated.to_owned()
        };
        let strict = self.substitute(&translated, &[]);
        let (out, found) = if strict.1.iter().all(|&found| found) {
            strict
        } else {
            let fuzzy: Vec<bool> = strict.1.iter().map(|&found| !found).collect();
            self.substitute(&translated, &fuzzy)
        };
        found.iter().all(|&flag| flag).then_some(out)
    }

    /// 訳文のプレースホルダを置き換え、置き換えた文字列と退避箇所ごとに見つかったかを返す
    ///
    /// `fuzzy` が立つ退避箇所は、モデルが 1 文字だけ変えた綴りも当てる
    fn substitute(&self, translated: &str, fuzzy: &[bool]) -> (String, Vec<bool>) {
        // 長いプレースホルダ (Zxqaa) を短いもの (Zxqa) より先に試す
        let mut order: Vec<usize> = (0..self.spans.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(self.spans[index].token.len()));

        let mut found = vec![false; self.spans.len()];
        let mut out = String::with_capacity(translated.len());
        let mut pos = 0;
        while let Some(ch) = translated[pos..].chars().next() {
            let hit = if ch.is_ascii_alphabetic() {
                // 正しい綴りのプレースホルダを、崩れた綴りの照合より先に当てる
                order
                    .iter()
                    .find_map(|&index| {
                        match_placeholder_at(translated, pos, &self.spans[index].token)
                            .map(|end| (index, end))
                    })
                    .or_else(|| {
                        order
                            .iter()
                            .filter(|&&index| fuzzy.get(index).is_some_and(|&fuzzy| fuzzy))
                            .find_map(|&index| {
                                near_placeholder_at(translated, pos, &self.spans[index].token)
                                    .map(|end| (index, end))
                            })
                    })
            } else {
                None
            };
            if let Some((index, end)) = hit {
                let span = &self.spans[index];
                if span.pad_before && out.ends_with(' ') {
                    out.pop();
                }
                tighten_before(&mut out, span.kind);
                out.push_str(&span.original);
                found[index] = true;
                pos = end;
                if span.pad_after && translated[pos..].starts_with(' ') {
                    pos += 1;
                }
                if span.kind == SpanKind::Destination {
                    let spaces =
                        translated[pos..].len() - translated[pos..].trim_start_matches(' ').len();
                    if translated[pos + spaces..].starts_with(')') {
                        pos += spaces;
                    }
                }
            } else {
                out.push(ch);
                pos += ch.len_utf8();
            }
        }
        (out, found)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// リンクの宛先と参照リンクの名前の前に、モデルが挟んだ空白を詰める
///
/// `[text] (` は `[text](`、`[text] [docs]` は `[text][docs]` に戻す。宛先は直前の `(` の内側の空白も詰める
fn tighten_before(out: &mut String, kind: SpanKind) {
    match kind {
        SpanKind::Plain => {}
        SpanKind::Label => {
            let trimmed = out.trim_end_matches(' ');
            if trimmed.ends_with(']') {
                out.truncate(trimmed.len());
            }
        }
        SpanKind::Destination => {
            out.truncate(out.trim_end_matches(' ').len());
            if out.ends_with('(') {
                out.pop();
                let trimmed = out.trim_end_matches(' ');
                out.truncate(trimmed.len());
                out.push('(');
            }
        }
    }
}

/// 対になる `[` が無い `]` に `[` を補う
///
/// モデルはリンクの文字列の先頭にある `[` を落とすことがある。`](` の前の語の頭へ `[` を足して整える
/// `](` 以外の閉じ括弧や、閉じていない `[` が残るときは整えられないので `None` を返す
fn close_unmatched_links(text: &str) -> Option<String> {
    let mut text = text.to_owned();
    loop {
        let mut depth = 0_usize;
        let mut unmatched = None;
        for (index, ch) in text.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' if depth == 0 => {
                    unmatched = Some(index);
                    break;
                }
                ']' => depth -= 1,
                _ => {}
            }
        }
        let Some(close) = unmatched else {
            return (depth == 0).then_some(text);
        };
        if !text[close + 1..].starts_with('(') {
            return None;
        }
        let start = text[..close].rfind(char::is_whitespace).map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
        if start == close {
            return None;
        }
        text.insert(start, '[');
    }
}

/// 退避する範囲 (開始, 終了のバイト位置) を、重ならない昇順で返す
fn find_ranges(source: &str, format: TextFormat, labels: &HashSet<String>) -> Vec<(usize, usize)> {
    let bytes = source.as_bytes();
    let runs = BacktickRuns::new(bytes);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    // 先で見つけた範囲 (リンク先・参照リンクの名前)。位置に着いたら退避する
    let mut ahead: BTreeMap<usize, usize> = BTreeMap::new();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(&end) = ahead.get(&index) {
            ranges.push((index, end));
            index = end;
            continue;
        }
        let step = match format {
            TextFormat::Markdown => markdown_at(source, index, labels, &runs, &mut ahead),
            TextFormat::Subtitle => subtitle_markup_at(bytes, index),
            TextFormat::Plain => None,
        };
        let step = step.or_else(|| url_at(source, index));
        match step {
            Some(end) => {
                ranges.push((index, end));
                index = end;
            }
            None => index += 1,
        }
    }
    merge_close(source, drop_overlaps(ranges))
}

/// 空白や `+` だけを挟んで並ぶ範囲を 1 つにまとめる
fn merge_close(source: &str, ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            let gap = &source[last.1..start];
            if gap.chars().count() <= MAX_MERGE_GAP
                && gap.chars().all(|ch| MERGE_GAP_CHARS.contains(&ch))
            {
                last.1 = end;
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

/// 重なる範囲は先に始まるものだけ残す
fn drop_overlaps(ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut kept: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if kept.last().is_none_or(|&(_, last_end)| start >= last_end) && start < end {
            kept.push((start, end));
        }
    }
    kept
}

/// `index` から始まる Markdown の記法の終端を返す
///
/// リンク先と参照リンクの名前のように先の位置にある範囲は、`ahead` へ入れて `None` を返す
/// (リンクの文字列は、そのまま訳すため)
fn markdown_at(
    source: &str,
    index: usize,
    labels: &HashSet<String>,
    runs: &BacktickRuns,
    ahead: &mut BTreeMap<usize, usize>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    match bytes[index] {
        b'`' => runs.code_span_end(index),
        b'<' => inline_html_end(bytes, index),
        b'[' => bracket_at(source, index, labels, ahead),
        _ => None,
    }
}

/// `index` から始まる字幕の記法 (タグ・位置指定・文字参照) の終端を返す
fn subtitle_markup_at(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes[index] {
        b'<' => subtitle_tag_end(bytes, index),
        b'{' => subtitle_override_end(bytes, index),
        b'&' => character_reference_end(bytes, index),
        _ => None,
    }
}

/// `&amp;` `&#39;` のような文字参照の終端 (`;` の次) を返す
fn character_reference_end(bytes: &[u8], start: usize) -> Option<usize> {
    let body = &bytes[start + 1..(start + MAX_REFERENCE_LEN + 2).min(bytes.len())];
    let length = body
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'#')
        .count();
    (length > 0 && body.get(length) == Some(&b';')).then_some(start + 1 + length + 1)
}

/// 文字列内のバッククォートの連なりを、長さごとに引けるようにした索引
///
/// 閉じていないバッククォートが多くても、閉じ位置の探索が二乗に膨らまない
pub(super) struct BacktickRuns {
    /// 連なりの (先頭位置, 長さ)。先頭位置の昇順
    runs: Vec<(usize, usize)>,
    /// 連なりの長さごとの先頭位置 (昇順)
    by_length: HashMap<usize, Vec<usize>>,
}

impl BacktickRuns {
    /// `bytes` の連なりを 1 回の走査で集める
    pub(super) fn new(bytes: &[u8]) -> Self {
        let mut runs = Vec::new();
        let mut by_length: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'`' {
                let run = run_length(bytes, index, b'`');
                runs.push((index, run));
                by_length.entry(run).or_default().push(index);
                index += run;
            } else {
                index += 1;
            }
        }
        Self { runs, by_length }
    }

    /// `start` の位置のバッククォートから始まるインラインコードの終端を返す
    ///
    /// 連なりの途中から始めた場合は、そこから連なりの終わりまでを開きとして数える
    /// 同じ数のバッククォートで閉じられていなければ、記法とみなさない
    pub(super) fn code_span_end(&self, start: usize) -> Option<usize> {
        let at = self.runs.partition_point(|&(first, _)| first <= start);
        let &(first, length) = self.runs.get(at.checked_sub(1)?)?;
        let opener_end = first + length;
        if start >= opener_end {
            return None;
        }
        let run = opener_end - start;
        let positions = self.by_length.get(&run)?;
        let next = positions.partition_point(|&position| position < opener_end);
        positions.get(next).map(|&position| position + run)
    }
}

/// `index` から続く同じバイトの数
fn run_length(bytes: &[u8], index: usize, byte: u8) -> usize {
    bytes[index..].iter().take_while(|&&b| b == byte).count()
}

/// インライン HTML・自動リンクの終端を返す
fn inline_html_end(bytes: &[u8], start: usize) -> Option<usize> {
    let next = *bytes.get(start + 1)?;
    if !(next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?')) {
        return None;
    }
    let limit = (start + MAX_BRACKET_SCAN).min(bytes.len());
    for (offset, &byte) in bytes[start + 1..limit].iter().enumerate() {
        match byte {
            b'>' => {
                let end = start + 1 + offset + 1;
                return Some(code_element_end(bytes, start, end).unwrap_or(end));
            }
            b'<' => return None,
            _ => {}
        }
    }
    None
}

/// `<kbd>` のようなコードを表す開きタグなら、閉じタグまでの終端を返す
///
/// # Arguments
/// * `bytes` - 段落の原文
/// * `start` - 開きタグの `<` の位置
/// * `tag_end` - 開きタグの終端 (`>` の次)
///
/// # Returns
/// * `Option<usize>` - 閉じタグの終端。コードを表すタグでない、または閉じタグが無ければ `None`
fn code_element_end(bytes: &[u8], start: usize, tag_end: usize) -> Option<usize> {
    let name: Vec<u8> = bytes[start + 1..tag_end]
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .map(u8::to_ascii_lowercase)
        .collect();
    if bytes[tag_end - 2] == b'/' || !CODE_TAGS.iter().any(|tag| tag.as_bytes() == name) {
        return None;
    }
    let mut closing = b"</".to_vec();
    closing.extend_from_slice(&name);
    closing.push(b'>');
    let limit = (tag_end + MAX_BRACKET_SCAN).min(bytes.len());
    bytes[tag_end..limit]
        .windows(closing.len())
        .position(|window| window.eq_ignore_ascii_case(&closing))
        .map(|offset| tag_end + offset + closing.len())
}

/// `[` から始まる記法を扱う
///
/// 脚注の参照・定義のある名前の参照は、その終端を返す
/// リンクと画像は、リンク先を `ahead` へ入れる
fn bracket_at(
    source: &str,
    start: usize,
    labels: &HashSet<String>,
    ahead: &mut BTreeMap<usize, usize>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes.get(start + 1) == Some(&b'^') {
        let close = find_label_end(bytes, start + 2)?;
        return Some(close + 1);
    }
    let close = matching_close(bytes, start, b'[', b']')?;
    match bytes.get(close + 1) {
        Some(b'(') => {
            let paren_close = matching_close(bytes, close + 1, b'(', b')')?;
            if paren_close > close + 2 {
                ahead.insert(close + 2, paren_close);
            }
            None
        }
        Some(b'[') => {
            let label_close = find_label_end(bytes, close + 2)?;
            if label_close > close + 2 {
                ahead.insert(close + 1, label_close + 1);
            }
            None
        }
        _ => {
            let name = source[start + 1..close].trim().to_lowercase();
            (!name.is_empty() && labels.contains(&name)).then_some(close + 1)
        }
    }
}

/// 脚注や参照リンクの名前の `]` を同じ行から探す
fn find_label_end(bytes: &[u8], from: usize) -> Option<usize> {
    let limit = (from + MAX_BRACKET_SCAN).min(bytes.len());
    bytes[from..limit]
        .iter()
        .take_while(|&&byte| byte != b'\n' && byte != b'[')
        .position(|&byte| byte == b']')
        .map(|offset| from + offset)
}

/// 開き括弧に対応する閉じ括弧の位置を返す
///
/// `\` で逃がした括弧は数えない
fn matching_close(bytes: &[u8], open_at: usize, open: u8, close: u8) -> Option<usize> {
    let limit = (open_at + MAX_BRACKET_SCAN).min(bytes.len());
    let mut depth = 0_usize;
    let mut index = open_at;
    while index < limit {
        let byte = bytes[index];
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

/// `index` から始まる URL の終端を返す
///
/// 英数字に続く位置と、日本語など ASCII 以外の文字・空白の手前までを URL とし、
/// 末尾の句読点や対にならない閉じ括弧は含めない
fn url_at(source: &str, index: usize) -> Option<usize> {
    if !source.is_char_boundary(index) {
        return None;
    }
    let rest = &source[index..];
    let scheme = URL_SCHEMES.iter().find(|scheme| {
        rest.as_bytes()
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme.as_bytes()))
    })?;
    if source[..index]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut end = rest
        .char_indices()
        .find(|&(_, ch)| !ch.is_ascii() || ch.is_whitespace() || URL_STOPS.contains(&ch))
        .map_or(rest.len(), |(offset, _)| offset);
    while let Some(last) = rest[..end].chars().next_back() {
        let unbalanced_paren =
            last == ')' && rest[..end].matches('(').count() >= rest[..end].matches(')').count();
        if !URL_TRAILING.contains(&last) || unbalanced_paren || end <= scheme.len() {
            break;
        }
        end -= last.len_utf8();
    }
    (end > scheme.len()).then_some(index + end)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
