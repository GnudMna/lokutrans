//! テキストファイルを、訳す段落と訳さない部分に分ける
//!
//! 空行で区切った段落を 1 つずつ訳す単位 (セグメント) にする。Markdown ではさらに、
//! フロントマター・コードブロック・HTML ブロック・参照リンクの定義を訳さずに残し、
//! 表は行の区切りの `|` を残してセルごとに訳す
//! 字幕 (SRT・WebVTT) では、番号・タイムコード・設定行を訳さずに残し、キューの本文を 1 つずつ訳す
//! 訳したあとは、元の行構成・改行コード・末尾の改行を保って文字列へ戻す

mod subtitle;

use std::collections::HashSet;

use super::TextFormat;
use super::inline::BacktickRuns;

// ======================================================================
// 定数
// ======================================================================

/// 行頭に許す字下げの上限 (これを超えると字下げコードブロック)
const MAX_BLOCK_INDENT: usize = 3;
/// コードブロックの開始とみなす字下げの幅
const CODE_INDENT: usize = 4;
/// フェンスの最小の長さ
const MIN_FENCE: usize = 3;
/// 箇条書きの記号のあとに許す空白の上限 (これを超えると項目の中の字下げコードブロック)
const MAX_MARKER_PADDING: usize = 4;
/// 中に空行があっても終了タグの行まで続く HTML ブロックのタグ
const VERBATIM_TAGS: &[&str] = &["pre", "script", "style", "textarea"];
/// `BLOCK_TAGS` のうち、CommonMark では段落を中断しないタグ (引用の中ではブロックにしない)
const NON_INTERRUPTING_TAGS: &[&str] = &["br", "img", "picture", "source"];
/// HTML ブロックとして訳さずに残すタグ
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "body",
    "br",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "img",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "nav",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "picture",
    "pre",
    "script",
    "section",
    "source",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "ul",
];

// ======================================================================
// 型
// ======================================================================

/// 訳す部分と訳さない部分の並び
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// 訳さずにそのまま残す文字列
    Literal(String),
    /// 訳す段落 (セグメントの番号)
    Segment(usize),
    /// 表のセル (セグメントの番号)。訳文の改行と `|` を整える
    Cell(usize),
}

/// 1 つのまとまり
#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    /// 訳さずに残す行 (空行・コードブロックなど)。行は `\n` でつなぐ
    Raw(String),
    /// 訳す部分を含む行
    Text(Vec<Part>),
    /// 字幕のキューの本文。空行を含められないため、対訳でも空行を挟まない
    Cue(Vec<Part>),
}

/// 引用や箇条書きのまとまり
#[derive(Debug, Clone, Copy)]
enum Container {
    /// 引用 (`>`)
    Quote,
    /// 箇条書きの項目。値は本文を始める字下げの幅
    Item(usize),
}

/// コードフェンスの開始行
#[derive(Debug, Clone)]
struct Fence {
    /// 記号 (バッククォートかチルダ)
    byte: u8,
    /// 記号の並びの長さ
    length: usize,
    /// 開始行で記号の前にある引用と箇条書き (外側から順)
    containers: Vec<Container>,
}

/// 出力の書き方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderStyle {
    /// 訳文だけ
    Translated,
    /// 訳す段落の前に原文を置き、空行を挟んで訳文を続ける (字幕のキューでは次の行に続ける)
    Bilingual,
}

/// 訳す段落に分けたファイルの内容
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// 先頭からのまとまり
    blocks: Vec<Block>,
    /// 訳す原文 (出現順)
    segments: Vec<String>,
    /// 参照リンクの定義にある名前 (小文字)
    labels: HashSet<String>,
    /// 入力が `\r\n` の改行だったか
    crlf: bool,
    /// 入力が改行で終わっていたか
    trailing_newline: bool,
}

