//! テキスト片から行と段落ブロックを組み立てる
//!
//! PDF のテキストオブジェクト 1 つを `TextRun` とし、ベースラインと間隔から行へ、行間と左端から段落へまとめる
//! 行頭の箇条書き記号と節番号は訳さずに残し、ヘッダ・フッタや記号だけのブロックは訳さない

use std::collections::BTreeSet;

use super::orient::{Orientation, PageBox};
use crate::engine::hyphen;

// ======================================================================
// 定数
// ======================================================================

/// 行頭記号とみなす文字 (直後に空白が無くてもよい)
const BULLETS: [char; 15] = [
    '•', '●', '○', '■', '□', '◆', '◇', '▪', '▫', '‣', '◦', '►', '▶', '・', '※',
];
/// 直後に空白があるときだけ行頭記号とみなす文字
const SPACED_MARKERS: [char; 6] = ['-', '–', '—', '*', '‡', '†'];
/// 番号のあとの区切り
const NUMBER_DELIMITERS: [char; 2] = ['.', ')'];
/// 番号として認める最大桁数 (各段)
const MAX_NUMBER_DIGITS: usize = 3;
/// 同じ行とみなすベースラインのずれ (フォントサイズ比)
const SAME_LINE_RATIO: f32 = 0.5;
/// 列の切れ目とみなす横方向の空き (フォントサイズ比)
const COLUMN_GAP_RATIO: f32 = 1.2;
/// 行頭記号だけの片と本文の片をつなぐ最大の空き (pt)
const MARKER_GAP_MAX: f32 = 40.0;
/// 単語の区切りとみなす横方向の空き (フォントサイズ比)
const WORD_GAP_RATIO: f32 = 0.2;
/// 同じ段落とみなす行送りの上限 (フォントサイズ比)
const LEADING_RATIO_MAX: f32 = 1.7;
/// 同じ段落とみなすフォントサイズの差 (pt)
const SIZE_TOLERANCE: f32 = 0.6;
/// 左端がそろっているとみなす差 (pt)
const ALIGN_TOLERANCE: f32 = 3.5;
/// ヘッダ・フッタの候補とみなすページ上下の帯 (ページ高さ比)
const MARGIN_BAND_RATIO: f32 = 0.07;
/// 別ページの同じブロックとみなす位置のずれ (pt)
const REPEAT_TOLERANCE: f32 = 3.0;

// ======================================================================
// 型
// ======================================================================

/// PDF 座標系の矩形 (原点は左下、単位は pt)
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    /// 左端
    pub left: f32,
    /// 下端
    pub bottom: f32,
    /// 右端
    pub right: f32,
    /// 上端
    pub top: f32,
}

impl Rect {
    /// 2 つの矩形を囲む矩形を返す
    ///
    /// # Arguments
    /// * `self` - 矩形
    /// * `other` - もう一方
    ///
    /// # Returns
    /// * `Self` - 両方を含む最小の矩形
    #[must_use]
    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            bottom: self.bottom.min(other.bottom),
            right: self.right.max(other.right),
            top: self.top.max(other.top),
        }
    }

    /// 縦方向に重なる長さを返す
    ///
    /// # Arguments
    /// * `self` - 矩形
    /// * `other` - もう一方
    ///
    /// # Returns
    /// * `f32` - 重ならなければ 0 以下
    #[must_use]
    pub(crate) fn vertical_overlap(self, other: Self) -> f32 {
        self.top.min(other.top) - self.bottom.max(other.bottom)
    }

    /// 横方向に重なる長さを返す
    ///
    /// # Arguments
    /// * `self` - 矩形
    /// * `other` - もう一方
    ///
    /// # Returns
    /// * `f32` - 重ならなければ 0 以下
    #[must_use]
    pub(crate) fn horizontal_overlap(self, other: Self) -> f32 {
        self.right.min(other.right) - self.left.max(other.left)
    }
}

/// 文字の塗り色 (RGB)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rgb {
    /// 赤
    pub r: u8,
    /// 緑
    pub g: u8,
    /// 青
    pub b: u8,
}

impl Rgb {
    /// 黒
    pub(crate) const BLACK: Self = Self { r: 0, g: 0, b: 0 };
}

