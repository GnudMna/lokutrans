//! 改行・段落・箇条書きを保つための入力の行構成
//!
//! 入力を行ごとに分け、行頭の字下げと箇条書き記号を残して本文だけを文に分割する
//! 訳文は同じ行構成へ戻すので、空行や行頭記号が翻訳で失われない

use crate::detect::{TranslationDirection, is_hangul};
use crate::engine::hyphen;
use crate::engine::pdf::{is_japanese_or_chinese, is_unspaced, joins_without_space};
use crate::sentence::{
    continues_after_quote, is_closer, is_digit, is_ender, join_directed_translations,
    split_sentences, starts_lowercase,
};

// ======================================================================
// 定数
// ======================================================================

/// 直後の空白が無くても箇条書きとみなす記号
const BULLETS: [char; 15] = [
    '・', '•', '◦', '‣', '●', '○', '■', '□', '◆', '◇', '▪', '▫', '►', '▶', '※',
];
/// 直後に空白があるときだけ行頭記号とみなす記号 (Markdown の箇条書き・見出し・引用)
const SPACED_MARKERS: [char; 5] = ['-', '*', '+', '#', '>'];
/// 番号のあとに続く区切り (ピリオドは `3.14` のような小数と区別する)
const NUMBER_DELIMITERS: [char; 4] = ['.', ')', '．', '）'];
/// 行末がこれなら次の行へ文が続いているとみなす
const CONTINUATION_ENDERS: [char; 3] = ['、', ',', '，'];
/// 箇条書きの直後に置くタスクの印 (GitHub 形式の `[ ]` `[x]`)
const TASK_MARKERS: [&str; 3] = ["[ ]", "[x]", "[X]"];
/// 番号として認める最大桁数
const MAX_NUMBER_DIGITS: usize = 3;
/// 行末にあれば改行を指定する空白 (Markdown の強制改行)
const HARD_BREAK: &str = "  ";
/// 行末にあれば単語が次の行へ続くとみなすハイフン (ソフトハイフンを含む)
const LINE_END_HYPHENS: [char; 3] = ['-', '\u{2010}', '\u{ad}'];
/// 折り返し幅とみなす行幅の下限 (半角を 1 とした桁数)
///
/// 見出しのような短い行が並ぶだけの入力を、折り返しとして結合しない
const MIN_WRAP_WIDTH: usize = 40;
/// 同じ段落で最も長い行に対し、折り返しで満ちた行とみなす幅の割合 (%)
const FULL_LINE_PERCENT: usize = 80;

// ======================================================================
// 型
// ======================================================================

/// 入力全体の行構成
///
/// 訳す文を順に持ち、訳文を同じ行構成へ戻す
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLayout {
    /// 論理行 (折り返しで続く行は 1 行にまとめる)
    lines: Vec<LayoutLine>,
    /// 出力で使う改行 (入力に `\r\n` があれば `\r\n`)
    newline: &'static str,
}

/// 1 論理行
#[derive(Debug, Clone, PartialEq, Eq)]
struct LayoutLine {
    /// 訳さずに残す行頭 (字下げと行頭記号)。訳す文が無い行は行全体
    prefix: String,
    /// 訳す文。空行や記号だけの行は空
    sentences: Vec<String>,
    /// 訳文の後ろに戻す行末 (強制改行の空白)。無ければ空
    suffix: &'static str,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl TextLayout {
    /// 入力を行構成に分解する
    ///
    /// 先頭と末尾の空行は落とし、途中の空行はそのまま残す
    /// 引用の最初の行にある注記の指定 (`> [!NOTE]` や `> [!info]- 題名`) は訳さずに残し、題名だけを訳す
    /// 文が行をまたいで折り返されているときは 1 行にまとめる
    /// 引用の中では、同じ深さの引用の行が続くときに、次の行の記号を除いて同じ規則で調べる
    /// 折り返しとみなすのは次のいずれか
    /// * 行末が読点・カンマ
    /// * 文末記号で終わらない行に、小文字始まりの行が続く
    /// * 文末記号で終わらず、段落の最長行に近い幅まで満ちた行に次の行が続く (PDF のコピーなど)
    /// * 同じ幅まで満ちた行が閉じ記号で終わり、字下げのない次の行が `と` などで始まる
    ///
    /// 行末の単語区切りのハイフン (`trans-` / `lation`) は取り除いてつなぐ
    /// 行末に空白が 2 つ以上あり次の行が続くときは、結合せず、行末の空白 2 つを訳文に残す
    ///
    /// # Arguments
    /// * `text` - 翻訳する入力
    ///
    /// # Returns
    /// * `TextLayout` - 行構成
    #[must_use]
    pub fn parse(text: &str) -> Self {
        Self::parse_inner(text, true)
    }

    /// 入力を行構成に分解し、論理行の本文を文に分けずに 1 つの単位として持つ
    ///
    /// 行・空行・行頭記号・折り返しの扱いは `parse` と同じ。文脈ごと訳せる LLM (Hy-MT3) 向け
    ///
    /// # Arguments
    /// * `text` - 翻訳する入力
    ///
    /// # Returns
    /// * `TextLayout` - 行構成。各行の訳す単位は 1 つ
    #[must_use]
    pub fn parse_lines(text: &str) -> Self {
        Self::parse_inner(text, false)
    }