/// 走査の状態
struct Scanner<'a> {
    lines: &'a [&'a str],
    markdown: bool,
    blocks: Vec<Block>,
    segments: Vec<String>,
    labels: HashSet<String>,
    /// 直前までの行が箇条書きの中か (字下げの続きをコードとみなさない)
    in_list: bool,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl Document {
    /// 本文を訳す段落に分ける
    ///
    /// # Arguments
    /// * `text` - ファイルの本文
    /// * `format` - ファイルの種類
    ///
    /// # Returns
    /// * `Document` - 分けた内容
    #[must_use]
    pub fn parse(text: &str, format: TextFormat) -> Self {
        let crlf = text.contains("\r\n");
        let normalized = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        };
        let trailing_newline = normalized.ends_with('\n');
        let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
        let lines: Vec<&str> = body.split('\n').collect();
        let mut scanner = Scanner {
            lines: &lines,
            markdown: format == TextFormat::Markdown,
            blocks: Vec::new(),
            segments: Vec::new(),
            labels: HashSet::new(),
            in_list: false,
        };
        if format == TextFormat::Subtitle {
            scanner.run_subtitle();
        } else {
            scanner.run();
        }
        Self {
            blocks: scanner.blocks,
            segments: scanner.segments,
            labels: scanner.labels,
            crlf,
            trailing_newline,
        }
    }

    /// 訳す原文を出現順に返す
    ///
    /// # Arguments
    /// * `self` - 分けた内容
    ///
    /// # Returns
    /// * `&[String]` - 段落とセルの原文
    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// 参照リンクの定義にある名前を返す
    ///
    /// # Arguments
    /// * `self` - 分けた内容
    ///
    /// # Returns
    /// * `&HashSet<String>` - 小文字にした名前
    #[must_use]
    pub const fn labels(&self) -> &HashSet<String> {
        &self.labels
    }

    /// 訳を元の行構成へ戻して文字列にする
    ///
    /// `translations` が `None` の段落は原文のまま残す
    /// 対訳では、訳が原文と違う段落だけ、原文のあとに空行を挟んで訳文を置く
    /// 字幕のキューは、空行でキューが終わるため、原文の次の行に訳文を置く
    ///
    /// # Arguments
    /// * `self` - 分けた内容
    /// * `translations` - セグメントと同じ順の訳
    /// * `style` - 出力の書き方
    ///
    /// # Returns
    /// * `String` - 入力と同じ改行コード・末尾の改行で組み直した本文
    #[must_use]
    pub fn render(&self, translations: &[Option<String>], style: RenderStyle) -> String {
        let blocks: Vec<String> = self
            .blocks
            .iter()
            .map(|block| match block {
                Block::Raw(text) => text.clone(),
                Block::Text(parts) => {
                    let original = self.render_parts(parts, translations, false, false);
                    let translated = self.render_parts(parts, translations, true, false);
                    if style == RenderStyle::Translated || original == translated {
                        translated
                    } else {
                        format!("{original}\n\n{translated}")
                    }
                }
                Block::Cue(parts) => {
                    let original = self.render_parts(parts, translations, false, true);
                    let translated = self.render_parts(parts, translations, true, true);
                    if style == RenderStyle::Translated || original == translated {
                        translated
                    } else {
                        format!("{original}\n{translated}")
                    }
                }
            })
            .collect();
        let mut text = blocks.join("\n");
        if self.trailing_newline {
            text.push('\n');
        }
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        text
    }

    /// 1 つのまとまりを、原文または訳文の並びで組む
    ///
    /// `cue` が真のときは、訳文の空行を除く (空行は字幕のキューの終わりになるため)
    fn render_parts(
        &self,
        parts: &[Part],
        translations: &[Option<String>],
        translated: bool,
        cue: bool,
    ) -> String {
        let pick = |index: usize| {
            let original = self.segments[index].as_str();
            if translated {
                translations
                    .get(index)
                    .and_then(Option::as_deref)
                    .unwrap_or(original)
            } else {
                original
            }
        };
        let mut out = String::new();
        for part in parts {
            match part {
                Part::Literal(text) => out.push_str(text),
                Part::Cell(index)
                    if translated && translations.get(*index).is_some_and(Option::is_some) =>
                {
                    out.push_str(&escape_cell(pick(*index)));
                }
                Part::Segment(index)
                    if cue
                        && translated
                        && translations.get(*index).is_some_and(Option::is_some) =>
                {
                    out.push_str(&without_blank_lines(pick(*index)));
                }
                Part::Segment(index) | Part::Cell(index) => out.push_str(pick(*index)),
            }
        }
        out
    }
}