/// ページ上のテキスト片 (テキストオブジェクト 1 つ分)
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextRun {
    /// 文字列
    pub text: String,
    /// 外接矩形
    pub rect: Rect,
    /// 実効フォントサイズ (pt)
    pub size: f32,
    /// 太字か
    pub bold: bool,
    /// 塗り色
    pub color: Rgb,
    /// ページ内のオブジェクト番号
    pub object: usize,
    /// 文字の向き。矩形はこの向きが正立する座標系で持つ
    pub orientation: Orientation,
}

/// 物理行
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// 行の文字列 (空白は 1 つにまとめる)
    pub text: String,
    /// 外接矩形
    pub rect: Rect,
    /// 代表のフォントサイズ
    pub size: f32,
    /// 先頭の片が太字か
    pub bold: bool,
    /// 先頭の片の塗り色
    pub color: Rgb,
    /// 本文の開始位置。行頭記号だけの片が先頭にあるときはその次の片の左端
    pub body_left: f32,
    /// 含むオブジェクト番号
    pub objects: Vec<usize>,
}

/// 訳さずに残す理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeepReason {
    /// ページ上下の帯にあり、複数ページで同じ位置・同じ文字列が繰り返される (ヘッダ・フッタ)
    Margin,
    /// 訳す語が無い (記号・番号・識別子だけ)
    NoWords,
}

/// 段落ブロック
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    /// 構成する物理行
    pub lines: Vec<Line>,
    /// 外接矩形
    pub rect: Rect,
    /// 代表のフォントサイズ
    pub size: f32,
    /// 太字か
    pub bold: bool,
    /// 先頭の行の塗り色
    pub color: Rgb,
    /// 行頭記号または節番号。訳さずに元の位置へ描き直す
    pub marker: Option<String>,
    /// 本文の左端 (記号付きのときは記号の後ろ)
    pub body_left: f32,
    /// 訳す本文 (記号を除き、行をつないだもの)
    pub body: String,
    /// 訳さない理由。訳すブロックは `None`
    pub keep: Option<KeepReason>,
    /// ページ上下の帯にある (ヘッダ・フッタの候補)
    pub in_margin_band: bool,
    /// 含むオブジェクト番号
    pub objects: BTreeSet<usize>,
    /// 文字の向き。矩形と行はこの向きが正立する座標系で持つ
    pub orientation: Orientation,
}

impl Block {
    /// 訳すブロックか
    ///
    /// # Arguments
    /// * `self` - 段落ブロック
    ///
    /// # Returns
    /// * `bool` - 訳すなら `true`
    #[must_use]
    pub(crate) const fn translates(&self) -> bool {
        self.keep.is_none()
    }
}

/// テキストオブジェクト内の 1 文字
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glyph {
    /// 文字
    pub ch: char,
    /// 外接矩形
    pub rect: Rect,
}

// ======================================================================
// 関数
// ======================================================================

/// 1 つのテキストオブジェクトの文字を、列の切れ目で片に分ける
///
/// 表の見出しや定義リストのように、1 つのオブジェクトに離れた列が入っていることがある
/// 空白でない文字どうしの横の空きが列の切れ目ほどあれば分ける
///
/// # Arguments
/// * `glyphs` - コンテンツ順の文字
/// * `size` - 実効フォントサイズ (pt)
///
/// # Returns
/// * `Vec<(String, Rect)>` - 片ごとの文字列と外接矩形 (空白だけの片は含めない)
#[must_use]
pub(crate) fn split_glyphs(glyphs: &[Glyph], size: f32) -> Vec<(String, Rect)> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rect: Option<Rect> = None;
    for glyph in glyphs {
        if glyph.ch.is_whitespace() {
            text.push(' ');
            continue;
        }
        if let Some(current) = rect {
            let gap = glyph.rect.left - current.right;
            let new_line = (glyph.rect.bottom - current.bottom).abs() > size.max(1.0);
            // 行頭記号は本文と別の片にし、本文の開始位置 (折り返し行の字下げ) を取れるようにする
            let after_marker = pieces.is_empty() && text.ends_with(' ') && is_marker_only(&text);
            if gap > size.max(1.0) * COLUMN_GAP_RATIO || new_line || after_marker {
                pieces.push((std::mem::take(&mut text), current));
                rect = None;
            }
        }
        text.push(glyph.ch);
        rect = Some(rect.map_or(glyph.rect, |current| current.union(glyph.rect)));
    }
    if let Some(current) = rect {
        pieces.push((text, current));
    }
    pieces
        .into_iter()
        .filter(|(text, _)| !text.trim().is_empty())
        .collect()
}

