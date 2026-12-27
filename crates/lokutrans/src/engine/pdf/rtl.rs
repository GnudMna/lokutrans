//! 右から左へ書く文字 (アラビア文字・ヘブライ文字) の行を、読む順の文字列へ直す
//!
//! PDF の中の文字の順は作成したソフトによって異なり、`PDFium` が並べ直した結果も行の途中で前後する
//! 順には頼らず、ページ上の位置だけから並べる。数字と英単語は左から右へ読む

use std::cmp::Ordering;

use super::extract::Glyph;

// ======================================================================
// 定数
// ======================================================================

/// 単語の区切りとみなす横方向の空き (フォントサイズ比)
///
/// アラビア文字は語の途中でもつながらない文字の後ろに空きができるため、左から右の行より広く取る
const WORD_GAP_RATIO: f32 = 0.25;
/// 左から右の行で、単語の区切りとみなす横方向の空き (フォントサイズ比)
const LTR_WORD_GAP_RATIO: f32 = 0.2;
/// 行の向きを割合だけで決める境目 (文字全体を割る数)
///
/// 右から左へ書く文字が 1/3 以下なら左から右の行、2/3 を超えれば右から左の行とみなす
const SHARE_PARTS: usize = 3;
/// 直前の語に付けて書く句読点。行の向きの手掛かりに使う
const TRAILING_PUNCTUATION: [char; 9] = ['.', ',', ':', ';', '!', '?', '،', '؛', '؟'];
/// 左右の形が対になる括弧
const BRACKETS: [(char, char); 5] = [('(', ')'), ('[', ']'), ('{', '}'), ('«', '»'), ('<', '>')];

// ======================================================================
// 型
// ======================================================================

/// 行を読む向き
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    /// 左から右
    Ltr,
    /// 右から左
    Rtl,
}

/// 並べ直すときの文字の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 右から左へ書く文字
    Rtl,
    /// 左から右へ書く文字
    Ltr,
    /// 数字と、数字に付く単位の記号
    Digit,
    /// 空白
    Space,
    /// 句読点など、向きを持たない文字
    Neutral,
}

/// 基になる 1 文字と、それに付く記号
struct Cluster {
    /// 文字列
    text: String,
    /// 種類
    kind: Kind,
}

impl Cluster {
    /// 基になる文字を返す
    fn base(&self) -> Option<char> {
        self.text.chars().next()
    }

    /// 基になる文字が `ch` か
    fn is(&self, ch: char) -> bool {
        self.base() == Some(ch)
    }