    /// 行構成に分解する。`split` が `true` なら論理行の本文を文に分ける
    fn parse_inner(text: &str, split: bool) -> Self {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let raw: Vec<&str> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).trim_end())
            .collect();
        let first = raw.iter().position(|line| !line.is_empty());
        let last = raw.iter().rposition(|line| !line.is_empty());
        let (Some(first), Some(last)) = (first, last) else {
            return Self {
                lines: Vec::new(),
                newline,
            };
        };

        let block_widths = block_max_widths(&raw);
        // `raw` は行末の空白を落としているので、強制改行は元の行で調べる
        let mut hard_breaks: Vec<bool> = text
            .split('\n')
            .map(|line| {
                line.strip_suffix('\r')
                    .unwrap_or(line)
                    .ends_with(HARD_BREAK)
            })
            .collect();
        for (at, hard) in hard_breaks.iter_mut().enumerate() {
            *hard &= !raw[at].is_empty() && raw.get(at + 1).is_some_and(|next| !next.is_empty());
        }
        let mut lines = Vec::new();
        let mut index = first;
        while index <= last {
            let callout = callout_prefix_len(&raw, index);
            let (prefix, mut content) = callout.map_or_else(
                || split_prefix(raw[index]),
                |len| (&raw[index][..len], raw[index][len..].to_owned()),
            );
            let mut last_physical = index;
            index += 1;
            if has_translatable_text(&content) {
                // 注記の題名は 1 行で終わるので、次の行をつながない
                // 引用の中の見出しは 1 行で終わるので、次の引用の行をつながない
                let quote_depth = if prefix.trim_start().starts_with('>') && !prefix.contains('#') {
                    split_quotes(prefix).0
                } else {
                    0
                };
                while callout.is_none()
                    && index <= last
                    && !hard_breaks[last_physical]
                    && callout_prefix_len(&raw, index).is_none()
                {
                    let next = unquoted_continuation(&content, raw[index], quote_depth);
                    if !continues_on_next_line(
                        &content,
                        next,
                        line_fill(raw[last_physical], block_widths[last_physical]),
                    ) {
                        break;
                    }
                    append_wrapped(&mut content, next.trim_start());
                    last_physical = index;
                    index += 1;
                }
                let sentences = if split {
                    split_sentences(&content)
                        .into_iter()
                        .map(str::to_owned)
                        .collect()
                } else {
                    vec![content]
                };
                lines.push(LayoutLine {
                    prefix: prefix.to_owned(),
                    sentences,
                    suffix: if hard_breaks[last_physical] {
                        HARD_BREAK
                    } else {
                        ""
                    },
                });
            } else {
                // 空行や `---` のような記号だけの行は訳さずに残す
                lines.push(LayoutLine {
                    prefix: format!("{prefix}{content}"),
                    sentences: Vec::new(),
                    suffix: if hard_breaks[last_physical] {
                        HARD_BREAK
                    } else {
                        ""
                    },
                });
            }
        }
        Self { lines, newline }
    }

    /// 訳す文を出現順に返す
    ///
    /// # Arguments
    /// * `self` - 行構成
    ///
    /// # Returns
    /// * `Vec<&str>` - 全行の文 (訳す文が無ければ空)
    #[must_use]
    pub fn sentences(&self) -> Vec<&str> {
        self.lines
            .iter()
            .flat_map(|line| line.sentences.iter().map(String::as_str))
            .collect()
    }

    /// 文ごとの訳を行構成へ戻して 1 つの文字列にする
    ///
    /// 同じ行の文は方向に応じた区切りでつなぎ、行頭の字下げと記号はそのまま残す
    /// `parts` が文より少ないときは足りない文を空として扱う
    ///
    /// # Arguments
    /// * `self` - 行構成
    /// * `direction` - 翻訳方向
    /// * `parts` - `sentences` と同じ順の訳
    ///
    /// # Returns
    /// * `String` - 改行を保った訳文
    #[cfg(test)]
    #[must_use]
    pub(crate) fn render(&self, direction: TranslationDirection, parts: &[String]) -> String {
        self.render_directed(&vec![direction; parts.len()], parts)
    }

    /// 文ごとに方向が違う訳を行構成へ戻して 1 つの文字列にする
    ///
    /// 同じ行の文は前後の方向に応じた区切りでつなぐ。そのほかは `render` と同じ
    ///
    /// # Arguments
    /// * `self` - 行構成
    /// * `directions` - `sentences` と同じ順の翻訳方向
    /// * `parts` - `sentences` と同じ順の訳
    ///
    /// # Returns
    /// * `String` - 改行を保った訳文
    #[must_use]
    pub fn render_directed(&self, directions: &[TranslationDirection], parts: &[String]) -> String {
        let mut remaining = parts;
        let mut remaining_directions = directions;
        let rendered: Vec<String> = self
            .lines
            .iter()
            .map(|line| {
                let take = line.sentences.len().min(remaining.len());
                let (mine, rest) = remaining.split_at(take);
                remaining = rest;
                let take_directions = take.min(remaining_directions.len());
                let (mine_directions, rest_directions) =
                    remaining_directions.split_at(take_directions);
                remaining_directions = rest_directions;
                if line.sentences.is_empty() {
                    format!("{}{}", line.prefix, line.suffix)
                } else {
                    format!(
                        "{}{}{}",
                        line.prefix,
                        join_directed_translations(mine_directions, mine),
                        line.suffix
                    )
                }
            })
            .collect();
        rendered.join(self.newline)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 行を、訳さない行頭 (字下げと行頭記号) と本文に分ける
///
/// # Arguments
/// * `line` - 末尾の空白を落とした 1 行
///
/// # Returns
/// * `(&str, String)` - 行頭と本文
fn split_prefix(line: &str) -> (&str, String) {
    let indent = line.len() - line.trim_start().len();
    let marker = list_marker_len(&line[indent..]).unwrap_or(0);
    let body_start = indent + marker;
    let spaces = line[body_start..].len() - line[body_start..].trim_start().len();
    let mut split = body_start + spaces;
    if marker > 0 {
        // 引用の中の記号 (入れ子の引用・箇条書き・見出し) と、後ろに引用が続く記号は、すべて行頭に含める
        let mut quoted = line[indent..].starts_with('>');
        while (quoted || line[split..].starts_with('>'))
            && let Some(len) = list_marker_len(&line[split..])
        {
            quoted |= line[split..].starts_with('>');
            split += len;
            split += line[split..].len() - line[split..].trim_start().len();
        }
        split += task_marker_len(&line[split..]);
    }
    (&line[..split], line[split..].to_owned())
}

/// 注記の指定がある行なら、題名の手前までのバイト長を返す
///
/// 引用の最初の行にあるときに限る (GitHub のアラートと Obsidian のコールアウト)
///
/// # Arguments
/// * `raw` - 末尾の空白を落とした全行
/// * `index` - 調べる行の位置
///
/// # Returns
/// * `Option<usize>` - 引用の記号・指定・後ろの空白のバイト長。指定の行でなければ `None`
fn callout_prefix_len(raw: &[&str], index: usize) -> Option<usize> {
    let line = raw[index];
    let (depth, content) = split_quotes(line);
    if depth == 0 {
        return None;
    }
    let kind = content.strip_prefix("[!")?;
    let close = kind.find(']')?;
    let name = &kind[..close];
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return None;
    }
    let after = &kind[close + 1..];
    // `+` `-` は折りたたみの指定
    let after = after.strip_prefix(['+', '-']).unwrap_or(after);
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    if continues_quote(raw, index, depth) {
        return None;
    }
    Some(line.len() - after.trim_start().len())
}

