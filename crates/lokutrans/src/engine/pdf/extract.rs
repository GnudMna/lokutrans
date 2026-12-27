//! テキスト片から行と段落ブロックを組み立てる
//!
//! PDF のテキストオブジェクト 1 つを `TextRun` とし、ベースラインと間隔から行へ、行間と左端から段落へまとめる
//! 行頭の箇条書き記号と節番号は訳さずに残し、ヘッダ・フッタや記号だけのブロックは訳さない

use std::collections::BTreeSet;

use super::orient::{Orientation, PageBox};
use super::rtl::{self, Direction};
use crate::detect::is_kanji;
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
/// ASCII の句読点のほかに、単語の前後から除く記号 (引用符・ダッシュ・スペイン語の文頭記号など)
const WORD_EDGES: [char; 14] = [
    '“', '”', '„', '‘', '’', '‚', '«', '»', '–', '—', '…', '¿', '¡', '·',
];
/// 同じ行とみなすベースラインのずれ (フォントサイズ比)
const SAME_LINE_RATIO: f32 = 0.5;
/// 列の切れ目とみなす横方向の空き (フォントサイズ比)
const COLUMN_GAP_RATIO: f32 = 1.2;
/// 行頭記号だけの片と本文の片をつなぐ最大の空き (pt)
const MARKER_GAP_MAX: f32 = 40.0;
/// 単語の区切りとみなす横方向の空き (フォントサイズ比)
const WORD_GAP_RATIO: f32 = 0.2;
/// 読む向きを決める手掛かりにする、前後の行までの距離の上限 (フォントサイズ比)
const NEARBY_LINE_RATIO: f32 = 3.0;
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
    /// 文字ごとの位置 (空白を含む)。右から左の行を読む順へ並べ直すのに使う
    pub glyphs: Vec<Glyph>,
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
    ///
    /// 右から左の行では、右端から本文までの幅を左端から測り直した位置
    pub body_left: f32,
    /// 右から左へ読む行か
    pub rtl: bool,
    /// 含むオブジェクト番号
    pub objects: Vec<usize>,
}

impl Line {
    /// 行の始まる側の端を返す
    ///
    /// 右から左の段落では右端の符号を反転し、どちらの向きでも字下げが正の差になるようにする
    fn start(&self, rtl: bool) -> f32 {
        if rtl {
            -self.rect.right
        } else {
            self.rect.left
        }
    }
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

/// 読む向きを決める前の 1 行分の片
struct Draft<'a> {
    /// コンテンツ順の片
    runs: Vec<&'a TextRun>,
    /// 外接矩形
    rect: Rect,
    /// 最大のフォントサイズ
    size: f32,
    /// 左から右の語数と、右から左の語数
    words: (usize, usize),
    /// 読む向き。この行だけでは決まらなければ `None`
    direction: Option<Direction>,
}

impl<'a> Draft<'a> {
    fn new(runs: Vec<&'a TextRun>, direction: Option<Direction>) -> Self {
        Self {
            rect: union_rect(&runs),
            size: runs.iter().map(|run| run.size).fold(1.0, f32::max),
            words: runs
                .iter()
                .map(|run| rtl::count_words(&run.text))
                .fold((0, 0), |sum, words| (sum.0 + words.0, sum.1 + words.1)),
            direction,
            runs,
        }
    }
}