// ======================================================================
// 走査
// ======================================================================

impl Scanner<'_> {
    /// 全行を走査してまとまりに分ける
    fn run(&mut self) {
        let mut index = 0;
        while index < self.lines.len() {
            index = self.scan_block(index);
        }
    }

    /// `index` から始まるまとまりを 1 つ読み、次の行の位置を返す
    fn scan_block(&mut self, index: usize) -> usize {
        let line = self.lines[index];
        if line.trim().is_empty() {
            self.blocks.push(Block::Raw(line.to_owned()));
            return index + 1;
        }
        self.track_list(line);
        if self.markdown {
            if let Some(end) = self.raw_end(index) {
                self.blocks
                    .push(Block::Raw(self.lines[index..end].join("\n")));
                return end;
            }
            if let Some(end) = self.table_end(index) {
                self.push_table(index, end);
                return end;
            }
            if is_atx_heading(line) {
                self.push_segment(line.to_owned());
                return index + 1;
            }
        }
        self.scan_paragraph(index)
    }

    /// 空行までの行を 1 つの段落にする
    fn scan_paragraph(&mut self, start: usize) -> usize {
        let mut end = start + 1;
        while end < self.lines.len()
            && !self.lines[end].trim().is_empty()
            && !(self.markdown && self.starts_other_block(end))
        {
            self.track_list(self.lines[end]);
            end += 1;
        }
        self.push_segment(self.lines[start..end].join("\n"));
        end
    }

    /// 段落を訳す単位として加える
    ///
    /// 文字や数字が無い段落 (`---` など) は訳さずに残す
    fn push_segment(&mut self, text: String) {
        if !text.chars().any(char::is_alphanumeric) {
            self.blocks.push(Block::Raw(text));
            return;
        }
        let index = self.segments.len();
        self.segments.push(text);
        self.blocks.push(Block::Text(vec![Part::Segment(index)]));
    }

    /// 段落の途中で別のまとまりが始まる行か
    fn starts_other_block(&self, index: usize) -> bool {
        let line = self.lines[index];
        fence_open(line, self.in_list).is_some()
            || self.html_block_containers(index).is_some()
            || self.quoted_code_containers(index).is_some()
            || is_atx_heading(line)
            || self.is_table_start(index)
    }

    /// 箇条書きの中にいるかを更新する
    fn track_list(&mut self, line: &str) {
        let trimmed = line.trim_start();
        if is_list_item(trimmed) {
            self.in_list = true;
        } else if line.len() == trimmed.len() {
            self.in_list = false;
        }
    }

    /// 訳さずに残すまとまりの終わりの位置 (次の行) を返す
    fn raw_end(&mut self, index: usize) -> Option<usize> {
        let line = self.lines[index];
        if index == 0
            && let Some(end) = self.front_matter_end()
        {
            return Some(end);
        }
        if let Some(fence) = fence_open(line, self.in_list) {
            return Some(self.fence_end(index, &fence));
        }
        if let Some(containers) = self.html_block_containers(index) {
            return Some(self.html_block_end(index, &containers));
        }
        if self.is_indented_code_start(index) {
            return Some(self.indented_code_end(index));
        }
        if let Some(containers) = self.quoted_code_containers(index) {
            return Some(self.quoted_code_end(index, &containers));
        }
        if let Some(label) = reference_definition_label(line) {
            self.labels.insert(label);
            return Some(index + 1);
        }
        None
    }

    /// コードブロックの終わりの位置を返す
    ///
    /// 閉じフェンスの行まで。引用や箇条書きの記号と同じ行で始まるときは、その外へ出る行の手前でも終える
    fn fence_end(&self, index: usize, fence: &Fence) -> usize {
        for (end, line) in self.lines.iter().enumerate().skip(index + 1) {
            let Some(content) = strip_containers(line, &fence.containers) else {
                return end;
            };
            if is_fence_close(content, fence) {
                return end + 1;
            }
        }
        self.lines.len()
    }

    /// 先頭のフロントマターの終わりの位置を返す
    fn front_matter_end(&self) -> Option<usize> {
        let fence = self.lines[0].trim_end();
        if fence != "---" && fence != "+++" {
            return None;
        }
        self.lines[1..]
            .iter()
            .position(|line| {
                let line = line.trim_end();
                line == fence || (fence == "---" && line == "...")
            })
            .map(|offset| offset + 2)
    }

    /// HTML ブロックの開始行なら、それを囲む引用 (と外側の箇条書き) を返す
    fn html_block_containers(&self, index: usize) -> Option<Vec<Container>> {
        let (containers, content) = quote_containers(self.lines[index], self.in_list);
        html_block_start(content, !containers.is_empty()).then_some(containers)
    }

    /// HTML ブロックの終わりの位置を返す
    ///
    /// コメントは `-->` を含む行まで、`VERBATIM_TAGS` は終了タグを含む行まで、
    /// それ以外は次の空行の手前まで。引用の中では、引用の外へ出る行の手前でも終える
    fn html_block_end(&self, index: usize, containers: &[Container]) -> usize {
        let mut comment = false;
        let mut verbatim = false;
        for (end, line) in self.lines.iter().enumerate().skip(index) {
            let Some(mut content) = strip_containers(line, containers) else {
                return end;
            };
            if end == index {
                let first = content.trim_start();
                verbatim = is_verbatim_start(first);
                if let Some(rest) = first.strip_prefix("<!--") {
                    comment = true;
                    content = rest;
                }
            }
            if comment {
                if content.contains("-->") {
                    return end + 1;
                }
            } else if verbatim {
                if has_verbatim_end(content) {
                    return end + 1;
                }
            } else if content.trim().is_empty() {
                return end;
            }
        }
        self.lines.len()
    }

    /// 字下げコードブロックの始まりか
    ///
    /// 直前が空行 (または先頭) で、箇条書きの続きではないときだけ
    fn is_indented_code_start(&self, index: usize) -> bool {
        is_code_indented(self.lines[index])
            && !self.in_list
            && (index == 0 || self.lines[index - 1].trim().is_empty())
    }

    /// 字下げコードブロックの終わりの位置を返す (末尾の空行は含めない)
    fn indented_code_end(&self, index: usize) -> usize {
        let mut end = index;
        while end < self.lines.len()
            && (is_code_indented(self.lines[end]) || self.lines[end].trim().is_empty())
        {
            end += 1;
        }
        while end > index + 1 && self.lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        end
    }

    /// 引用の中の字下げコードブロックの始まりなら、それを囲む引用 (と外側の箇条書き) を返す
    ///
    /// 直前が引用の中の空行か浅い行 (または先頭) で、引用の中の箇条書きの続きではないときだけ
    fn quoted_code_containers(&self, index: usize) -> Option<Vec<Container>> {
        let (containers, content) = quote_containers(self.lines[index], self.in_list);
        if containers.is_empty() || !is_code_indented(content) {
            return None;
        }
        if index > 0 {
            let mut previous = self.lines[index - 1];
            // 箇条書きの下の引用は、直前の行の字下げの深さを問わない
            if matches!(containers.first(), Some(Container::Item(_))) {
                previous = previous.trim_start();
            }
            let (previous_depth, previous) = split_quotes(previous);
            let depth = containers
                .iter()
                .filter(|container| matches!(container, Container::Quote))
                .count();
            if previous_depth >= depth && !previous.trim().is_empty() {
                return None;
            }
        }
        // 同じ引用の中をさかのぼり、字下げの無い行より先に箇条書きがあれば項目の続き
        let in_list = self.lines[..index]
            .iter()
            .rev()
            .map_while(|line| strip_containers(line, &containers))
            .filter(|content| !content.trim().is_empty())
            .find_map(|content| {
                if is_list_item(content.trim_start()) {
                    Some(true)
                } else {
                    (!content.starts_with(char::is_whitespace)).then_some(false)
                }
            })
            .unwrap_or(false);
        (!in_list).then_some(containers)
    }

    /// 引用の中の字下げコードブロックの終わりの位置を返す (末尾の空行は含めない)
    fn quoted_code_end(&self, index: usize, containers: &[Container]) -> usize {
        let mut end = index + 1;
        for (next, line) in self.lines.iter().enumerate().skip(index + 1) {
            match strip_containers(line, containers) {
                Some(content) if content.trim().is_empty() => {}
                Some(content) if is_code_indented(content) => end = next + 1,
                _ => break,
            }
        }
        end
    }

    /// 表の始まり (見出し行と区切り行) か
    fn is_table_start(&self, index: usize) -> bool {
        let (containers, header) = quote_containers(self.lines[index], self.in_list);
        header.contains('|')
            && self
                .lines
                .get(index + 1)
                .and_then(|next| strip_containers(next, &containers))
                .is_some_and(is_table_delimiter)
    }

    /// 表の終わりの位置を返す。表でなければ `None`
    fn table_end(&self, index: usize) -> Option<usize> {
        if !self.is_table_start(index) {
            return None;
        }
        // 引用の中の表は、同じ深さの引用の行が続くあいだ
        let (containers, _) = quote_containers(self.lines[index], self.in_list);
        let rows = self.lines[index + 2..]
            .iter()
            .map_while(|line| strip_containers(line, &containers))
            .take_while(|row| row.contains('|') && split_quotes(row).0 == 0)
            .count();
        Some(index + 2 + rows)
    }

    /// 表をセルごとに訳す並びにして加える
    fn push_table(&mut self, start: usize, end: usize) {
        let (containers, _) = quote_containers(self.lines[start], self.in_list);
        let mut parts = Vec::new();
        for index in start..end {
            if index > start {
                push_literal(&mut parts, "\n");
            }
            let line = self.lines[index];
            if index == start + 1 {
                push_literal(&mut parts, line);
                continue;
            }
            // 引用の記号はセルに含めずに残す
            let row = strip_containers(line, &containers).unwrap_or(line);
            push_literal(&mut parts, &line[..line.len() - row.len()]);
            for (number, cell) in split_cells(row).into_iter().enumerate() {
                if number > 0 {
                    push_literal(&mut parts, "|");
                }
                if cell.chars().any(char::is_alphanumeric) {
                    let lead = cell.len() - cell.trim_start().len();
                    let trail = cell.len() - cell.trim_end().len();
                    push_literal(&mut parts, &cell[..lead]);
                    parts.push(Part::Cell(self.segments.len()));
                    self.segments.push(cell.trim().to_owned());
                    push_literal(&mut parts, &cell[cell.len() - trail..]);
                } else {
                    push_literal(&mut parts, cell);
                }
            }
        }
        self.blocks.push(Block::Text(parts));
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 空行 (と末尾の改行) を除く
fn without_blank_lines(text: &str) -> String {
    text.split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 直前が文字列なら連結し、そうでなければ新しく加える
fn push_literal(parts: &mut Vec<Part>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Part::Literal(last)) = parts.last_mut() {
        last.push_str(text);
    } else {
        parts.push(Part::Literal(text.to_owned()));
    }
}

/// 字下げの幅 (タブは `CODE_INDENT` 幅とする)
fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|ch| ch.is_whitespace())
        .map(|ch| if ch == '\t' { CODE_INDENT } else { 1 })
        .sum()
}