    /// 括弧の内側で接する文字 (文字と数字) か
    fn is_word(&self) -> bool {
        matches!(self.kind, Kind::Rtl | Kind::Ltr | Kind::Digit)
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 右から左へ書く文字を含むか
///
/// # Arguments
/// * `text` - 文字列
///
/// # Returns
/// * `bool` - 1 文字でも含めば `true`
#[must_use]
pub(crate) fn contains_rtl(text: &str) -> bool {
    text.chars().any(is_rtl_letter)
}

/// 1 行分の文字から、読む向きを決める
///
/// `Peace = שלום` と `גרסה Windows` のように、並びだけではどちらの向きの行か決まらないことがある
/// そのときは `None` を返し、前後の行から決めるのは呼び出し側に任せる
///
/// # Arguments
/// * `glyphs` - 1 行に含まれる文字 (順不同)
/// * `size` - 実効フォントサイズ (pt)
///
/// # Returns
/// * `Option<Direction>` - 読む向き。この行だけでは決まらなければ `None`
#[must_use]
pub(crate) fn line_direction(glyphs: impl Iterator<Item = Glyph>, size: f32) -> Option<Direction> {
    let mut bases: Vec<Glyph> = glyphs.filter(|glyph| !is_mark(glyph.ch)).collect();
    bases.sort_by(|a, b| center(a).total_cmp(&center(b)));
    let letters: Vec<bool> = bases
        .iter()
        .filter(|glyph| glyph.ch.is_alphabetic())
        .map(|glyph| is_rtl_letter(glyph.ch))
        .collect();
    let rtl = letters.iter().filter(|&&is_rtl| is_rtl).count();
    if rtl * SHARE_PARTS <= letters.len() {
        return Some(Direction::Ltr);
    }
    if let Some(direction) = punctuation_direction(&bases, size) {
        return Some(direction);
    }
    let both_ends = letters.first() == Some(&true) && letters.last() == Some(&true);
    (both_ends || rtl * SHARE_PARTS > letters.len() * (SHARE_PARTS - 1)).then_some(Direction::Rtl)
}

/// 句読点が左右どちらの語に付くかから、行の向きを決める
///
/// 句読点は直前の語に付けて書くので、左の語に付けば左から右の行、右の語に付けば右から左の行とわかる
/// 行の中に混ざる反対向きの語句の句読点を拾わないよう、行の端か、文字の向きが変わる所だけを見る
///
/// # Arguments
/// * `bases` - 左から順の文字
/// * `size` - 実効フォントサイズ (pt)
///
/// # Returns
/// * `Option<Direction>` - 多いほうの向き。手掛かりが無いか同数なら `None`
fn punctuation_direction(bases: &[Glyph], size: f32) -> Option<Direction> {
    let letter = |glyph: &Glyph| glyph.ch.is_alphabetic().then(|| is_rtl_letter(glyph.ch));
    let apart = |a: &Glyph, b: &Glyph| b.rect.left - a.rect.right > size * WORD_GAP_RATIO;
    let (mut ltr, mut rtl) = (0_usize, 0_usize);
    for (index, glyph) in bases.iter().enumerate() {
        if !TRAILING_PUNCTUATION.contains(&glyph.ch) {
            continue;
        }
        let (before, after) = (&bases[..index], &bases[index + 1..]);
        let left_letter = before.iter().rev().find_map(letter);
        let right_letter = after.iter().find_map(letter);
        if left_letter.is_some() && left_letter == right_letter {
            continue;
        }
        // 空白と行の端は `None` にそろえる
        let left = before
            .last()
            .filter(|prev| !prev.ch.is_whitespace() && !apart(prev, glyph));
        let right = after
            .first()
            .filter(|next| !next.ch.is_whitespace() && !apart(glyph, next));
        match (left, right) {
            (Some(prev), None) if prev.ch.is_alphanumeric() => ltr += 1,
            (None, Some(next)) if next.ch.is_alphanumeric() => rtl += 1,
            _ => {}
        }
    }
    match ltr.cmp(&rtl) {
        Ordering::Greater => Some(Direction::Ltr),
        Ordering::Less => Some(Direction::Rtl),
        Ordering::Equal => None,
    }
}

/// 向きごとの語数を数える
///
/// # Arguments
/// * `text` - 文字列
///
/// # Returns
/// * `(usize, usize)` - 左から右の語数と、右から左の語数
#[must_use]
pub(crate) fn count_words(text: &str) -> (usize, usize) {
    let (mut ltr, mut rtl) = (0, 0);
    let mut prev = None;
    for ch in text.chars().filter(|&ch| !is_mark(ch)) {
        let letter = ch.is_alphabetic().then(|| is_rtl_letter(ch));
        if letter != prev {
            match letter {
                Some(true) => rtl += 1,
                Some(false) => ltr += 1,
                None => {}
            }
        }
        prev = letter;
    }
    (ltr, rtl)
}

/// 1 行分の文字を、位置をもとに読む順へ並べる
///
/// # Arguments
/// * `glyphs` - 1 行に含まれる文字 (順不同)
/// * `size` - 実効フォントサイズ (pt)
/// * `direction` - 行を読む向き。反対向きの語句は、その向きに読む
///
/// # Returns
/// * `String` - 読む順の文字列
#[must_use]
pub(crate) fn reading_order(
    glyphs: impl Iterator<Item = Glyph>,
    size: f32,
    direction: Direction,
) -> String {
    let (marks, mut bases): (Vec<Glyph>, Vec<Glyph>) = glyphs.partition(|glyph| is_mark(glyph.ch));
    bases.sort_by(|a, b| center(b).total_cmp(&center(a)));
    restore_ligatures(&mut bases);
    let mut texts: Vec<String> = bases.iter().map(|base| base.ch.to_string()).collect();
    for mark in &marks {
        if let Some(index) = nearest_base(&bases, mark) {
            texts[index].push(mark.ch);
        }
    }
    let word_gap = match direction {
        Direction::Ltr => LTR_WORD_GAP_RATIO,
        Direction::Rtl => WORD_GAP_RATIO,
    };
    let mut clusters = to_clusters(&bases, texts, size * word_gap);
    match direction {
        Direction::Ltr => {
            clusters.reverse();
            reverse_rtl_segments(&mut clusters);
        }
        Direction::Rtl => reverse_ltr_segments(&mut clusters),
    }
    restore_brackets(&mut clusters);
    clusters.into_iter().map(|cluster| cluster.text).collect()
}

/// 文字の中央の横位置を返す
fn center(glyph: &Glyph) -> f32 {
    f32::midpoint(glyph.rect.left, glyph.rect.right)
}

/// 1 つのグリフにまとめられた合字の文字の順を戻す
///
/// `PDFium` は合字 (`لا` など) を同じ矩形の複数の文字として返し、中の順が逆になることがある
/// ラームで終わる合字は無いので、ラームが最後なら逆順とみなす
/// 英字の合字 (`fi` など) は、右端から並べた順に合わせて逆順にしておく
fn restore_ligatures(bases: &mut [Glyph]) {
    for ligature in bases.chunk_by_mut(|a, b| a.rect == b.rect) {
        let is_rtl = ligature.iter().any(|glyph| is_rtl_letter(glyph.ch));
        if !is_rtl || ligature.last().is_some_and(|glyph| glyph.ch == 'ل') {
            ligature.reverse();
        }
    }
}

/// 記号が付く文字の番号を返す
fn nearest_base(bases: &[Glyph], mark: &Glyph) -> Option<usize> {
    let distance = |glyph: &Glyph| (center(glyph) - center(mark)).abs();
    bases
        .iter()
        .enumerate()
        .filter(|(_, base)| !base.ch.is_whitespace())
        .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
        .map(|(index, _)| index)
}

/// 文字に種類を付け、`word_gap` (pt) より離れた文字の間に空白を補う
fn to_clusters(bases: &[Glyph], texts: Vec<String>, word_gap: f32) -> Vec<Cluster> {
    let mut clusters = Vec::with_capacity(bases.len());
    for (index, text) in texts.into_iter().enumerate() {
        let base = &bases[index];
        let prev = index.checked_sub(1).map(|prev| &bases[prev]);
        if let Some(prev) = prev
            && !prev.ch.is_whitespace()
            && !base.ch.is_whitespace()
            && prev.rect.left - base.rect.right > word_gap
        {
            clusters.push(Cluster {
                text: " ".to_owned(),
                kind: Kind::Space,
            });
        }
        let beside_digit = [prev, bases.get(index + 1)]
            .into_iter()
            .flatten()
            .any(|glyph| glyph.ch.is_numeric());
        clusters.push(Cluster {
            text,
            kind: kind_of(base.ch, beside_digit),
        });
    }
    clusters
}

/// 文字の種類を返す
///
/// `beside_digit` は隣が数字かどうかで、`%` や通貨記号を数字の一部とみなすかを決める
fn kind_of(ch: char, beside_digit: bool) -> Kind {
    if ch.is_whitespace() {
        Kind::Space
    } else if is_rtl_letter(ch) {
        Kind::Rtl
    } else if ch.is_numeric() || (beside_digit && matches!(ch, '%' | '‰' | '°' | '$' | '€' | '£'))
    {
        Kind::Digit
    } else if ch.is_alphabetic() {
        Kind::Ltr
    } else {
        Kind::Neutral
    }
}

/// 左から右の行に混ざる、右から左の語句を読む順へ戻す
///
/// 右から左の文字に挟まれた空白・数字・句読点は、同じ語句に含める
fn reverse_rtl_segments(clusters: &mut [Cluster]) {
    for part in clusters.split_mut(|cluster| cluster.kind == Kind::Ltr) {
        let is_rtl = |cluster: &Cluster| cluster.kind == Kind::Rtl;
        if let (Some(first), Some(last)) =
            (part.iter().position(is_rtl), part.iter().rposition(is_rtl))
        {
            part[first..=last].reverse();
            reverse_ltr_segments(&mut part[first..=last]);
        }
    }
}

/// 数字と英単語の連なりを左から右の順へ戻す
///
/// 行頭の番号は、英単語が続いても別の連なりとして先頭に残す
fn reverse_ltr_segments(clusters: &mut [Cluster]) {
    let number = leading_number_len(clusters);
    let mut start = number;
    // 番号のあとの区切りは、最初から番号の後ろにある
    clusters[..number.saturating_sub(1)].reverse();
    while start < clusters.len() {
        if !matches!(clusters[start].kind, Kind::Ltr | Kind::Digit) {
            start += 1;
            continue;
        }
        let end = ltr_segment_end(clusters, start);
        let from = segment_head(clusters, number, start, end);
        clusters[from..end].reverse();
        start = end;
    }
}

/// 行頭の番号 (`1.`・`1.2.`・`1)`・`a)`) の、区切りを含む長さを返す
///
/// 番号の直後は空白で区切られていること。番号が無ければ 0
fn leading_number_len(clusters: &[Cluster]) -> usize {
    // 括弧は鏡映しの形で取り出されることがある
    let is_delimiter = |cluster: &Cluster| ['.', ')', '('].iter().any(|&ch| cluster.is(ch));
    let len = match clusters.first().map(|first| first.kind) {
        Some(Kind::Ltr) => 1 + usize::from(clusters.get(1).is_some_and(is_delimiter)),
        Some(Kind::Digit) => clusters
            .iter()
            .take_while(|cluster| cluster.kind == Kind::Digit || is_delimiter(cluster))
            .count(),
        _ => 0,
    };
    let delimited = len > 1 && is_delimiter(&clusters[len - 1]);
    let spaced = clusters
        .get(len)
        .is_some_and(|cluster| cluster.kind == Kind::Space);
    if delimited && spaced { len } else { 0 }
}

/// 連なりに含めるべき右隣の記号まで広げた、連なりの先頭を返す
///
/// `Windows (beta)`・`print("x")` の閉じ括弧や `main()` の空の括弧は文字に挟まれず、連なりから漏れるので補う
///
/// # Arguments
/// * `clusters` - 右端から順の文字
/// * `number` - 行頭の番号の長さ (ここより前へは広げない)
/// * `start` - 連なりの先頭
/// * `end` - 連なりの終わり
///
/// # Returns
/// * `usize` - 広げた先頭
fn segment_head(clusters: &[Cluster], number: usize, start: usize, end: usize) -> usize {
    let mut from = start;
    loop {
        if from >= number + 2 && is_bracket_pair(&clusters[from - 2], &clusters[from - 1]) {
            from -= 2;
            continue;
        }
        let partner = (number..from)
            .rev()
            .take_while(|&index| clusters[index].kind == Kind::Neutral)
            .find(|&index| closes_segment(&clusters[index], &clusters[from..end]));
        match partner {
            Some(index) => from = index,
            None => return from,
        }
    }
}

/// 2 文字が、向きを問わず同じ種類の括弧の組か
fn is_bracket_pair(a: &Cluster, b: &Cluster) -> bool {
    BRACKETS
        .into_iter()
        .any(|(open, close)| (a.is(open) && b.is(close)) || (a.is(close) && b.is(open)))
}

/// 括弧が、連なりの中の対になっていない括弧の片割れか
fn closes_segment(right: &Cluster, segment: &[Cluster]) -> bool {
    let count = |ch: char| segment.iter().filter(|cluster| cluster.is(ch)).count();
    // 閉じ括弧が開き括弧の字で取り出されることがあるので、向きは問わない
    BRACKETS
        .into_iter()
        .any(|(open, close)| (right.is(open) || right.is(close)) && count(open) != count(close))
}

/// `start` から始まる、左から右へ読む連なりの終わりを返す
///
/// 英単語を含めば空白をまたいで 1 つの連なりとし、数字だけの語は空白で分ける
fn ltr_segment_end(clusters: &[Cluster], start: usize) -> usize {
    let mut end = start + 1;
    let mut has_letter = clusters[start].kind == Kind::Ltr;
    let mut spaced = false;
    for (index, cluster) in clusters.iter().enumerate().skip(start + 1) {
        match cluster.kind {
            Kind::Rtl => break,
            Kind::Space => spaced = true,
            Kind::Neutral => {}
            Kind::Ltr | Kind::Digit => {
                has_letter |= cluster.kind == Kind::Ltr;
                if spaced && !has_letter {
                    break;
                }
                spaced = false;
                end = index + 1;
            }
        }
    }
    end
}

/// 見た目の形のまま取り出された括弧を、読む順の向きへ直す
///
/// 右から左の行では括弧が鏡映しで描かれ、開きと閉じのどちらの文字で取り出せるかは PDF によって異なる
/// 全部を入れ替えると中身に接した組だけになり、語を囲む組がある並びは、すべて鏡映しとみなす
/// それ以外で中身に接して対になっている括弧 (`(a)`・`f()`・`("x")`) は、正しく取り出せたものとして変えない
/// 番号の `1)` や行をまたぐ括弧は対がそろわないので、括弧ごとに、前後のどちらが語に接するかで決める
/// それで決まらない括弧は、同じ行で決まった括弧に合わせる。1 つも決まらなければ、閉じ括弧が先に現れたときに入れ替える
fn restore_brackets(clusters: &mut [Cluster]) {
    for (open, close) in BRACKETS {
        let places: Vec<(usize, bool)> = clusters
            .iter()
            .enumerate()
            .filter(|(_, cluster)| cluster.is(open) || cluster.is(close))
            .map(|(index, cluster)| (index, cluster.is(open)))
            .collect();
        let paired = places.iter().any(|&(_, is_open)| is_open)
            && places.iter().any(|&(_, is_open)| !is_open);
        // 片方だけの `<` と `>` は不等号とみなす
        if open == '<' && !paired {
            continue;
        }
        let kept = tight_pairs(clusters, &places);
        // `)אב(,)גד(` は内側の `(,)` も組に見えるので、全部を入れ替えた並びを先に確かめる
        let flipped: Vec<(usize, bool)> = places
            .iter()
            .map(|&(index, is_open)| (index, !is_open))
            .collect();
        // 語を囲む組が無ければ根拠にしない。`אב)-(גד` の `(-)` は、前後の行にまたがる括弧どうしのことがある
        let worded = flipped.windows(2).any(|pair| {
            let ((open_at, opens), (close_at, next_opens)) = (pair[0], pair[1]);
            opens && !next_opens && clusters[open_at + 1..close_at].iter().any(Cluster::is_word)
        });
        if worded
            && !kept.iter().all(|&kept| kept)
            && tight_pairs(clusters, &flipped).iter().all(|&tight| tight)
        {
            for &(index, is_open) in &places {
                turn_bracket(&mut clusters[index], if is_open { close } else { open });
            }
            continue;
        }
        let mut swaps: Vec<Option<bool>> = places
            .iter()
            .zip(&kept)
            .map(|(&(index, is_open), &kept)| {
                if kept {
                    Some(false)
                } else {
                    opens_by_spacing(clusters, index).map(|opens| opens != is_open)
                }
            })
            .collect();
        // 鏡映しで取り出した空の括弧は `)(` の並びになる
        for at in 1..places.len() {
            let ((prev, prev_open), (next, next_open)) = (places[at - 1], places[at]);
            if next == prev + 1 && !prev_open && next_open && !kept[at - 1] && !kept[at] {
                swaps[at - 1] = Some(true);
                swaps[at] = Some(true);
            }
        }
        let count = |swap: bool| swaps.iter().filter(|&&found| found == Some(swap)).count();
        let default = match count(true).cmp(&count(false)) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => paired && !places[0].1,
        };
        // 閉じ括弧の手前にある、どちらとも言えない括弧は開きとする
        for at in 1..places.len() {
            let closes = swaps[at].is_some_and(|swap| places[at].1 == swap);
            if closes && swaps[at - 1].is_none() {
                swaps[at - 1] = Some(!places[at - 1].1);
            }
        }
        for (&(index, is_open), swap) in places.iter().zip(&swaps) {
            if swap.unwrap_or(default) {
                turn_bracket(&mut clusters[index], if is_open { close } else { open });
            }
        }
    }
}

/// 付いている記号を残して、基になる括弧を `turned` に置き換える
fn turn_bracket(cluster: &mut Cluster, turned: char) {
    let marks: String = cluster.text.chars().skip(1).collect();
    cluster.text = format!("{turned}{marks}");
}

/// 中身に接して対になっている括弧に印を付ける
///
/// # Arguments
/// * `clusters` - 読む順の文字
/// * `places` - 同じ種類の括弧の番号と、開き括弧かどうか
///
/// # Returns
/// * `Vec<bool>` - `places` と同じ順。開きの直後と閉じの直前が空白でない組なら `true`
fn tight_pairs(clusters: &[Cluster], places: &[(usize, bool)]) -> Vec<bool> {
    let mut tight = vec![false; places.len()];
    let mut opened = Vec::new();
    for (at, &(index, is_open)) in places.iter().enumerate() {
        if is_open {
            opened.push(at);
        } else if let Some(open_at) = opened.pop() {
            let open = places[open_at].0;
            if clusters[open + 1].kind != Kind::Space && clusters[index - 1].kind != Kind::Space {
                tight[open_at] = true;
                tight[at] = true;
            }
        }
    }
    tight
}

/// 前後のどちらが語に接するかから、開き括弧かを決める
///
/// # Arguments
/// * `clusters` - 読む順の文字
/// * `index` - 括弧の番号
///
/// # Returns
/// * `Option<bool>` - 後ろだけが語に接すれば `true` (開き)、前だけなら `false` (閉じ)。どちらとも言えなければ `None`
fn opens_by_spacing(clusters: &[Cluster], index: usize) -> Option<bool> {
    // 引用符は、`("x")` のように括弧の中身の端になる
    let touches = |cluster: &Cluster| cluster.is_word() || cluster.is('"') || cluster.is('\'');
    let before = index
        .checked_sub(1)
        .is_some_and(|prev| touches(&clusters[prev]));
    let after = clusters.get(index + 1).is_some_and(touches);
    (before != after).then_some(after)
}

/// 右から左へ書く文字か (ヘブライ文字・アラビア文字とその表示形)
fn is_rtl_letter(ch: char) -> bool {
    ch.is_alphabetic()
        && matches!(
            ch,
            '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'
        )
}

/// 直前の文字に付く母音記号などか
fn is_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}'
            | '\u{05C1}'..='\u{05C2}'
            | '\u{05C4}'..='\u{05C5}'
            | '\u{05C7}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06DC}'
            | '\u{06DF}'..='\u{06E4}'
            | '\u{06E7}'..='\u{06E8}'
            | '\u{06EA}'..='\u{06ED}'
            | '\u{08D3}'..='\u{08E1}'
            | '\u{08E3}'..='\u{08FF}'
    )
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::super::extract::Rect;
    use super::*;

    /// `visual` を左から順に幅 5pt で並べた文字
    fn glyphs(visual: &str) -> Vec<Glyph> {
        let mut left = 0.0;
        visual
            .chars()
            .map(|ch| {
                let glyph = glyph(ch, left, left + 5.0);
                left += 5.0;
                glyph
            })
            .collect()
    }

    fn glyph(ch: char, left: f32, right: f32) -> Glyph {
        Glyph {
            ch,
            rect: Rect {
                left,
                bottom: 0.0,
                right,
                top: 10.0,
            },
        }
    }

    fn read(visual: &str) -> String {
        reading_order(glyphs(visual).into_iter(), 10.0, Direction::Rtl)
    }

    /// 文字の順によらず、右端の文字から読むこと
    #[test]
    fn reading_order_follows_position() {
        assert_eq!(read("ةمدقم"), "مقدمة");
        let mut shuffled = glyphs("םולש");
        shuffled.swap(0, 2);
        assert_eq!(
            reading_order(shuffled.into_iter(), 10.0, Direction::Rtl),
            "שלום"
        );
    }

    /// 数字と英単語は左から右の順を保つこと
    #[test]
    fn reading_order_keeps_ltr_segments() {
        assert_eq!(
            read(".הנימז Windows 11 לש 2.0 הסרג"),
            "גרסה 2.0 של Windows 11 זמינה."
        );
        assert_eq!(read("םיצבק 15%"), "15% קבצים");
        // 空白で離れた数字どうしは、右の数字から読む
        assert_eq!(read("20 ,15 םידומע"), "עמודים 15, 20");
    }

    /// 鏡映しの形で取り出した括弧を開き・閉じの順へ直すこと
    #[test]
    fn reading_order_restores_brackets() {
        assert_eq!(read("(אטב) הנימז"), "זמינה (בטא)");
        // 読む順の文字で取り出せたときは、そのままにする
        assert_eq!(read(")אטב( הנימז"), "זמינה (בטא)");
    }

    /// 逆順で取り出した合字を元の順へ戻すこと
    #[test]
    fn reading_order_restores_ligature() {
        let reversed = [
            glyph('س', 20.0, 25.0),
            glyph('ا', 14.0, 20.0),
            glyph('ل', 14.0, 20.0),
            glyph('م', 9.0, 14.0),
        ];
        assert_eq!(
            reading_order(reversed.into_iter(), 10.0, Direction::Rtl),
            "سلام"
        );
    }

    /// 英字の合字は、右から左の行でも左から右の行でも順を保つこと
    #[test]
    fn reading_order_keeps_latin_ligature() {
        for direction in [Direction::Rtl, Direction::Ltr] {
            let text = [
                glyph('א', 20.0, 25.0),
                glyph('f', 5.0, 10.0),
                glyph('i', 5.0, 10.0),
                glyph('t', 10.0, 15.0),
            ];
            let read = reading_order(text.into_iter(), 10.0, direction);
            assert!(read.contains("fit"), "{read}");
        }
    }

    /// 左から右の行に混ざる右から左の語句を、読む順へ直すこと
    #[test]
    fn reading_order_restores_rtl_segment_in_ltr_line() {
        let read = |visual| reading_order(glyphs(visual).into_iter(), 10.0, Direction::Ltr);
        assert_eq!(read("Arabic: ابحرم"), "Arabic: مرحبا");
        assert_eq!(read("Good morning (בוט רקוב)"), "Good morning (בוקר טוב)");
        // 片方の括弧だけが鏡映しの形で取り出された行
        assert_eq!(read("Good morning (בוט רקוב("), "Good morning (בוקר טוב)");
        assert_eq!(
            read("See תוצובק 15 שי, then 2.0"),
            "See יש 15 קבוצות, then 2.0"
        );
    }

    /// 母音記号は、位置が最も近い文字の後ろへ置くこと
    #[test]
    fn reading_order_attaches_marks() {
        let marked = [
            glyph('ב', 5.0, 10.0),
            glyph('\u{05B7}', 6.8, 8.6),
            glyph('ת', 0.0, 5.0),
        ];
        assert_eq!(
            reading_order(marked.into_iter(), 10.0, Direction::Rtl),
            "ב\u{05B7}ת"
        );
    }

    /// 離れた文字の間には空白を補うこと
    #[test]
    fn reading_order_inserts_missing_space() {
        let apart = [glyph('א', 20.0, 25.0), glyph('ב', 10.0, 15.0)];
        assert_eq!(
            reading_order(apart.into_iter(), 10.0, Direction::Rtl),
            "א ב"
        );
        let close = [glyph('א', 20.0, 25.0), glyph('ב', 13.0, 18.0)];
        assert_eq!(reading_order(close.into_iter(), 10.0, Direction::Rtl), "אב");
    }

    /// 番号の `)` や行をまたぐ括弧があっても、対の取れた括弧を壊さないこと
    #[test]
    fn reading_order_keeps_unpaired_brackets() {
        // 読む順の文字で取り出せた行
        assert_eq!(read(")הד( גבא )1"), "1) אבג (דה)");
        assert_eq!(read(")הד( גבא )a"), "a) אבג (דה)");
        // 前の行で開いた括弧を閉じたあとに、新しい括弧が始まる行
        assert_eq!(read(")הד( גבא )וז"), "זו) אבג (דה)");
        assert_eq!(read("הד( גבא )וז"), "זו) אבג (דה");
        // 鏡映しの形で取り出した行
        assert_eq!(read("(הד) גבא (1"), "1) אבג (דה)");
        assert_eq!(read("(הד) גבא (וז"), "זו) אבג (דה)");
        assert_eq!(read("הד) גבא (וז"), "זו) אבג (דה");
        assert_eq!(read("הד) גבא"), "אבג (דה");
        // 片方だけの不等号は、そのままにする
        assert_eq!(read("5< גבא"), "אבג <5");
    }

    /// 行頭の番号は、英単語が続いても先頭に残すこと
    #[test]
    fn reading_order_keeps_leading_number() {
        assert_eq!(read("ןימז Windows .12"), "12. Windows זמין");
        assert_eq!(read("ןימז Windows (1"), "1) Windows זמין");
        assert_eq!(read("ןימז Windows .1.2"), "1.2. Windows זמין");
        assert_eq!(read("ןימז Windows 11"), "Windows 11 זמין");
    }

    /// 英単語に続く括弧は、英単語と同じ連なりとして読むこと
    #[test]
    fn reading_order_keeps_brackets_in_ltr_segment() {
        assert_eq!(read("ןימז Windows (beta) הסרג"), "גרסה Windows (beta) זמין");
        assert_eq!(read("ןימז (beta) הסרג"), "גרסה (beta) זמין");
    }

    /// 空の括弧と、引用符を挟んで語に続く括弧を保つこと
    #[test]
    fn reading_order_keeps_empty_and_quoted_brackets() {
        assert_eq!(read("main() הסרג"), "גרסה main()");
        assert_eq!(read("print(\"x\") הסרג"), "גרסה print(\"x\")");
        // 閉じ括弧が開き括弧の字で取り出される PDF
        assert_eq!(read("print(\"x\"( הסרג"), "גרסה print(\"x\")");
        assert_eq!(read(")(גבא"), "אבג()");
        assert_eq!(read("()גבא"), "אבג()");
        let ltr = |visual| reading_order(glyphs(visual).into_iter(), 10.0, Direction::Ltr);
        assert_eq!(ltr("f() בא"), "f() אב");
        assert_eq!(ltr("print(\"x\") בא"), "print(\"x\") אב");
    }

    /// 空白なしで並ぶ鏡映しの括弧の組を直し、正しい組は変えないこと
    #[test]
    fn reading_order_restores_adjacent_bracket_pairs() {
        assert_eq!(read("(דג),(בא)"), "(אב),(גד)");
        assert_eq!(read("(דג)-(בא)"), "(אב)-(גד)");
        assert_eq!(read("(דג)(בא)"), "(אב)(גד)");
        assert_eq!(read(")דג(,)בא("), "(אב),(גד)");
    }

    /// 語の無い括弧が同じ行にあっても、鏡映しの括弧の組を直すこと
    #[test]
    fn reading_order_restores_pairs_beside_wordless_brackets() {
        assert_eq!(read("(-) (דג),(בא)"), "(אב),(גד) (-)");
        assert_eq!(read("(?) (דג),(בא)"), "(אב),(גד) (?)");
        assert_eq!(read("(*),(בא)"), "(אב),(*)");
    }

    /// 前の行の括弧を閉じた直後に次の括弧が始まる行を変えないこと
    #[test]
    fn reading_order_keeps_close_then_open_across_lines() {
        assert_eq!(read("דג(-)בא"), "אב)-(גד");
        assert_eq!(read("דג(,)בא"), "אב),(גד");
    }

    fn direction(visual: &str) -> Option<Direction> {
        line_direction(glyphs(visual).into_iter(), 10.0)
    }

    /// 割合・行の端・句読点の付く側から、行の向きを決めること
    #[test]
    fn line_direction_uses_share_edges_and_punctuation() {
        assert_eq!(direction("2.0"), Some(Direction::Ltr));
        assert_eq!(direction("The word םולש means peace"), Some(Direction::Ltr));
        assert_eq!(direction("Word לש השדחה הסרגה"), Some(Direction::Rtl));
        assert_eq!(direction("םולש Windows גבא"), Some(Direction::Rtl));
        // 句読点は直前の語に付く
        assert_eq!(direction("Arabic: ابحرم"), Some(Direction::Ltr));
        assert_eq!(direction("Yes: םלוע םולש"), Some(Direction::Ltr));
        assert_eq!(direction("Windows :הסרג"), Some(Direction::Rtl));
        assert_eq!(direction(".Windows הסרג"), Some(Direction::Rtl));
    }

    /// 並びだけでは向きが決まらない行を、決まらないと返すこと
    #[test]
    fn line_direction_leaves_ambiguous_line() {
        assert_eq!(direction("Peace = םולש"), None);
        assert_eq!(direction("Windows הסרג"), None);
    }

    /// 語数を向きごとに数えること
    #[test]
    fn count_words_by_direction() {
        assert_eq!(count_words("גרסה 2.0 של Windows"), (1, 2));
        assert_eq!(count_words("ב\u{05BC}\u{05B7}ת"), (0, 1));
        assert_eq!(count_words("2.0"), (0, 0));
    }
}