/// 深さ `depth` の引用が、前の行から続いているか
///
/// 引用の記号が無い (浅い) 行も、段落の続き (遅延継続行) なら引用を終えない
///
/// # Arguments
/// * `raw` - 末尾の空白を落とした全行
/// * `index` - 調べる行の位置
/// * `depth` - 調べる行の引用の深さ
///
/// # Returns
/// * `bool` - 続いていれば `true`
fn continues_quote(raw: &[&str], index: usize, depth: usize) -> bool {
    for (at, line) in raw[..index].iter().enumerate().rev() {
        let (previous_depth, content) = split_quotes(line);
        if previous_depth >= depth {
            // 段落でない引用の行のあとには、遅延継続行を続けられない
            return at + 1 == index || !ends_paragraph(content);
        }
        if ends_paragraph(content) || list_marker_len(content).is_some() {
            return false;
        }
    }
    false
}

/// 段落の続きにならない行 (空行・見出し・水平線・コードフェンス) か
///
/// `content` は引用の記号と行頭の空白を除いた行
fn ends_paragraph(content: &str) -> bool {
    let heading = content.starts_with('#') && list_marker_len(content).is_some();
    let fence = content.starts_with("```") || content.starts_with("~~~");
    let rule = ['-', '*', '_'].into_iter().any(|mark| {
        content.chars().filter(|&ch| ch == mark).count() >= 3
            && content.chars().all(|ch| ch == mark || ch.is_whitespace())
    });
    content.is_empty() || heading || fence || rule
}

/// 行頭の引用の記号を数え、記号と空白を除いた残りを返す
fn split_quotes(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line.trim_start();
    while let Some(content) = rest.strip_prefix('>') {
        depth += 1;
        rest = content.trim_start();
    }
    (depth, rest)
}

/// 引用の本文の続きを調べる行を返す
///
/// 深さ `depth` の引用の中で、次の行も同じ深さの引用なら、記号を除いた残りを返す
/// 見出し・水平線・コードフェンス・表の行は折り返しでつながないので、そのまま (記号を含めて) 返す
///
/// # Arguments
/// * `current` - ここまでの本文
/// * `next` - 次の行
/// * `depth` - `current` の行の引用の深さ。引用でなければ 0
///
/// # Returns
/// * `&str` - 続きを調べる行
fn unquoted_continuation<'a>(current: &str, next: &'a str, depth: usize) -> &'a str {
    let (next_depth, content) = split_quotes(next);
    let standalone = |line: &str| ends_paragraph(line) || line.starts_with('|');
    // 行末の `\` は Markdown の強制改行
    if depth == 0
        || next_depth != depth
        || current.ends_with('\\')
        || standalone(current)
        || standalone(content)
    {
        next
    } else {
        content
    }
}

/// 箇条書きの直後にあるタスクの印と、続く空白のバイト長を返す
///
/// # Arguments
/// * `text` - 行頭記号とその後ろの空白を除いた本文
///
/// # Returns
/// * `usize` - `[ ] ` のバイト長。タスクの印が無ければ 0
fn task_marker_len(text: &str) -> usize {
    let Some(rest) = TASK_MARKERS
        .iter()
        .find_map(|marker| text.strip_prefix(marker))
    else {
        return 0;
    };
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return 0;
    }
    let spaces = rest.len() - rest.trim_start().len();
    TASK_MARKERS[0].len() + spaces
}

/// 行頭記号のバイト長を返す
///
/// # Arguments
/// * `text` - 字下げを除いた行
///
/// # Returns
/// * `Option<usize>` - 記号のバイト長。記号が無ければ `None`
fn list_marker_len(text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    if BULLETS.contains(&first) {
        return Some(first.len_utf8());
    }
    if SPACED_MARKERS.contains(&first) {
        // `##` のような同じ記号の連続も 1 つの記号とする
        let run = text.chars().take_while(|&ch| ch == first).count();
        let len = run * first.len_utf8();
        return text[len..].starts_with(char::is_whitespace).then_some(len);
    }
    if ('\u{2460}'..='\u{2473}').contains(&first) {
        // ① 〜 ⑳
        return Some(first.len_utf8());
    }
    numbered_marker_len(text)
}