/// コードブロックとみなす字下げか
fn is_code_indented(line: &str) -> bool {
    !line.trim().is_empty() && indent_width(line) >= CODE_INDENT
}

/// 箇条書きの行頭か (`-` `*` `+` または `1.` `1)` のあとに空白)
fn is_list_item(trimmed: &str) -> bool {
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('-' | '*' | '+') => chars.next().is_some_and(char::is_whitespace),
        Some(first) if first.is_ascii_digit() => {
            let rest = trimmed.trim_start_matches(|ch: char| ch.is_ascii_digit());
            let mut rest = rest.chars();
            matches!(rest.next(), Some('.' | ')')) && rest.next().is_some_and(char::is_whitespace)
        }
        _ => false,
    }
}

/// `#` の見出し行か
fn is_atx_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > MAX_BLOCK_INDENT {
        return false;
    }
    let hashes = trimmed.chars().take_while(|&ch| ch == '#').count();
    (1..=6).contains(&hashes)
        && trimmed[hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

/// 行頭の引用の記号 (`>` と直後の空白 1 つ) を除いた残りを返す。引用の行でなければ `None`
fn strip_quote_marker(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if indent_width(line) > MAX_BLOCK_INDENT {
        return None;
    }
    let rest = trimmed.strip_prefix('>')?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

/// 行頭の引用の記号をすべて除き、引用の深さと残りを返す
fn split_quotes(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while let Some(content) = strip_quote_marker(rest) {
        depth += 1;
        rest = content;
    }
    (depth, rest)
}

/// 行を囲む引用 (外側から順) と、記号を除いた残りを返す
///
/// `in_list` が真なら、項目の続きとして深く字下げした引用も認め、字下げを項目として加える。
/// 引用でない行は、空の並びと行そのものを返す
fn quote_containers(line: &str, in_list: bool) -> (Vec<Container>, &str) {
    let mut containers = Vec::new();
    let mut rest = line;
    let indent = indent_width(line);
    if in_list && indent > MAX_BLOCK_INDENT && line.trim_start().starts_with('>') {
        containers.push(Container::Item(indent));
        rest = line.trim_start();
    }
    let (depth, content) = split_quotes(rest);
    containers.extend(std::iter::repeat_n(Container::Quote, depth));
    (containers, content)
}

/// 行頭の箇条書きの記号を除いた残りと、本文を始める字下げの幅を返す
///
/// 箇条書きでないか、記号のあとの空白が `MAX_MARKER_PADDING` を超える場合は `None`
fn strip_list_marker(line: &str) -> Option<(&str, usize)> {
    let trimmed = line.trim_start();
    if !is_list_item(trimmed) {
        return None;
    }
    let after = &trimmed.trim_start_matches(|ch: char| ch.is_ascii_digit())[1..];
    let content = after.trim_start();
    if after.len() - content.len() > MAX_MARKER_PADDING {
        return None;
    }
    let width = indent_width(line) + trimmed.len() - content.len();
    Some((content, width))
}

/// 開始行と同じまとまりの中の行なら、引用の記号と字下げを除いた残りを返す
///
/// まとまりの外へ出る行は `None`。空行は箇条書きを終えないが、引用は終える
fn strip_containers<'a>(line: &'a str, containers: &[Container]) -> Option<&'a str> {
    containers
        .iter()
        .try_fold(line, |rest, container| match *container {
            Container::Quote => strip_quote_marker(rest),
            Container::Item(width) => {
                if rest.trim().is_empty() {
                    Some("")
                } else {
                    (indent_width(rest) >= width).then(|| strip_indent(rest, width))
                }
            }
        })
}