/// テキストオブジェクトを列の切れ目で分けた片
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    /// 文字列
    pub text: String,
    /// 空白を除いた文字の外接矩形
    pub rect: Rect,
    /// 含む文字 (空白を含む)
    pub glyphs: Vec<Glyph>,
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
/// * `Vec<Piece>` - 片 (空白だけの片は含めない)
#[must_use]
pub(crate) fn split_glyphs(glyphs: &[Glyph], size: f32) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rect: Option<Rect> = None;
    let mut start = 0;
    for (index, glyph) in glyphs.iter().enumerate() {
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
                pieces.push(Piece {
                    text: std::mem::take(&mut text),
                    rect: current,
                    glyphs: glyphs[start..index].to_vec(),
                });
                start = index;
                rect = None;
            }
        }
        text.push(glyph.ch);
        rect = Some(rect.map_or(glyph.rect, |current| current.union(glyph.rect)));
    }
    if let Some(current) = rect {
        pieces.push(Piece {
            text,
            rect: current,
            glyphs: glyphs[start..].to_vec(),
        });
    }
    pieces
        .into_iter()
        .filter(|piece| !piece.text.trim().is_empty())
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
/// 右から左へ読む行は、コンテンツ順ではなく位置から読む順を決める
///
/// # Arguments
/// * `runs` - コンテンツ順のテキスト片
///
/// # Returns
/// * `Vec<Line>` - 物理行
#[must_use]
pub(crate) fn build_lines(runs: &[TextRun]) -> Vec<Line> {
    let runs: Vec<&TextRun> = runs
        .iter()
        .filter(|run| !run.text.trim().is_empty())
        .collect();
    let mut drafts = Vec::new();
    for row in runs.chunk_by(|prev, run| same_baseline(prev, run)) {
        if !row.iter().any(|run| rtl::contains_rtl(&run.text)) {
            let lines = split_ltr_lines(row).into_iter();
            drafts.extend(lines.map(|runs| Draft::new(runs, Some(Direction::Ltr))));
            continue;
        }
        for column in split_columns(row) {
            let size = median(column.iter().map(|run| run.size));
            let glyphs = column.iter().flat_map(|run| run.glyphs.iter().copied());
            let direction = rtl::line_direction(glyphs, size);
            drafts.push(Draft::new(column, direction));
        }
    }
    let mut lines = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        match draft
            .direction
            .unwrap_or_else(|| surrounding_direction(&drafts, index))
        {
            Direction::Rtl => lines.push(finish_rtl_line(&draft.runs)),
            Direction::Ltr => {
                let split = split_ltr_lines(&draft.runs);
                lines.extend(split.iter().map(|runs| finish_ltr_line(runs)));
            }
        }
    }
    lines
}

/// 並びだけでは決まらない行の向きを、周りの行から決める
///
/// 前後の近い行の向きがそろえば、それに合わせる
/// 食い違うか近くに無ければページ全体で語数の多い向きとし、同数なら左から右とする
fn surrounding_direction(drafts: &[Draft<'_>], index: usize) -> Direction {
    let prev = nearby_direction(&drafts[index], drafts[..index].iter().rev());
    let next = nearby_direction(&drafts[index], drafts[index + 1..].iter());
    match (prev, next) {
        (Some(prev), Some(next)) if prev == next => prev,
        (Some(direction), None) | (None, Some(direction)) => direction,
        _ => {
            let ltr: usize = drafts.iter().map(|draft| draft.words.0).sum();
            let rtl: usize = drafts.iter().map(|draft| draft.words.1).sum();
            if rtl > ltr {
                Direction::Rtl
            } else {
                Direction::Ltr
            }
        }
    }
}

/// 同じ列の近い行をたどり、最初に見つかった向きを返す
///
/// 向きの決まらない行が続くあいだは、その先までたどる。語の無い行は手掛かりにしない
fn nearby_direction<'a>(
    draft: &Draft<'_>,
    others: impl Iterator<Item = &'a Draft<'a>>,
) -> Option<Direction> {
    let mut bottom = draft.rect.bottom;
    for other in others.filter(|other| other.rect.horizontal_overlap(draft.rect) > 0.0) {
        if (other.rect.bottom - bottom).abs() > draft.size.max(other.size) * NEARBY_LINE_RATIO {
            return None;
        }
        if other.words != (0, 0) && other.direction.is_some() {
            return other.direction;
        }
        bottom = other.rect.bottom;
    }
    None
}

/// 隣り合う 2 つの片で大きいほうのフォントサイズを返す
fn pair_size(prev: &TextRun, run: &TextRun) -> f32 {
    prev.size.max(run.size).max(1.0)
}

/// ベースラインがそろっているか
fn same_baseline(prev: &TextRun, run: &TextRun) -> bool {
    (prev.rect.bottom - run.rect.bottom).abs() < pair_size(prev, run) * SAME_LINE_RATIO
}