/// `1.` `1)` `１．` `(1)` `（1）` のような番号のバイト長を返す
///
/// # Arguments
/// * `text` - 字下げを除いた行
///
/// # Returns
/// * `Option<usize>` - 番号のバイト長。番号でなければ `None`
fn numbered_marker_len(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    let opened = chars.next_if(|&(_, ch)| ch == '(' || ch == '（').is_some();
    let mut digits = 0_usize;
    while chars.next_if(|&(_, ch)| is_digit(ch)).is_some() {
        digits += 1;
    }
    if digits == 0 || digits > MAX_NUMBER_DIGITS {
        return None;
    }
    let (at, delimiter) = chars.next()?;
    let end = at + delimiter.len_utf8();
    let after = &text[end..];
    let valid = if opened {
        delimiter == ')' || delimiter == '）'
    } else {
        match delimiter {
            '.' => after.is_empty() || after.starts_with(char::is_whitespace),
            '．' => !after.starts_with(is_digit),
            _ => NUMBER_DELIMITERS.contains(&delimiter),
        }
    };
    valid.then_some(end)
}

/// 文字や数字を含み、訳す意味がある本文か
fn has_translatable_text(content: &str) -> bool {
    content.chars().any(char::is_alphanumeric)
}

/// `current` の文が次の行へ折り返して続いているか
///
/// 空行・行頭記号のある行・記号だけの行へは続けない
///
/// # Arguments
/// * `current` - ここまでの本文
/// * `next` - 次の行
/// * `current_is_full` - `current` の最後の行が、段落の折り返し幅まで満ちているか
///
/// # Returns
/// * `bool` - 続いていれば `true`
fn continues_on_next_line(current: &str, next: &str, current_is_full: bool) -> bool {
    let indented = next.starts_with(char::is_whitespace);
    let next = next.trim_start();
    if !has_translatable_text(next) || list_marker_len(next).is_some() {
        return false;
    }
    let Some(last) = current.chars().next_back() else {
        return false;
    };
    if CONTINUATION_ENDERS.contains(&last) {
        return true;
    }
    // `「…。」` のあとに `と` などが続く行は、文末記号があっても文の途中
    // 字下げされた行は新しい段落とみなす
    let quoted = !indented && is_closer(last) && continues_after_quote(next);
    if (ends_sentence(current) && !quoted) || last == ':' || last == '：' {
        return false;
    }
    current_is_full || next.starts_with(starts_lowercase)
}

/// 本文が文末記号 (後ろの閉じ括弧や引用符は除く) で終わっているか
fn ends_sentence(content: &str) -> bool {
    content
        .chars()
        .rev()
        .find(|&ch| !is_closer(ch))
        .is_some_and(is_ender)
}

/// 表示幅を半角 1・全角 2 として数えた桁数
///
/// 半角カナや、ラテン文字・キリル文字なども半角として数える。字下げと前後の空白は含めない
fn display_width(line: &str) -> usize {
    line.trim()
        .chars()
        .map(|ch| if is_half_width(ch) { 1 } else { 2 })
        .sum()
}

/// 表示幅が半角の文字か
fn is_half_width(ch: char) -> bool {
    // U+1100 より前はラテン・ギリシャ・キリル・アラビア・タイ文字などで、全角の文字は無い
    ch < '\u{1100}'
        // 引用符とダッシュ
        || matches!(ch, '\u{2010}'..='\u{201f}' | '\u{ff61}'..='\u{ff9f}')
        // U+1100 以降にあるラテン文字の拡張 (ベトナム語など)。U+2E80〜U+A4CF は東アジアの全角の文字
        || (ch.is_alphabetic()
            && !matches!(ch, '\u{2e80}'..='\u{a4cf}')
            && !is_japanese_or_chinese(ch)
            && !is_hangul(ch))
}

/// 各行が属する段落 (空行で区切られた連続行) の最大行幅を返す
///
/// 空行の要素は 0 とする
fn block_max_widths(raw: &[&str]) -> Vec<usize> {
    let mut widths = vec![0; raw.len()];
    let mut start = 0;
    while start < raw.len() {
        if raw[start].is_empty() {
            start += 1;
            continue;
        }
        let end = raw[start..]
            .iter()
            .position(|line| line.is_empty())
            .map_or(raw.len(), |offset| start + offset);
        let max = raw[start..end]
            .iter()
            .map(|line| display_width(line))
            .max()
            .unwrap_or(0);
        widths[start..end].fill(max);
        start = end;
    }
    widths
}

/// 行が段落の折り返し幅まで満ちているか
///
/// # Arguments
/// * `line` - 判定する行
/// * `block_max` - その行が属する段落の最大行幅
///
/// # Returns
/// * `bool` - 折り返しで満ちた行なら `true`
fn line_fill(line: &str, block_max: usize) -> bool {
    block_max >= MIN_WRAP_WIDTH && display_width(line) * 100 >= block_max * FULL_LINE_PERCENT
}

/// 折り返された次の行を本文へつなぐ
///
/// 行末が単語区切りのハイフンなら、次の行がラテン文字の小文字始まりで複合語でないときはハイフンを取り除き、
/// それ以外はハイフンを残して空白なしでつなぐ
/// それ以外の境目は空白でつなぎ、語を空白で区切らない文字 (日本語・中国語・タイ語など) が
/// 絡む境目は詰める
fn append_wrapped(content: &mut String, next: &str) {
    if let Some(hyphen) = content.chars().next_back()
        && LINE_END_HYPHENS.contains(&hyphen)
        && content[..content.len() - hyphen.len_utf8()]
            .chars()
            .next_back()
            .is_some_and(is_spaced_letter)
        && next.starts_with(is_spaced_letter)
    {
        let before = &content[..content.len() - hyphen.len_utf8()];
        let drop_hyphen = hyphen == '\u{ad}'
            || (next.starts_with(is_latin_lowercase) && hyphen::should_remove(before, next));
        if drop_hyphen {
            content.truncate(content.len() - hyphen.len_utf8());
        }
        content.push_str(next);
        return;
    }
    if !joins_without_space(content, next) {
        content.push(' ');
    }
    content.push_str(next);
}