/// 先頭の空白を `width` の幅だけ除く
fn strip_indent(line: &str, width: usize) -> &str {
    let mut removed = 0;
    line.trim_start_matches(|ch: char| {
        let strip = removed < width && ch.is_whitespace();
        if strip {
            removed += if ch == '\t' { CODE_INDENT } else { 1 };
        }
        strip
    })
}

/// コードフェンスの開始行なら、その内容を返す
///
/// `in_list` が真なら、項目の続きとして深く字下げした引用も認める
fn fence_open(line: &str, in_list: bool) -> Option<Fence> {
    let (mut containers, mut rest) = quote_containers(line, in_list);
    loop {
        if let Some(content) = strip_quote_marker(rest) {
            containers.push(Container::Quote);
            rest = content;
        } else if let Some((content, width)) = strip_list_marker(rest) {
            containers.push(Container::Item(width));
            rest = content;
        } else {
            break;
        }
    }
    let trimmed = rest.trim_start();
    let byte = *trimmed.as_bytes().first()?;
    if byte != b'`' && byte != b'~' {
        return None;
    }
    let length = trimmed.bytes().take_while(|&b| b == byte).count();
    if length < MIN_FENCE {
        return None;
    }
    // 情報文字列にバッククォートを含む行は、インラインコードの行
    if byte == b'`' && trimmed[length..].contains('`') {
        return None;
    }
    Some(Fence {
        byte,
        length,
        containers,
    })
}

