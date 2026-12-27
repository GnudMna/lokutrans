//! 段落の退避した並びを、プレースホルダへ置き換えて訳文から戻す
//!
//! HTML のインラインの並びと Word の段落が共有する。退避する要素 (タグ・書式・画像など) は形式ごとに違うので、
//! 要素の型は `Fragment` で受ける。退避した並びの割り付け (`Pieces::place`) と、
//! 訳文からの照合 (`scan`。1 文字だけ崩れた綴りも当てる) を提供する

use crate::glossary::{choose_prefix, match_placeholder_at, near_placeholder_at, placeholder};
use crate::textfile::inline::url_ranges;

// ======================================================================
// 型
// ======================================================================

/// 退避できる並びの要素
pub trait Fragment: Clone {
    /// 文字の要素を作る
    ///
    /// # Arguments
    /// * `text` - 文字
    ///
    /// # Returns
    /// * `Self` - 文字の要素
    fn text(text: String) -> Self;

    /// 文字の要素なら文字を取り出す
    ///
    /// # Arguments
    /// * `self` - 要素
    ///
    /// # Returns
    /// * `Result<String, Self>` - 文字なら `Ok`。それ以外はそのまま `Err`
    ///
    /// # Errors
    /// 文字の要素でない場合 (タグ・書式・画像など。要素をそのまま返す)
    fn into_text(self) -> Result<String, Self>;

    /// 空白だけの文字か
    ///
    /// # Arguments
    /// * `text` - 文字
    ///
    /// # Returns
    /// * `bool` - 空白だけなら `true`
    fn is_blank(text: &str) -> bool;
}

/// 組み立て中の訳す並びの切れ目
pub enum Piece {
    /// 訳す文字
    Text(String),
    /// 退避した並び (`Pieces` の中の番号)
    Group(usize),
}

/// 組み立て中の訳す並び
pub struct Pieces<T> {
    /// 文字と退避した並びの切れ目
    pieces: Vec<Piece>,
    /// 退避した並び
    groups: Vec<Vec<T>>,
}

/// 1 つのプレースホルダに退避した並び
pub struct Group<T> {
    /// プレースホルダ
    pub token: String,
    /// 退避した要素
    pub items: Vec<T>,
    /// 前が英数字なので、プレースホルダの前に空白を足した
    pub pad_before: bool,
    /// 後ろが英数字なので、プレースホルダの後ろに空白を足した
    pub pad_after: bool,
}

/// 訳文をプレースホルダで切った結果
pub struct Scan<T> {
    /// 退避した並びを戻した並び
    pub items: Vec<T>,
    /// プレースホルダごとに見つかったか
    pub found: Vec<bool>,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl<T: Fragment> Pieces<T> {
    /// 並びの要素を、訳す文字と退避する並びに分ける
    ///
    /// 文字の中の URL とメールアドレスは訳さずに残すよう退避する。退避する要素が続くときは (空白だけを挟む場合も) 1 つにまとめる
    ///
    /// # Arguments
    /// * `items` - 訳す部分の並び
    ///
    /// # Returns
    /// * `Pieces<T>` - 分けた結果
    #[must_use]
    pub fn from_items(items: impl IntoIterator<Item = T>) -> Self {
        let mut pieces = Self {
            pieces: Vec::new(),
            groups: Vec::new(),
        };
        for item in items {
            match item.into_text() {
                Ok(text) => pieces.push_text(&text),
                Err(markup) => pieces.push_markup(markup),
            }
        }
        pieces
    }

    /// 切れ目の並びを返す
    ///
    /// # Arguments
    /// * `self` - 組み立て中の並び
    ///
    /// # Returns
    /// * `&[Piece]` - 切れ目の並び。`Piece::Group` の番号は出現順に 0 から振る
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// 訳す文字を書き換える (空白を詰めるなど)
    ///
    /// # Arguments
    /// * `self` - 組み立て中の並び
    /// * `rewrite` - 文字を受け取り、書き換えた文字を返す関数
    pub fn map_text(&mut self, rewrite: impl Fn(&str) -> String) {
        for piece in &mut self.pieces {
            if let Piece::Text(text) = piece {
                *text = rewrite(text);
            }
        }
    }

    /// 退避した並びをプレースホルダに置き換え、モデルへ渡す文字列にする
    ///
    /// 前後が英数字のプレースホルダは、語とつながらないよう空白を挟む
    ///
    /// # Arguments
    /// * `self` - 組み立て中の並び
    ///
    /// # Returns
    /// * `(String, Vec<Group<T>>)` - 前後の空白を除いた文字列と、プレースホルダの順の退避した並び
    #[must_use]
    pub fn place(mut self) -> (String, Vec<Group<T>>) {
        let joined: String = self
            .pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Text(text) => Some(text.as_str()),
                Piece::Group(_) => None,
            })
            .collect();
        let prefix = choose_prefix(&joined);
        let mut text = String::new();
        let mut placed: Vec<Group<T>> = Vec::with_capacity(self.groups.len());
        for (index, piece) in self.pieces.iter().enumerate() {
            match piece {
                Piece::Text(piece) => text.push_str(piece),
                Piece::Group(group) => {
                    let pad_before = text
                        .chars()
                        .next_back()
                        .is_some_and(|ch| ch.is_ascii_alphanumeric());
                    let pad_after = match self.pieces.get(index + 1) {
                        Some(Piece::Text(next)) => next
                            .chars()
                            .next()
                            .is_some_and(|ch| ch.is_ascii_alphanumeric()),
                        _ => false,
                    };
                    let token = placeholder(prefix, placed.len());
                    if pad_before {
                        text.push(' ');
                    }
                    text.push_str(&token);
                    if pad_after {
                        text.push(' ');
                    }
                    placed.push(Group {
                        token,
                        items: std::mem::take(&mut self.groups[*group]),
                        pad_before,
                        pad_after,
                    });
                }
            }
        }
        (text.trim().to_owned(), placed)
    }
}