/// ラテン文字の小文字か
///
/// キリル文字などは、行末のハイフンが複合語の一部 (`по-русски`) のことがあるので対象にしない
fn is_latin_lowercase(ch: char) -> bool {
    ch.is_lowercase() && matches!(ch, '\0'..='\u{024f}' | '\u{1e00}'..='\u{1eff}')
}

/// 語を空白で区切る言語の文字か (行末のハイフンで分けられる)
fn is_spaced_letter(ch: char) -> bool {
    ch.is_alphabetic() && !is_unspaced(ch)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 閉じ括弧で折り返し、次の行が引用を受ける語なら 1 文につなぐこと
    #[test]
    fn joins_quotative_wrapped_after_closer() {
        let first = "会議が終わったあとで部長は「今日はもう帰ってよい。」";
        let layout = TextLayout::parse(&format!("{first}\nと静かに言った。"));
        assert_eq!(layout.sentences(), vec![format!("{first}と静かに言った。")]);
        // 折り返し幅に満たない行、引用を受けない語で始まる行、字下げされた行はつながない
        for text in [
            "「はい。」\nところで、次の件です。".to_owned(),
            format!("{first}\n続けて資料を配った。"),
            format!("{first}\n　ところが、次の日は違った。"),
        ] {
            assert_eq!(TextLayout::parse(&text).sentences().len(), 2, "{text}");
        }
    }

    /// 引用の中の箇条書き・見出し・タスクの記号は訳さずに残すこと
    #[test]
    fn keeps_markers_inside_quotes() {
        for (text, sentence) in [
            ("> - item", "item"),
            ("> > 1. item", "item"),
            ("> ## Title", "Title"),
            ("> - [ ] task", "task"),
            ("- > quoted", "quoted"),
        ] {
            let layout = TextLayout::parse(text);
            assert_eq!(layout.sentences(), [sentence], "{text}");
            let expected = text.replace(sentence, &format!("<{sentence}>"));
            assert_eq!(
                layout.render(TranslationDirection::EnJa, &fake_translate(&layout)),
                expected
            );
        }
        // 見出しには次の行をつながず、箇条書きの項目には続きの行をつなぐ
        assert_eq!(
            TextLayout::parse("> # Title\n> in lower case").sentences(),
            ["Title", "in lower case"]
        );
        assert_eq!(
            TextLayout::parse("> - this item is\n>   wrapped here.").sentences(),
            ["this item is wrapped here."]
        );
    }

    /// タグ付きの訳を返す (行構成の戻し方だけを見る)
    fn fake_translate(layout: &TextLayout) -> Vec<String> {
        layout
            .sentences()
            .iter()
            .map(|sentence| format!("<{sentence}>"))
            .collect()
    }

    fn roundtrip(text: &str, direction: TranslationDirection) -> String {
        let layout = TextLayout::parse(text);
        layout.render(direction, &fake_translate(&layout))
    }

    /// 引用の中で折り返された文は、引用の記号を除いて 1 文につなぐこと
    #[test]
    fn joins_wrapped_lines_in_quotes() {
        for (text, expected) in [
            (
                "> This sentence is wrapped\n> in a quote.",
                "This sentence is wrapped in a quote.",
            ),
            (
                "> > First part,\n> > second part.",
                "First part, second part.",
            ),
            (
                "> これは長い文で、\n> 次の行へ続く。",
                "これは長い文で、次の行へ続く。",
            ),
            (
                "> This sentence is wrapped\nwithout a marker.",
                "This sentence is wrapped without a marker.",
            ),
        ] {
            assert_eq!(TextLayout::parse(text).sentences(), [expected], "{text}");
        }
        assert_eq!(
            roundtrip("> wrapped\n> in a quote.", TranslationDirection::EnJa),
            "> <wrapped in a quote.>"
        );
    }

    /// 引用の中でも、別のまとまりになる行はつながないこと
    #[test]
    fn keeps_separate_lines_in_quotes() {
        for text in [
            "> First.\n> second.",
            "> outer,\n> > inner",
            "> - item,\n> - next",
            "> ## Title\n> body",
            "> intro,\n> ## Title",
            "> | a | b,\n> | c | d",
            "> line,\\\n> next",
            "> line,\n>\n> next",
        ] {
            assert_eq!(TextLayout::parse(text).sentences().len(), 2, "{text}");
        }
    }

    /// 行ごとの解析では、論理行の本文を文に分けず 1 つにすること
    ///
    /// 空行・行頭記号・折り返しの結合は文ごとの解析と同じ
    #[test]
    fn parse_lines_keeps_each_line_whole() {
        let text =
            "- First sentence. Second one.\n\nWrapped line that goes on,\nand continues here.";
        let lines = TextLayout::parse_lines(text);
        assert_eq!(
            lines.sentences(),
            vec![
                "First sentence. Second one.",
                "Wrapped line that goes on, and continues here."
            ]
        );
        assert_eq!(TextLayout::parse(text).sentences().len(), 3);
        let parts = vec!["一。二。".to_owned(), "続く行。".to_owned()];
        assert_eq!(
            lines.render(TranslationDirection::EnJa, &parts),
            "- 一。二。\n\n続く行。"
        );
    }

    /// 改行と空行を訳文に残すこと
    #[test]
    fn keeps_line_breaks_and_blank_lines() {
        let text = "First line.\nSecond line.\n\nNew paragraph.";
        assert_eq!(
            roundtrip(text, TranslationDirection::EnJa),
            "<First line.>\n<Second line.>\n\n<New paragraph.>"
        );
    }

    /// 1 行に複数文があれば方向に応じた区切りでつなぐこと
    #[test]
    fn joins_sentences_within_a_line_by_direction() {
        assert_eq!(
            roundtrip("猫です。犬です。\n鳥です。", TranslationDirection::JaEn),
            "<猫です。> <犬です。>\n<鳥です。>"
        );
        assert_eq!(
            roundtrip("A cat. A dog.\nA bird.", TranslationDirection::EnJa),
            "<A cat.><A dog.>\n<A bird.>"
        );
    }

    /// 箇条書きの記号と字下げを訳さずに残すこと
    #[test]
    fn keeps_bullets_and_indentation() {
        let text = "Steps:\n- Open the app\n  * Click here\n・項目です\n• Item";
        assert_eq!(
            roundtrip(text, TranslationDirection::EnJa),
            "<Steps:>\n- <Open the app>\n  * <Click here>\n・<項目です>\n• <Item>"
        );
    }

    /// 番号付きの行頭を訳さずに残すこと
    #[test]
    fn keeps_numbered_markers() {
        let text = "1. First\n2) Second\n１．三番目\n(4) Fourth\n（5）五番目\n⑥六番目";
        assert_eq!(
            roundtrip(text, TranslationDirection::EnJa),
            "1. <First>\n2) <Second>\n１．<三番目>\n(4) <Fourth>\n（5）<五番目>\n⑥<六番目>"
        );
    }

    /// 小数・数の列挙・記号だけの行は行頭記号とみなさないこと
    #[test]
    fn does_not_treat_decimals_or_rules_as_markers() {
        assert_eq!(
            roundtrip("3.14 is pi.\n---\n-5 degrees.", TranslationDirection::EnJa),
            "<3.14 is pi.>\n---\n<-5 degrees.>"
        );
        // `2、3日` や全角の小数は番号にしない
        assert_eq!(
            roundtrip("2、3日後。", TranslationDirection::JaEn),
            "<2、3日後。>"
        );
        assert_eq!(list_marker_len("１．５倍"), None);
    }

    /// 箇条書きのタスクの印 (`[ ]` `[x]`) を訳さずに残すこと
    #[test]
    fn keeps_task_markers() {
        assert_eq!(
            roundtrip(
                "- [ ] Open it
  * [x] Done
1. [X] Third",
                TranslationDirection::EnJa
            ),
            "- [ ] <Open it>
  * [x] <Done>
1. [X] <Third>"
        );
        // 箇条書きでない行や、印に続く文字がある `[x]y` は本文として訳す
        assert_eq!(
            roundtrip(
                "[ ] Plain
- [x]y",
                TranslationDirection::EnJa
            ),
            "<[ ] Plain>
- <[x]y>"
        );
    }

    /// Markdown の見出しと引用の記号を残すこと
    #[test]
    fn keeps_markdown_heading_and_quote() {
        assert_eq!(
            roundtrip("## Title\n> Quoted text.", TranslationDirection::EnJa),
            "## <Title>\n> <Quoted text.>"
        );
    }

    /// 引用の最初の行の注記の指定を訳さずに残し、題名と本文を訳すこと
    #[test]
    fn keeps_callout_markers() {
        for marker in [
            "> [!NOTE]",
            ">[!tip]",
            "> > [!WARNING]",
            "  > [!Caution]",
            "> [!info]-",
            "> [!my_type]+",
        ] {
            // 本文の引用は、指定の行と同じ深さにする
            let quote = if marker.starts_with("> >") {
                "> > "
            } else {
                "> "
            };
            let text = format!("Intro\n{marker}\n{quote}body.");
            assert_eq!(
                TextLayout::parse(&text).sentences(),
                vec!["Intro", "body."],
                "{marker}"
            );
            assert_eq!(
                roundtrip(&text, TranslationDirection::EnJa),
                format!("<Intro>\n{marker}\n{quote}<body.>")
            );
        }
        // 題名は指定と分けて訳し、次の行とつながない
        assert_eq!(
            roundtrip(
                "> [!faq]- what is it,\nlazy line",
                TranslationDirection::EnJa
            ),
            "> [!faq]- <what is it,>\n<lazy line>"
        );
    }

    /// 注記にならない位置や形の指定は、本文として訳すこと
    #[test]
    fn translates_lines_that_are_not_callout_markers() {
        for (text, sentence) in [
            ("[!NOTE]", "[!NOTE]"),
            ("> [!two words]", "[!two words]"),
            (
                "> [!note](https://example.com)",
                "[!note](https://example.com)",
            ),
        ] {
            assert_eq!(
                TextLayout::parse(text).sentences(),
                vec![sentence],
                "{text}"
            );
        }
        // 引用の途中の行は指定とみなさない (遅延継続行を挟んでも同じ)
        for text in ["> Para.\n> [!NOTE]", "> Para.\nlazy.\n> [!NOTE]"] {
            let layout = TextLayout::parse(text);
            assert_eq!(layout.sentences().last(), Some(&"[!NOTE]"), "{text}");
        }
        // 空行・箇条書き・水平線などで引用が終わったあとは指定とみなす
        for text in [
            "> Para.\n---\n> [!NOTE]",
            "> Para.\n___\n> [!NOTE]",
            "> Para.\n```\n> [!NOTE]",
            "> Para.\n~~~\n> [!NOTE]",
            "> ---\nPlain.\n> [!NOTE]",
            "> Para.\n\n> [!NOTE]",
            "> Para.\n>\nPlain.\n> [!NOTE]",
            "> Para.\n- item\n> [!NOTE]",
        ] {
            let layout = TextLayout::parse(text);
            assert!(!layout.sentences().contains(&"[!NOTE]"), "{text}");
        }
    }

    /// 英文の折り返しは 1 文にまとめること
    #[test]
    fn joins_wrapped_english_lines() {
        let text = "This sentence is wrapped\nacross two lines.\nNext line.";
        let layout = TextLayout::parse(text);
        assert_eq!(
            layout.sentences(),
            vec!["This sentence is wrapped across two lines.", "Next line."]
        );
        assert_eq!(
            roundtrip(text, TranslationDirection::EnJa),
            "<This sentence is wrapped across two lines.>\n<Next line.>"
        );
    }

    /// 読点で終わる行は次の行へ続けること
    #[test]
    fn joins_lines_ending_with_comma() {
        let layout = TextLayout::parse("これは長い文で、\n次の行へ続く。");
        assert_eq!(layout.sentences(), vec!["これは長い文で、次の行へ続く。"]);
        let layout = TextLayout::parse("Hello,\nWorld.");
        assert_eq!(layout.sentences(), vec!["Hello, World."]);
    }

    /// 読点なしで折り返された日本語の行を 1 文にまとめること
    ///
    /// PDF のコピーのように、行が折り返し幅まで満ちていて文末記号が無い場合が対象
    #[test]
    fn joins_japanese_lines_wrapped_without_comma() {
        let text = "吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬ何でも薄暗い\nじめじめした所でニャーニャー泣いていた事だけは記憶している。\n次の段落。";
        let layout = TextLayout::parse(text);
        assert_eq!(
            layout.sentences(),
            vec![
                "吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬ何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。",
                "次の段落。"
            ]
        );
    }

    /// 大文字始まりでも、折り返し幅まで満ちた行は次の行へ続けること
    #[test]
    fn joins_full_lines_even_when_next_starts_uppercase() {
        let text = "Translation memory systems store previously translated segments for\nJapanese and English documents. They reuse the matches.";
        let layout = TextLayout::parse(text);
        assert_eq!(
            layout.sentences(),
            vec![
                "Translation memory systems store previously translated segments for Japanese and English documents.",
                "They reuse the matches."
            ]
        );
    }

    /// 文末記号で終わる行と、折り返し幅に満たない行は結合しないこと
    ///
    /// 文末記号のあとに閉じ括弧が付く行も文末として扱う
    #[test]
    fn does_not_join_ended_or_short_lines() {
        let ended = "吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬと彼は言った。」\n次の段落です。";
        assert_eq!(TextLayout::parse(ended).sentences().len(), 2);
        // 短い見出しは次の行へ続けない
        let heading =
            "はじめに\n吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬ何でも薄暗い所";
        assert_eq!(TextLayout::parse(heading).sentences().len(), 2);
        // 折り返しの最終行は満ちていないので、続く行へつながない
        let ragged = "吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬ何でも薄暗い\n第二章\n続きの本文です。";
        assert_eq!(TextLayout::parse(ragged).sentences().len(), 2);
    }

    /// 行末の単語区切りのハイフンを取り除いてつなぐこと
    ///
    /// 次の行が大文字始まりのときはハイフンを残し、空白は入れない
    #[test]
    fn joins_hyphenated_line_breaks() {
        let layout = TextLayout::parse("Machine trans-\nlation is useful.");
        assert_eq!(layout.sentences(), vec!["Machine translation is useful."]);
        let layout = TextLayout::parse("Machine trans\u{ad}\nlation is useful.");
        assert_eq!(layout.sentences(), vec!["Machine translation is useful."]);
        let mut content = "Anglo-".to_owned();
        append_wrapped(&mut content, "Saxon history.");
        assert_eq!(content, "Anglo-Saxon history.");
        // 複合語のハイフンは残す
        let layout = TextLayout::parse("A well-\nknown method and a state-of-the-\nart model.");
        assert_eq!(
            layout.sentences(),
            vec!["A well-known method and a state-of-the-art model."]
        );
        // 前が英字でないハイフンは通常どおり空白でつなぐ
        let mut content = "range 1 -".to_owned();
        append_wrapped(&mut content, "3 items");
        assert_eq!(content, "range 1 - 3 items");
    }

    /// ASCII 以外の文字や引用符が境目でも、単語を空白で区切ってつなぐこと
    #[test]
    fn keeps_word_space_at_non_ascii_boundaries() {
        for (current, next, expected) in [
            (
                "the word \u{201c}good\u{201d}",
                "and more",
                "the word \u{201c}good\u{201d} and more",
            ),
            ("say", "\u{201c}hello\u{201d}", "say \u{201c}hello\u{201d}"),
            ("a café", "near here", "a café near here"),
            ("Это длинное", "предложение", "Это длинное предложение"),
            ("이것은 긴", "문장입니다", "이것은 긴 문장입니다"),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, expected);
        }
    }

    /// 日本語・中国語の文字が片側にでもあれば詰めてつなぐこと
    #[test]
    fn joins_without_space_next_to_japanese_or_chinese() {
        for (current, next, expected) in [
            ("これは", "API です", "これはAPI です"),
            ("Windows", "の設定", "Windowsの設定"),
            ("这是一个", "句子", "这是一个句子"),
            (
                "名字は𠮷",
                "\u{201c}田\u{201d}",
                "名字は𠮷\u{201c}田\u{201d}",
            ),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, expected);
        }
    }

    /// ASCII 以外の文字を含む単語も、行末のハイフンで空白を入れないこと
    #[test]
    fn joins_hyphenated_non_ascii_words_without_space() {
        for (current, next, expected) in [
            ("Caf\u{e9}-", "table", "Caf\u{e9}table"),
            ("по-", "русски", "по-русски"),
            ("пере\u{ad}", "вод", "перевод"),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, expected);
        }
    }

    /// ASCII 以外の小文字で始まる行も、前の行の続きとみなすこと
    #[test]
    fn joins_lines_starting_with_non_ascii_lowercase() {
        for text in ["Il est parti cet\nété.", "Это очень\nдлинное предложение."]
        {
            assert_eq!(TextLayout::parse(text).sentences().len(), 1, "{text}");
        }
    }

    /// ロシア語などの文字は半角として数え、短い行を折り返しとみなさないこと
    #[test]
    fn counts_alphabetic_scripts_as_half_width() {
        assert_eq!(display_width("Привет ‘мир’"), 12);
        assert_eq!(display_width("Tiếng Việt"), 10);
        assert_eq!(display_width("日本語ｱｲ한"), 10);
        let text = "Список покупок на неделю\nМолоко и свежий хлеб";
        assert_eq!(TextLayout::parse(text).sentences().len(), 2);
    }

    /// タイ語など語を空白で区切らない文字は詰めてつなぐこと
    #[test]
    fn joins_without_space_in_southeast_asian_scripts() {
        for (current, next) in [
            ("ภาษา", "ไทย"),
            ("ພາສາ", "ລາວ"),
            ("ភាសា", "ខ្មែរ"),
            ("မြန်မာ", "ဘာသာ"),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, format!("{current}{next}"));
        }
    }

    /// アクセント付きの小文字で次の行が始まるときも、分割のハイフンを取り除くこと
    #[test]
    fn removes_hyphen_before_accented_lowercase() {
        let mut content = "Zurück-".to_owned();
        append_wrapped(&mut content, "übersetzung");
        assert_eq!(content, "Zurückübersetzung");
    }

    /// ハイフンでつなぐフランス語の語は、分割とみなさないこと
    #[test]
    fn keeps_hyphen_of_french_compounds() {
        for (current, next, expected) in [
            ("peut-", "être vrai", "peut-être vrai"),
            ("vis-", "à-vis", "vis-à-vis"),
            ("c'est-", "à-dire", "c'est-à-dire"),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, expected);
        }
    }

    /// 境目が `…` や引用符でも、その内側の文字で空白の有無を決めること
    #[test]
    fn looks_past_shared_punctuation_at_boundaries() {
        for (current, next, expected) in [
            ("他说……", "\u{201c}好\u{201d}", "他说……\u{201c}好\u{201d}"),
            (
                "それは——",
                "\u{2018}例\u{2019}",
                "それは——\u{2018}例\u{2019}",
            ),
            (
                "wait…",
                "\u{201c}what\u{201d}",
                "wait… \u{201c}what\u{201d}",
            ),
        ] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, expected);
        }
    }

    /// 注音字母・アイヌ語の小書きカナ・ハングル互換字母は全角として扱うこと
    #[test]
    fn treats_east_asian_letters_as_wide() {
        assert_eq!(display_width("ㄅㇰㅋ"), 6);
        for (current, next) in [("ㄅㄆ", "ㄇㄈ"), ("アイヌイタㇰ", "ㇱ")] {
            let mut content = current.to_owned();
            append_wrapped(&mut content, next);
            assert_eq!(content, format!("{current}{next}"));
        }
    }

    /// 見出しや箇条書きの次の行は前の行へ混ぜないこと
    #[test]
    fn does_not_join_heading_or_list_items() {
        let layout = TextLayout::parse("Introduction\nThis is text.\n- item one\n- item two");
        assert_eq!(
            layout.sentences(),
            vec!["Introduction", "This is text.", "item one", "item two"]
        );
    }

    /// 入力が `\r\n` なら訳文も `\r\n` で区切ること
    #[test]
    fn keeps_crlf_line_endings() {
        assert_eq!(
            roundtrip("One.\r\n\r\nTwo.\r\n", TranslationDirection::EnJa),
            "<One.>\r\n\r\n<Two.>"
        );
    }

    /// 行末の空白 2 つによる改行を訳文に残し、次の行と結合しないこと
    #[test]
    fn keeps_hard_line_breaks() {
        // 次の行が小文字始まりでも結合しない
        assert_eq!(
            roundtrip("first line  \r\nsecond line", TranslationDirection::EnJa),
            "<first line>  \r\n<second line>"
        );
        assert_eq!(
            roundtrip("- One.   \n  Two.", TranslationDirection::EnJa),
            "- <One.>  \n  <Two.>"
        );
        // 段落や入力の末尾の空白は改行にならないので残さない
        assert_eq!(
            roundtrip("One.  \n\nTwo.  \n", TranslationDirection::EnJa),
            "<One.>\n\n<Two.>"
        );
    }

    /// 先頭と末尾の空行は落とし、空入力は文を持たないこと
    #[test]
    fn trims_outer_blank_lines() {
        assert_eq!(
            roundtrip("\n\n  Hello.\n\n", TranslationDirection::EnJa),
            "  <Hello.>"
        );
        assert_eq!(TextLayout::parse(" \n\t\n").sentences().len(), 0);
        assert_eq!(TextLayout::parse("").sentences().len(), 0);
    }

    /// 方向が混在する行は、文ごとの方向に応じた区切りでつなぐこと
    #[test]
    fn render_directed_joins_by_each_sentence_direction() {
        use TranslationDirection::{EnJa, JaEn};
        let layout = TextLayout::parse("A cat. A dog. 猫です。\n\n- 犬です。");
        let parts = fake_translate(&layout);
        assert_eq!(
            layout.render_directed(&[EnJa, EnJa, JaEn, JaEn], &parts),
            "<A cat.><A dog.> <猫です。>\n\n- <犬です。>"
        );
        // 方向がすべて同じなら `render` と一致する
        assert_eq!(
            layout.render_directed(&[EnJa; 4], &parts),
            layout.render(EnJa, &parts)
        );
    }

    /// 訳が足りないときも落ちずに空として扱うこと
    #[test]
    fn render_tolerates_missing_parts() {
        let layout = TextLayout::parse("- A.\n- B.");
        assert_eq!(
            layout.render(TranslationDirection::EnJa, &["a".to_owned()]),
            "- a\n- "
        );
    }
}