/// コードフェンスの終了行か (開始と同じ記号で、同じ長さ以上、ほかに文字が無い)
fn is_fence_close(line: &str, fence: &Fence) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= fence.length && trimmed.bytes().all(|b| b == fence.byte)
}

/// 訳さずに残す HTML ブロックの開始行か
///
/// `quoted` は引用の中の行かどうか
fn html_block_start(line: &str, quoted: bool) -> bool {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > MAX_BLOCK_INDENT || !trimmed.starts_with('<') {
        return false;
    }
    if trimmed.starts_with("<!") || trimmed.starts_with("<?") {
        return true;
    }
    let tag = trimmed[1..].strip_prefix('/').unwrap_or(&trimmed[1..]);
    let name: String = tag
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    let after = tag[name.len()..].chars().next();
    BLOCK_TAGS.contains(&name.as_str())
        && !(quoted && NON_INTERRUPTING_TAGS.contains(&name.as_str()))
        && after.is_none_or(|ch| ch.is_whitespace() || ch == '>' || ch == '/')
}

/// `VERBATIM_TAGS` の開始タグで始まる行か
fn is_verbatim_start(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    VERBATIM_TAGS.iter().any(|name| {
        lower
            .strip_prefix('<')
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|after| {
                after
                    .chars()
                    .next()
                    .is_none_or(|ch| ch.is_whitespace() || ch == '>')
            })
    })
}

