//! 字幕 (SRT・WebVTT) を、訳すキューの本文と訳さない部分に分ける
//!
//! 空行で区切ったブロックのうち、タイムコードの行 (`00:00:01,000 --> 00:00:03,000`) を持つものをキューとする
//! キューの番号・識別子・タイムコード・設定は訳さずに残し、続く本文を 1 つずつ訳す
//! 空行なしで次のキューが続くときは、次のタイムコード (と直前の番号の行) の手前で本文を終える
//! `WEBVTT` の見出し・`NOTE` `STYLE` `REGION` のブロックなど、タイムコードの無いブロックは訳さずに残す
//! 本文の両端に並ぶタグ (`<i>` `{\an8}`) は訳す文字列から外し、訳文の前後へそのまま置く

use super::super::inline::{subtitle_override_end, subtitle_tag_end};
use super::{Block, Part, Scanner, push_literal};

// ======================================================================
// 定数
// ======================================================================

/// タイムコードの行にある矢印
const TIMING_ARROW: &str = "-->";
/// キューの先頭から数えて、タイムコードの行がありうる位置の数 (識別子の行を 1 つ許す)
const TIMING_LINE_WINDOW: usize = 2;

// ======================================================================
// 走査
// ======================================================================

impl Scanner<'_> {
    /// 全行を字幕として走査してまとまりに分ける
    pub(super) fn run_subtitle(&mut self) {
        let mut index = 0;
        while index < self.lines.len() {
            index = self.scan_subtitle_block(index);
        }
    }

    /// `start` から始まるブロック (空行までの行) を 1 つ読み、次の行の位置を返す
    fn scan_subtitle_block(&mut self, start: usize) -> usize {
        let lines = self.lines;
        if lines[start].trim().is_empty() {
            self.blocks.push(Block::Raw(lines[start].to_owned()));
            return start + 1;
        }
        let end = lines[start..]
            .iter()
            .position(|line| line.trim().is_empty())
            .map_or(lines.len(), |offset| start + offset);
        let Some(text_start) = timing_line(&lines[start..end]).map(|offset| start + offset + 1)
        else {
            self.blocks.push(Block::Raw(lines[start..end].join("\n")));
            return end;
        };
        // 空行なしで次のキューが続くときは、その手前までを本文とする
        let text_end = next_cue_start(lines, text_start, end).unwrap_or(end);
        self.blocks
            .push(Block::Raw(lines[start..text_start].join("\n")));
        if text_start < text_end {
            self.push_cue(&lines[text_start..text_end].join("\n"));
        }
        text_end
    }

    /// キューの本文を訳す単位として加える
    ///
    /// 両端のタグは訳す文字列から外す。文字や数字が無い本文 (`♪` だけなど) は訳さずに残す
    fn push_cue(&mut self, text: &str) {
        let (lead, core, trail) = split_edge_tags(text);
        if !core.chars().any(char::is_alphanumeric) {
            self.blocks.push(Block::Raw(text.to_owned()));
            return;
        }
        let index = self.segments.len();
        self.segments.push(core.to_owned());
        let mut parts = Vec::new();
        push_literal(&mut parts, lead);
        parts.push(Part::Segment(index));
        push_literal(&mut parts, trail);
        self.blocks.push(Block::Cue(parts));
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// ブロックの中のタイムコードの行の位置を返す
///
/// 先頭の行か、識別子の次の行にあるものだけを認める
fn timing_line(block: &[&str]) -> Option<usize> {
    block
        .iter()
        .take(TIMING_LINE_WINDOW)
        .position(|line| is_timing(line))
}

/// 本文の途中から次のキューが始まる位置 (番号の行があればその行) を返す
///
/// 空行なしでキューを続けた字幕で、次の番号とタイムコードを本文として訳さないために使う
fn next_cue_start(lines: &[&str], text_start: usize, end: usize) -> Option<usize> {
    let timing = (text_start..end).find(|&index| is_timing(lines[index]))?;
    let has_number = timing > text_start
        && !lines[timing - 1].trim().is_empty()
        && lines[timing - 1]
            .trim()
            .bytes()
            .all(|byte| byte.is_ascii_digit());
    Some(if has_number { timing - 1 } else { timing })
}

/// タイムコードの行か (数字で始まり、`-->` を含む)
fn is_timing(line: &str) -> bool {
    line.trim_start()
        .starts_with(|ch: char| ch.is_ascii_digit())
        && line.contains(TIMING_ARROW)
}

/// 本文を、先頭のタグ・本文・末尾のタグに分ける
///
/// タグの隣の空白と改行は、本文へ入れずタグの側へ寄せる
/// 3 つをつなぐと元の本文に戻る
fn split_edge_tags(text: &str) -> (&str, &str, &str) {
    let bytes = text.as_bytes();
    let mut lead = skip_whitespace(bytes, 0);
    while let Some(end) = markup_end_at(bytes, lead) {
        lead = skip_whitespace(bytes, end);
    }
    let mut core_end = trim_end(bytes, lead, bytes.len());
    while let Some(start) = markup_start_before(bytes, lead, core_end) {
        core_end = trim_end(bytes, lead, start);
    }
    (&text[..lead], &text[lead..core_end], &text[core_end..])
}

/// `from` から続く空白を飛ばした位置を返す
fn skip_whitespace(bytes: &[u8], from: usize) -> usize {
    from + bytes[from..]
        .iter()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count()
}

/// `end` の手前に続く空白を (`floor` まで) 削った終端を返す
fn trim_end(bytes: &[u8], floor: usize, end: usize) -> usize {
    let trailing = bytes[floor..end]
        .iter()
        .rev()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count();
    end - trailing
}

/// `index` から始まるタグか位置指定の終端を返す
fn markup_end_at(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes.get(index)? {
        b'<' => subtitle_tag_end(bytes, index),
        b'{' => subtitle_override_end(bytes, index),
        _ => None,
    }
}

/// `end` で終わるタグか位置指定の開始位置を返す (`floor` より前へは戻らない)
fn markup_start_before(bytes: &[u8], floor: usize, end: usize) -> Option<usize> {
    let open = match bytes[floor..end].last()? {
        b'>' => b'<',
        b'}' => b'{',
        _ => return None,
    };
    let start = floor + bytes[floor..end].iter().rposition(|&byte| byte == open)?;
    (markup_end_at(bytes, start) == Some(end)).then_some(start)
}