/// 向きごとに `build_blocks` でまとめた段落ブロックを返す
///
/// # Arguments
/// * `runs` - コンテンツ順のテキスト片
/// * `page` - ページの表示範囲
///
/// # Returns
/// * `Vec<Block>` - 向きごとに、コンテンツ順の段落ブロック
#[must_use]
pub(crate) fn build_page_blocks(runs: &[TextRun], page: PageBox) -> Vec<Block> {
    Orientation::ALL
        .into_iter()
        .flat_map(|orientation| {
            let runs: Vec<TextRun> = runs
                .iter()
                .filter(|run| run.orientation == orientation)
                .cloned()
                .collect();
            let mut blocks = build_blocks(&runs, page.frame(orientation).height);
            for block in &mut blocks {
                block.orientation = orientation;
            }
            blocks
        })
        .collect()
}

/// テキスト片をページの段落ブロックへまとめる
///
/// # Arguments
/// * `runs` - コンテンツ順のテキスト片
/// * `page_height` - ページの高さ (pt)
///
/// # Returns
/// * `Vec<Block>` - コンテンツ順の段落ブロック
#[must_use]
pub(crate) fn build_blocks(runs: &[TextRun], page_height: f32) -> Vec<Block> {
    let lines = build_lines(runs);
    group_lines(lines)
        .into_iter()
        .map(|lines| finish_block(lines, page_height))
        .collect()
}

/// テキスト片を物理行へまとめる
///
/// ベースラインが変わる、列の切れ目ほど離れる、左へ大きく戻るときに改行とみなす
/// 行頭記号だけの片は、少し離れていても次の片と同じ行にする
///
/// # Arguments
/// * `runs` - コンテンツ順のテキスト片
///
/// # Returns
/// * `Vec<Line>` - 物理行
#[must_use]
pub(crate) fn build_lines(runs: &[TextRun]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut current: Vec<&TextRun> = Vec::new();
    for run in runs {
        if run.text.trim().is_empty() {
            continue;
        }
        if let Some(prev) = current.last() {
            let size = prev.size.max(run.size).max(1.0);
            let same_line = (prev.rect.bottom - run.rect.bottom).abs() < size * SAME_LINE_RATIO;
            let gap = run.rect.left - prev.rect.right;
            let marker_only = current.len() == 1 && is_marker_only(&prev.text);
            let column_break =
                gap > size * COLUMN_GAP_RATIO && !(marker_only && gap < MARKER_GAP_MAX);
            let went_back = gap < -size * 3.0;
            if !same_line || column_break || went_back {
                lines.push(finish_line(&current));
                current.clear();
            }
        }
        current.push(run);
    }
    if !current.is_empty() {
        lines.push(finish_line(&current));
    }
    lines
}

/// 1 行分の片から `Line` を作る
fn finish_line(runs: &[&TextRun]) -> Line {
    let mut text = String::new();
    let mut prev: Option<&TextRun> = None;
    for run in runs {
        if let Some(prev) = prev {
            let gap = run.rect.left - prev.rect.right;
            let size = prev.size.max(run.size).max(1.0);
            let joined_by_space =
                text.ends_with(char::is_whitespace) || run.text.starts_with(char::is_whitespace);
            let both_cjk = text.trim_end().chars().last().is_some_and(is_cjk)
                && run.text.trim_start().chars().next().is_some_and(is_cjk);
            if !joined_by_space && !both_cjk && gap > size * WORD_GAP_RATIO {
                text.push(' ');
            }
        }
        text.push_str(&run.text);
        prev = Some(run);
    }
    let rect = runs
        .iter()
        .map(|run| run.rect)
        .reduce(Rect::union)
        .unwrap_or(Rect {
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
            top: 0.0,
        });
    let body_left = if runs.len() > 1 && is_marker_only(&runs[0].text) {
        runs[1].rect.left
    } else {
        rect.left
    };
    Line {
        text: collapse_spaces(&text),
        rect,
        size: median(runs.iter().map(|run| run.size)),
        bold: runs.first().is_some_and(|run| run.bold),
        color: runs.first().map_or(Rgb::BLACK, |run| run.color),
        body_left,
        objects: runs.iter().map(|run| run.object).collect(),
    }
}