/// `VERBATIM_TAGS` のいずれかの終了タグを含む行か
fn has_verbatim_end(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    VERBATIM_TAGS
        .iter()
        .any(|name| lower.contains(&format!("</{name}>")))
}

/// 参照リンクの定義行 (`[name]: url`) なら、小文字にした名前を返す
fn reference_definition_label(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > MAX_BLOCK_INDENT || trimmed.starts_with("[^") {
        return None;
    }
    let rest = trimmed.strip_prefix('[')?;
    let close = rest.find("]:")?;
    let label = rest[..close].trim();
    let target = rest[close + 2..].trim();
    (!label.is_empty() && !label.contains('[') && !target.is_empty()).then(|| label.to_lowercase())
}

/// 表の区切り行 (`|---|:-:|`) か
fn is_table_delimiter(line: &str) -> bool {
    if !line.contains('|') || !line.contains('-') {
        return false;
    }
    let cells: Vec<&str> = line
        .trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect();
    cells.iter().all(|cell| {
        let dashes = cell.trim_matches(':');
        !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
    })
}

/// 表の 1 行をセルに分ける (行頭・行末の `|` の外は空のセル)
///
/// `\|` とインラインコードの中の `|` では分けない
fn split_cells(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let runs = BacktickRuns::new(bytes);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'`' => {
                index = runs.code_span_end(index).unwrap_or_else(|| {
                    index + bytes[index..].iter().take_while(|&&b| b == b'`').count()
                });
            }
            b'|' => {
                cells.push(&line[start..index]);
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    cells.push(&line[start..]);
    cells
}

/// 表のセルに入れる訳文を整える (改行を空白にし、`|` を逃がす)
fn escape_cell(text: &str) -> String {
    text.replace('\n', " ")
        .replace("\\|", "|")
        .replace('|', "\\|")
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