/// 訳文をプレースホルダで切り、見つかった退避した並びを戻す
///
/// まず正しい綴りだけで探し、見つからないものがあれば、
/// 見つからなかったプレースホルダに限って 1 文字だけ崩れた綴り (`Xxqa` など) も当てて探し直す
///
/// # Arguments
/// * `translated` - エンジンの出力
/// * `groups` - 退避した並び
///
/// # Returns
/// * `Scan<T>` - 戻した並びと、プレースホルダごとに見つかったか
#[must_use]
pub fn scan<T: Fragment>(translated: &str, groups: &[Group<T>]) -> Scan<T> {
    let strict = scan_with(translated, groups, &[]);
    if strict.complete() {
        return strict;
    }
    let fuzzy: Vec<bool> = strict.found.iter().map(|&found| !found).collect();
    scan_with(translated, groups, &fuzzy)
}

impl<T> Scan<T> {
    /// すべてのプレースホルダが見つかったか
    ///
    /// # Arguments
    /// * `self` - 切った結果
    ///
    /// # Returns
    /// * `bool` - すべて見つかっていれば `true`
    #[must_use]
    pub fn complete(&self) -> bool {
        self.found.iter().all(|&found| found)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

impl<T: Fragment> Pieces<T> {
    /// 訳す文字を足す。URL とメールアドレスは訳さずに残すよう退避する
    fn push_text(&mut self, text: &str) {
        let mut cursor = 0;
        for (start, end) in url_ranges(text) {
            self.append_text(&text[cursor..start]);
            self.push_markup(T::text(text[start..end].to_owned()));
            cursor = end;
        }
        self.append_text(&text[cursor..]);
    }

    /// 訳す文字を、直前の文字に続けて足す
    fn append_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.pieces.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(Piece::Text(text.to_owned())),
        }
    }

    /// 退避する要素を足す
    ///
    /// 直前も退避した並びなら (空白だけを挟む場合も) 1 つのプレースホルダにまとめる
    fn push_markup(&mut self, item: T) {
        if let Some(Piece::Group(group)) = self.pieces.last() {
            self.groups[*group].push(item);
            return;
        }
        let len = self.pieces.len();
        if len >= 2
            && let (Piece::Group(group), Piece::Text(space)) =
                (&self.pieces[len - 2], &self.pieces[len - 1])
            && T::is_blank(space)
        {
            let group = *group;
            let space = space.clone();
            self.pieces.pop();
            self.groups[group].push(T::text(space));
            self.groups[group].push(item);
            return;
        }
        self.groups.push(vec![item]);
        self.pieces.push(Piece::Group(self.groups.len() - 1));
    }
}