/// 物理行を段落の行グループへ分ける
///
/// 行送りが文字サイズに見合い、サイズと太さが同じで、左端がそろうときに同じ段落とする
/// 行頭記号で始まる行は新しい段落にする
fn group_lines(lines: Vec<Line>) -> Vec<Vec<Line>> {
    let mut groups: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let starts_marker = split_marker(&line.text).is_some();
        if let Some(group) = groups.last_mut()
            && !starts_marker
            && continues_block(group, &line)
        {
            group.push(line);
            continue;
        }
        groups.push(vec![line]);
    }
    groups
}

/// `line` が `group` の段落の続きか
fn continues_block(group: &[Line], line: &Line) -> bool {
    let first = &group[0];
    let last = &group[group.len() - 1];
    let step = last.rect.bottom - line.rect.bottom;
    if step <= 0.0 || step > last.size.max(1.0) * LEADING_RATIO_MAX {
        return false;
    }
    if (last.size - line.size).abs() > SIZE_TOLERANCE || last.bold != line.bold {
        return false;
    }
    let first_is_marked = split_marker(&first.text).is_some();
    let hanging = first_is_marked && (line.rect.left - first.body_left).abs() < ALIGN_TOLERANCE;
    let aligned = (line.rect.left - first.rect.left).abs() < ALIGN_TOLERANCE;
    let follows_second =
        group.len() > 1 && (line.rect.left - group[1].rect.left).abs() < ALIGN_TOLERANCE;
    // 1 行目だけ字下げした段落
    let indented_first = group.len() == 1
        && !first_is_marked
        && line.rect.left < first.rect.left
        && first.rect.left - line.rect.left < first.size * 4.0;
    hanging || aligned || follows_second || indented_first
}

/// 行グループから段落ブロックを作る
fn finish_block(lines: Vec<Line>, page_height: f32) -> Block {
    let rect = lines
        .iter()
        .map(|line| line.rect)
        .reduce(Rect::union)
        .unwrap_or(lines[0].rect);
    let size = median(lines.iter().map(|line| line.size));
    let bold = lines[0].bold;
    let color = lines[0].color;
    let objects = lines
        .iter()
        .flat_map(|line| line.objects.iter().copied())
        .collect();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    let joined = join_lines(&texts);
    let (marker, body) = match split_marker(&joined) {
        Some((marker, body)) => (Some(marker.to_owned()), body.to_owned()),
        None => (None, joined.clone()),
    };
    let body_left = if marker.is_some() {
        if lines.len() > 1 && lines[1].rect.left > lines[0].rect.left + 1.0 {
            lines[1].rect.left
        } else if lines[0].body_left > lines[0].rect.left + 1.0 {
            lines[0].body_left
        } else {
            lines[0].rect.left + estimate_marker_width(marker.as_deref().unwrap_or(""), size)
        }
    } else {
        rect.left
    };
    let band = page_height * MARGIN_BAND_RATIO;
    let in_margin_band = rect.top < band || rect.bottom > page_height - band;
    let keep = keep_reason(&body);
    Block {
        lines,
        rect,
        size,
        bold,
        color,
        marker,
        body_left,
        body,
        keep,
        in_margin_band,
        objects,
        orientation: Orientation::default(),
    }
}

/// 訳さない理由を返す
fn keep_reason(body: &str) -> Option<KeepReason> {
    if !has_words(body) {
        return Some(KeepReason::NoWords);
    }
    None
}