/// ベースラインがそろう片を、コンテンツ順に左から右の行へ分ける
///
/// 行頭記号だけの片は、少し離れていても次の片と同じ行にする
fn split_ltr_lines<'a>(row: &[&'a TextRun]) -> Vec<Vec<&'a TextRun>> {
    let mut lines = Vec::new();
    let mut current: Vec<&TextRun> = Vec::new();
    for &run in row {
        if let Some(prev) = current.last() {
            let size = pair_size(prev, run);
            let gap = run.rect.left - prev.rect.right;
            let marker_only = current.len() == 1 && is_marker_only(&prev.text);
            let column_break =
                gap > size * COLUMN_GAP_RATIO && !(marker_only && gap < MARKER_GAP_MAX);
            let went_back = gap < -size * 3.0;
            if column_break || went_back {
                lines.push(std::mem::take(&mut current));
            }
        }
        current.push(run);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// ベースラインがそろう片を、位置をもとに列へ分ける
///
/// 行頭記号だけの片は、少し離れていても隣の片と同じ列にする
///
/// # Arguments
/// * `row` - コンテンツ順の片
///
/// # Returns
/// * `Vec<Vec<&TextRun>>` - 列ごとの片。列も列の中の片もコンテンツ順
fn split_columns<'a>(row: &[&'a TextRun]) -> Vec<Vec<&'a TextRun>> {
    let mut order: Vec<usize> = (0..row.len()).collect();
    order.sort_by(|&a, &b| row[a].rect.left.total_cmp(&row[b].rect.left));
    let mut columns: Vec<Vec<usize>> = Vec::new();
    let mut prev: Option<usize> = None;
    let mut right = f32::MIN;
    for index in order {
        let run = row[index];
        let joins = prev.is_some_and(|prev| {
            let gap = run.rect.left - right;
            let beside_marker = is_marker_only(&row[prev].text) || is_marker_only(&run.text);
            gap <= pair_size(row[prev], run) * COLUMN_GAP_RATIO
                || (beside_marker && gap < MARKER_GAP_MAX)
        });
        match columns.last_mut() {
            Some(column) if joins => column.push(index),
            _ => columns.push(vec![index]),
        }
        right = right.max(run.rect.right);
        prev = Some(index);
    }
    for column in &mut columns {
        column.sort_unstable();
    }
    columns.sort_unstable();
    columns
        .into_iter()
        .map(|column| column.into_iter().map(|index| row[index]).collect())
        .collect()
}

/// 左から右へ読む 1 行分の片から `Line` を作る
///
/// 右から左の語句が混ざる行は、語句の中の順を位置から決め直す
fn finish_ltr_line(runs: &[&TextRun]) -> Line {
    let mut line = finish_line(runs);
    if rtl::contains_rtl(&line.text) {
        let glyphs = runs.iter().flat_map(|run| run.glyphs.iter().copied());
        line.text = collapse_spaces(&rtl::reading_order(glyphs, line.size, Direction::Ltr));
    }
    line
}

/// 右から左へ読む 1 行分の片から `Line` を作る
fn finish_rtl_line(runs: &[&TextRun]) -> Line {
    let mut runs = runs.to_vec();
    runs.sort_by(|a, b| b.rect.right.total_cmp(&a.rect.right));
    let mut line = finish_line(&runs);
    let glyphs = runs.iter().flat_map(|run| run.glyphs.iter().copied());
    line.text = collapse_spaces(&rtl::reading_order(glyphs, line.size, Direction::Rtl));
    line.body_left = line.rect.left;
    if runs.len() > 1 && is_marker_only(&runs[0].text) {
        line.body_left += line.rect.right - runs[1].rect.right;
    }
    line.rtl = true;
    line
}

/// 片をすべて囲む矩形を返す
fn union_rect(runs: &[&TextRun]) -> Rect {
    runs.iter()
        .map(|run| run.rect)
        .reduce(Rect::union)
        .unwrap_or(Rect {
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
            top: 0.0,
        })
}