/// 訳文をプレースホルダで切り、見つかった退避した並びを戻す
///
/// 2 回目以降に出た同じプレースホルダは捨てる
/// `fuzzy` が立つプレースホルダは、モデルが 1 文字だけ変えた綴りも当てる
fn scan_with<T: Fragment>(translated: &str, groups: &[Group<T>], fuzzy: &[bool]) -> Scan<T> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(groups[index].token.len()));
    let mut found = vec![false; groups.len()];
    let mut items = Vec::new();
    let mut text = String::new();
    let mut pos = 0;
    while let Some(ch) = translated[pos..].chars().next() {
        let hit = if ch.is_ascii_alphabetic() {
            // 正しい綴りのプレースホルダを、崩れた綴りの照合より先に当てる
            order
                .iter()
                .find_map(|&index| {
                    match_placeholder_at(translated, pos, &groups[index].token)
                        .map(|end| (index, end))
                })
                .or_else(|| {
                    order
                        .iter()
                        .filter(|&&index| fuzzy.get(index).is_some_and(|&fuzzy| fuzzy))
                        .find_map(|&index| {
                            near_placeholder_at(translated, pos, &groups[index].token)
                                .map(|end| (index, end))
                        })
                })
        } else {
            None
        };
        let Some((index, end)) = hit else {
            text.push(ch);
            pos += ch.len_utf8();
            continue;
        };
        let group = &groups[index];
        if group.pad_before && text.ends_with(' ') {
            text.pop();
        }
        pos = end;
        if group.pad_after && translated[pos..].starts_with(' ') {
            pos += 1;
        }
        if found[index] {
            continue;
        }
        found[index] = true;
        items.push(T::text(std::mem::take(&mut text)));
        items.extend(group.items.iter().cloned());
    }
    items.push(T::text(text));
    Scan { items, found }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の要素
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Part {
        Text(String),
        Mark(&'static str),
    }

    impl Fragment for Part {
        fn text(text: String) -> Self {
            Self::Text(text)
        }

        fn into_text(self) -> Result<String, Self> {
            match self {
                Self::Text(text) => Ok(text),
                mark @ Self::Mark(_) => Err(mark),
            }
        }

        fn is_blank(text: &str) -> bool {
            text.trim().is_empty()
        }
    }

    fn text(value: &str) -> Part {
        Part::Text(value.to_owned())
    }

    /// 続く退避する要素と、空白だけを挟んで続く要素を 1 つのプレースホルダにまとめること
    #[test]
    fn adjacent_markup_shares_one_placeholder() {
        let pieces = Pieces::from_items([
            text("See "),
            Part::Mark("a"),
            text(" "),
            Part::Mark("b"),
            text(" now"),
        ]);
        let (joined, groups) = pieces.place();
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].items,
            [Part::Mark("a"), text(" "), Part::Mark("b")]
        );
        assert_eq!(joined, format!("See {} now", groups[0].token));
    }

    /// 前後が英数字のプレースホルダは空白で挟み、文字の URL は退避すること
    #[test]
    fn place_pads_alphanumeric_neighbours_and_keeps_urls() {
        let pieces = Pieces::from_items([text("go"), Part::Mark("a"), text("to https://x.test/")]);
        let (joined, groups) = pieces.place();
        assert_eq!(groups.len(), 2);
        assert!(groups[0].pad_before && groups[0].pad_after);
        assert_eq!(groups[1].items, [text("https://x.test/")]);
        assert_eq!(
            joined,
            format!("go {} to {}", groups[0].token, groups[1].token)
        );
    }

    /// 大文字小文字や空白の崩れを許し、2 回目以降の同じプレースホルダは捨てること
    #[test]
    fn scan_matches_loosely_and_drops_repeats() {
        let (joined, groups) = Pieces::from_items([text("Hi "), Part::Mark("a")]).place();
        let token = groups[0].token.clone();
        let answer = format!("{} こんにちは {}", token.to_uppercase(), token);
        assert!(joined.contains(&token));
        let scan = scan(&answer, &groups);
        assert!(scan.complete());
        assert_eq!(
            scan.items,
            [text(""), Part::Mark("a"), text(" こんにちは ")]
        );
    }

    /// 1 文字崩れた綴りは、正しい綴りで見つからなかったときだけ当てること
    #[test]
    fn scan_falls_back_to_near_spelling() {
        let (_, groups) = Pieces::from_items([text("Hi "), Part::Mark("a")]).place();
        let mut broken = groups[0].token.clone();
        broken.replace_range(0..1, "Q");
        let scan = scan(&format!("やあ {broken}"), &groups);
        assert!(scan.complete());
        assert_eq!(scan.items, [text("やあ "), Part::Mark("a"), text("")]);

        // 2 文字以上違う綴りは当てない
        let scan = super::scan("やあ", &groups);
        assert!(!scan.complete());
    }
}