/// 複数ページで繰り返される帯内のブロックをヘッダ・フッタとして訳さない印を付ける
///
/// 帯にあり、別のページに同じ位置 (左端・上端) と同じ文字列 (数字は区別しない) のブロックがあるものだけを対象にする
/// 1 ページしかない PDF や、繰り返されない帯内のブロックは訳す
///
/// # Arguments
/// * `pages` - ページごとのブロック
pub(crate) fn mark_repeated_margins(pages: &mut [Vec<Block>]) {
    // 先に全ページ分の候補の署名を集め、同じページ内の重複は数えない
    let signatures: Vec<Vec<Option<(String, Orientation, Rect)>>> = pages
        .iter()
        .map(|blocks| {
            blocks
                .iter()
                .map(|block| {
                    (block.in_margin_band && block.keep.is_none())
                        .then(|| (normalize_digits(&block.body), block.orientation, block.rect))
                })
                .collect()
        })
        .collect();
    for (page, blocks) in pages.iter_mut().enumerate() {
        for (block, signature) in blocks.iter_mut().zip(&signatures[page]) {
            let Some((text, orientation, rect)) = signature else {
                continue;
            };
            let repeated = signatures.iter().enumerate().any(|(other, candidates)| {
                other != page
                    && candidates
                        .iter()
                        .flatten()
                        .any(|(other_text, turned, other_rect)| {
                            other_text == text
                                && turned == orientation
                                && (other_rect.left - rect.left).abs() <= REPEAT_TOLERANCE
                                && (other_rect.top - rect.top).abs() <= REPEAT_TOLERANCE
                        })
            });
            if repeated {
                block.keep = Some(KeepReason::Margin);
            }
        }
    }
}

/// 数字の連なりを `#` 1 文字にそろえる (ページ番号違いを同じ文字列として扱う)
fn normalize_digits(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_digits = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            out.push(ch);
            in_digits = false;
        }
    }
    out
}

/// 訳す語があるか
///
/// 日本語の文字が 2 文字以上あるか、英単語が 2 語以上あるか、全部が大文字ではない英単語が 1 語でもあれば訳す
/// 数字や `_` を含む語 (レジスタ名・数値など) と、途中に大文字を含む語は英単語とみなさない
///
/// # Arguments
/// * `text` - 本文
///
/// # Returns
/// * `bool` - 訳す語があれば `true`
#[must_use]
pub(crate) fn has_words(text: &str) -> bool {
    let cjk = text.chars().filter(|&ch| is_cjk(ch)).count();
    if cjk >= 2 {
        return true;
    }
    let words: Vec<&str> = text
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .map(|token| token.trim_matches(|ch: char| ch.is_ascii_punctuation() && ch != '_'))
        .filter(|token| is_english_word(token))
        .collect();
    words.len() >= 2 || words.iter().any(|word| !is_all_upper(word))
}

/// 2 文字以上の英単語か
///
/// ハイフンで区切った各部分が英字だけで、2 文字目以降が小文字か、全部が大文字なら英単語とみなす
///
/// # Arguments
/// * `token` - 前後の句読点を除いた 1 語
///
/// # Returns
/// * `bool` - 英単語なら `true`
fn is_english_word(token: &str) -> bool {
    token.len() >= 2
        && token.split('-').all(|part| {
            let mut chars = part.chars();
            chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
                && (chars.clone().all(|ch| ch.is_ascii_lowercase())
                    || chars.all(|ch| ch.is_ascii_uppercase()))
        })
}

/// 英字が全部大文字か
///
/// # Arguments
/// * `word` - 英単語
///
/// # Returns
/// * `bool` - 小文字を含まなければ `true`
fn is_all_upper(word: &str) -> bool {
    !word.chars().any(|ch| ch.is_ascii_lowercase())
}

/// 物理行をつないで 1 段落の文字列にする
///
/// 行末の単語区切りのハイフンは取り除き (複合語のハイフンは残す)、日本語どうしは空白を入れずにつなぐ
///
/// # Arguments
/// * `lines` - 上から順の物理行
///
/// # Returns
/// * `String` - つないだ本文
#[must_use]
pub(crate) fn join_lines(lines: &[&str]) -> String {
    let mut joined = String::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if joined.is_empty() {
            joined.push_str(line);
            continue;
        }
        let next_lower = line.chars().next().is_some_and(char::is_lowercase);
        let ends_hyphen = joined.ends_with('-') && !joined.ends_with(" -");
        if ends_hyphen && next_lower {
            if hyphen::should_remove(&joined[..joined.len() - 1], line) {
                joined.pop();
            }
            joined.push_str(line);
            continue;
        }
        let prev_cjk = joined.chars().last().is_some_and(is_cjk);
        let next_cjk = line.chars().next().is_some_and(is_cjk);
        if !(prev_cjk || next_cjk) {
            joined.push(' ');
        }
        joined.push_str(line);
    }
    joined
}