/// 1 行分の片から `Line` を作る
fn finish_line(runs: &[&TextRun]) -> Line {
    let mut text = String::new();
    let mut prev: Option<&TextRun> = None;
    for run in runs {
        if let Some(prev) = prev {
            let gap = run.rect.left - prev.rect.right;
            let size = pair_size(prev, run);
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
    let rect = union_rect(runs);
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
        rtl: false,
        objects: runs.iter().map(|run| run.object).collect(),
    }
}

/// 物理行を段落の行グループへ分ける
///
/// 行送りが文字サイズに見合い、サイズと太さが同じで、行の始まる側の端がそろうときに同じ段落とする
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
    let start = line.start(first.rtl);
    let first_start = first.start(first.rtl);
    let first_body = first_start + (first.body_left - first.rect.left);
    let hanging = first_is_marked && (start - first_body).abs() < ALIGN_TOLERANCE;
    // 右から左の段落でも、左寄せで組まれていれば左端でそろう
    let aligned = (start - first_start).abs() < ALIGN_TOLERANCE
        || (line.rect.left - first.rect.left).abs() < ALIGN_TOLERANCE;
    let follows_second =
        group.len() > 1 && (start - group[1].start(first.rtl)).abs() < ALIGN_TOLERANCE;
    // 1 行目だけ字下げした段落
    let indented_first = group.len() == 1
        && !first_is_marked
        && start < first_start
        && first_start - start < first.size * 4.0;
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
    let body_left = marker.as_deref().map_or(rect.left, |marker| {
        let first = &lines[0];
        let hanging = lines
            .get(1)
            .map_or(0.0, |line| line.start(first.rtl) - first.start(first.rtl));
        let after_marker = first.body_left - first.rect.left;
        let indent = if hanging > 1.0 {
            hanging
        } else if after_marker > 1.0 {
            after_marker
        } else {
            estimate_marker_width(marker, size)
        };
        // 訳文は左から右へ書くので、右から左の段落でも記号を左端に置く
        let left = if first.rtl {
            rect.left
        } else {
            first.rect.left
        };
        left + indent
    });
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
/// 大文字・小文字の別が無い文字 (和文・ハングル・アラビア文字・タイ文字など) が 2 文字以上あれば訳す
/// 大文字・小文字のある文字 (ラテン文字・ギリシャ文字・キリル文字) は、単語が 2 語以上あるか、全部が大文字ではない単語が 1 語でもあれば訳す
/// 数字や `_` を含む語 (レジスタ名・数値など) と、途中に大文字を含む語は単語とみなさない
///
/// # Arguments
/// * `text` - 本文
///
/// # Returns
/// * `bool` - 訳す語があれば `true`
#[must_use]
pub(crate) fn has_words(text: &str) -> bool {
    let uncased = text
        .chars()
        .filter(|&ch| is_cjk(ch) || is_uncased_letter(ch))
        .count();
    if uncased >= 2 {
        return true;
    }
    let words: Vec<&str> = text
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .map(|token| token.trim_matches(is_word_edge))
        .filter(|token| is_cased_word(token))
        .collect();
    words.len() >= 2 || words.iter().any(|word| !is_all_upper(word))
}

/// 大文字・小文字の別が無い文字体系の文字か
///
/// 上付きの `ª` や数式用の英字は、Unicode では小文字か大文字に当たるので含まない
fn is_uncased_letter(ch: char) -> bool {
    ch.is_alphabetic() && !ch.is_lowercase() && !ch.is_uppercase()
}

/// 単語の前後から除く句読点か
///
/// `_` は識別子の一部なので除かない
fn is_word_edge(ch: char) -> bool {
    (ch.is_ascii_punctuation() && ch != '_') || WORD_EDGES.contains(&ch)
}

/// 大文字・小文字のある文字体系
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CasedScript {
    /// ラテン文字 (ベトナム語などの記号付きの文字と合字を含む)
    Latin,
    /// ギリシャ文字
    Greek,
    /// キリル文字
    Cyrillic,
}

impl CasedScript {
    /// 文字が属する文字体系を返す
    ///
    /// 単位や数式だけに使う文字 (`µ`・`ª`・数式用の英字など) は `None` とする
    fn of(ch: char) -> Option<Self> {
        if !ch.is_alphabetic() {
            return None;
        }
        match ch {
            'A'..='Z'
            | 'a'..='z'
            | '\u{00C0}'..='\u{024F}'
            | '\u{1E00}'..='\u{1EFF}'
            | '\u{FB00}'..='\u{FB06}' => Some(Self::Latin),
            '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}' => Some(Self::Greek),
            '\u{0400}'..='\u{052F}' => Some(Self::Cyrillic),
            _ => None,
        }
    }
}

/// 2 文字以上の、大文字・小文字のある文字体系の単語か
///
/// ハイフンで区切った各部分が 1 つの文字体系だけで、2 文字目以降が小文字か、全部が大文字なら単語とみなす
/// 文字体系が混ざる `Δx`・`μm` などは、数式や単位とみなして除く
///
/// # Arguments
/// * `token` - 前後の句読点を除いた 1 語
///
/// # Returns
/// * `bool` - 単語なら `true`
fn is_cased_word(token: &str) -> bool {
    // 分解形 (NFD) の結合文字は、直前の文字の一部として数えない
    let letters = || token.chars().filter(|&ch| !is_combining_mark(ch));
    if letters().count() < 2 {
        return false;
    }
    let Some(script) = letters().next().and_then(CasedScript::of) else {
        return false;
    };
    token.split('-').all(|part| {
        let mut chars = part.chars().filter(|&ch| !is_combining_mark(ch));
        chars.clone().next().is_some()
            && chars.clone().all(|ch| CasedScript::of(ch) == Some(script))
            && (chars.clone().skip(1).all(char::is_lowercase) || chars.all(char::is_uppercase))
    })
}

/// 直前の文字に付くダイアクリティカルマークか
fn is_combining_mark(ch: char) -> bool {
    matches!(ch, '\u{0300}'..='\u{036F}')
}

/// 小文字を含まない単語か
///
/// # Arguments
/// * `word` - 単語
///
/// # Returns
/// * `bool` - 小文字を含まなければ `true`
fn is_all_upper(word: &str) -> bool {
    !word.chars().any(char::is_lowercase)
}

/// 物理行をつないで 1 段落の文字列にする
///
/// 行末の単語区切りのハイフンは取り除き (複合語のハイフンは残す)、日本語・中国語・タイ語など、語を空白で区切らない文字が絡む境目は空白を入れずにつなぐ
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
        if !joins_without_space(&joined, line) {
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

/// 2 つの行を空白を入れずにつなぐか
///
/// 境目の内側にある文字が、どちらか一方でも [`is_unspaced`] なら詰める
/// `…` や引用符は言語を問わず使うので、飛ばしてその内側を見る
///
/// # Arguments
/// * `before` - 前の行まで
/// * `next` - 次の行
///
/// # Returns
/// * `bool` - 空白を入れないなら `true`
#[must_use]
pub(crate) fn joins_without_space(before: &str, next: &str) -> bool {
    let is_telling = |ch: &char| !matches!(ch, '\u{2010}'..='\u{2027}');
    before
        .chars()
        .rev()
        .find(is_telling)
        .is_some_and(is_unspaced)
        || next.chars().find(is_telling).is_some_and(is_unspaced)
}

/// 日本語・中国語の文字か
///
/// [`is_cjk`] に、BMP の外の漢字 (`𠮷` など)・注音字母・アイヌ語の小書きカナを加える
///
/// # Arguments
/// * `ch` - 文字
///
/// # Returns
/// * `bool` - 日本語・中国語の文字なら `true`
#[must_use]
pub(crate) fn is_japanese_or_chinese(ch: char) -> bool {
    is_cjk(ch)
        || is_kanji(ch)
        || matches!(ch, '\u{3100}'..='\u{312f}' | '\u{31a0}'..='\u{31bf}' | '\u{31f0}'..='\u{31ff}')
}

/// 語を空白で区切らずに書く文字 (日本語・中国語・タイ語・ラオ語・ミャンマー語・クメール語) か
///
/// # Arguments
/// * `ch` - 文字
///
/// # Returns
/// * `bool` - 空白で区切らない文字なら `true`
#[must_use]
pub(crate) fn is_unspaced(ch: char) -> bool {
    is_japanese_or_chinese(ch)
        || matches!(ch, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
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