/// 行頭の箇条書き記号または節番号を本文と分ける
///
/// `•` などの記号、`-` などの空白付き記号、`1.` / `1.2.3` / `(1)` / `a)` の番号に対応する
///
/// # Arguments
/// * `text` - 行または段落の文字列
///
/// # Returns
/// * `Option<(&str, &str)>` - 記号と、空白を除いた本文。記号が無い、または本文が空なら `None`
#[must_use]
pub(crate) fn split_marker(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let first = text.chars().next()?;
    let end = if BULLETS.contains(&first) {
        first.len_utf8()
    } else if SPACED_MARKERS.contains(&first) {
        let end = first.len_utf8();
        if !text[end..].starts_with(char::is_whitespace) {
            return None;
        }
        end
    } else {
        number_marker_len(text)?
    };
    let body = text[end..].trim_start();
    if body.is_empty() {
        return None;
    }
    Some((&text[..end], body))
}

/// 行頭の番号の長さを返す
///
/// 番号の直後は空白で区切られていること
fn number_marker_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    // `(1)` 形式
    if bytes.first() == Some(&b'(') {
        let close = text.find(')')?;
        let inner = &text[1..close];
        let valid = !inner.is_empty()
            && inner.len() <= MAX_NUMBER_DIGITS
            && inner.chars().all(|ch| ch.is_ascii_alphanumeric());
        return (valid && text[close + 1..].starts_with(char::is_whitespace)).then_some(close + 1);
    }
    // `a)` 形式
    if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b')' {
        return text[2..].starts_with(char::is_whitespace).then_some(2);
    }
    // `1.` / `1.2.3` / `1)` 形式
    let mut end = 0;
    let mut digits = 0;
    let mut groups = 0;
    for (index, ch) in text.char_indices() {
        if ch.is_ascii_digit() {
            digits += 1;
            if digits > MAX_NUMBER_DIGITS {
                return None;
            }
            end = index + 1;
        } else if NUMBER_DELIMITERS.contains(&ch) && digits > 0 {
            groups += 1;
            digits = 0;
            end = index + 1;
            if ch == ')' {
                break;
            }
        } else {
            break;
        }
    }
    let numbered = end > 0 && (groups > 0 || text[..end].chars().all(|ch| ch.is_ascii_digit()));
    // 区切りの無い数字だけ (`32 bits` など) は番号にしない
    let has_delimiter = groups > 0;
    if !numbered || !has_delimiter {
        return None;
    }
    text[end..].starts_with(char::is_whitespace).then_some(end)
}

/// 片が行頭記号だけか
fn is_marker_only(text: &str) -> bool {
    let text = text.trim();
    let mut chars = text.chars();
    let (Some(first), None) = (chars.next(), chars.next()) else {
        return false;
    };
    BULLETS.contains(&first) || SPACED_MARKERS.contains(&first)
}

/// 行頭記号の幅を見積もる (後ろの空白を含む)
fn estimate_marker_width(marker: &str, size: f32) -> f32 {
    let chars = u16::try_from(marker.chars().count()).unwrap_or(u16::MAX);
    f32::from(chars) * size * 0.55 + size * 0.5
}

/// 日本語・中国語の文字か (かな・漢字・全角記号)
///
/// # Arguments
/// * `ch` - 文字
///
/// # Returns
/// * `bool` - 和文の文字なら `true`
#[must_use]
pub(crate) fn is_cjk(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

/// 連続する空白を 1 つにまとめ、前後の空白を除く
fn collapse_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 中央値を返す (空なら 0)
fn median(values: impl Iterator<Item = f32>) -> f32 {
    let mut values: Vec<f32> = values.collect();
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
