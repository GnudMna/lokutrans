//! HTML の本文と属性を、訳す単位に分けて訳文を戻す
//!
//! ブロック要素の中で続くインラインの並び (文字・`<a>`・`<em>` など) を 1 つの段落として訳す
//! インライン要素のタグとコード・画像などの訳さない要素はプレースホルダへ退避し、訳したあとに木を組み直す
//! 戻せなかったタグは外して訳文を使い、リンクだけが並ぶ段落は語句ごとに訳し直す
//! コードや画像などの残す部分が訳文から消えた段落は、構造を壊さないよう原文のまま残す
//! 属性は `title`・`alt`・`placeholder`・`aria-label`・`<meta name="description">` の `content` を訳す

mod rebuild;
mod scan;
mod text;

use std::rc::Rc;

use markup5ever_rcdom::Handle;

use super::dom::{plain_name, set_attr, set_children};
use crate::engine::pipeline::Outcome;
use crate::engine::placeholder::{self, Fragment, Group, Piece, Pieces, Scan};
use rebuild::{build, is_balanced, trim_ends};
use scan::{collect_attrs, collect_runs, flatten, peel};
use text::{collapse, has_word, is_html_space};

// ======================================================================
// 型
// ======================================================================

/// 訳す単位
pub enum Unit {
    /// ブロックの中のインラインの並び
    Run(Run),
    /// 要素の属性
    Attr(AttrUnit),
}

/// ブロックの中で続くインラインの並び
pub struct Run {
    /// 並びを持つ親の節
    parent: Handle,
    /// 親の子のうち、この並びが占める節 (連続している)
    nodes: Vec<Handle>,
    /// 訳文の前にそのまま置く部分 (段落の外側の空白・外側を包むタグ)
    lead: Vec<Item>,
    /// 訳文の後ろにそのまま置く部分
    trail: Vec<Item>,
    /// プレースホルダごとの退避した並び
    groups: Vec<Group<Item>>,
    /// 訳す部分の並び (語句ごとに訳し直すときに使う)
    slots: Vec<Slot>,
    /// 文字がすべてインライン要素の中にある (ナビのリンクの並びなど)
    labels_only: bool,
    /// プレースホルダに置き換えた、モデルへ渡す文字列
    text: String,
}

/// 訳す属性
pub struct AttrUnit {
    /// 属性を持つ要素
    element: Handle,
    /// 属性名
    name: &'static str,
    /// 空白を詰めた値
    text: String,
}

/// インラインの並びの 1 要素
#[derive(Clone)]
enum Item {
    /// 文字
    Text(String),
    /// インライン要素の開始
    Open(Handle),
    /// インライン要素の終了
    Close(Handle),
    /// 中身ごと残す節
    Atomic(Handle),
}

/// 訳す部分の並びの切れ目
enum Slot {
    /// 空白を詰めた文字
    Text(String),
    /// 退避した並び (`Run::groups` の番号)
    Group(usize),
}

impl Fragment for Item {
    fn text(text: String) -> Self {
        Self::Text(text)
    }

    fn into_text(self) -> Result<String, Self> {
        match self {
            Self::Text(text) => Ok(text),
            markup => Err(markup),
        }
    }

    fn is_blank(text: &str) -> bool {
        text.chars().all(is_html_space)
    }
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 文書から訳す単位を集める
///
/// 訳す文字の無い並びと属性は含めない。属性・本文の順に並べる
///
/// # Arguments
/// * `document` - 文書の根
///
/// # Returns
/// * `Vec<Unit>` - 訳す単位
#[must_use]
pub fn collect(document: &Handle) -> Vec<Unit> {
    let mut units: Vec<Unit> = collect_attrs(document)
        .into_iter()
        .map(Unit::Attr)
        .collect();
    units.extend(collect_runs(document).into_iter().map(Unit::Run));
    units
}

impl Unit {
    /// モデルへ渡す文字列を返す
    ///
    /// # Arguments
    /// * `self` - 訳す単位
    ///
    /// # Returns
    /// * `&str` - 訳す文字列
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Run(run) => &run.text,
            Self::Attr(unit) => &unit.text,
        }
    }

    /// 訳文を文書へ書き戻す
    ///
    /// タグをすべて戻せればそのまま書き戻す。戻せないとき、リンクだけが並ぶ段落は語句ごとの訳し直しに回し、
    /// 文の中の書式は戻せなかったタグだけを外す。コードや画像などの残す部分が欠けたら原文のまま残す
    ///
    /// # Arguments
    /// * `self` - 訳す単位
    /// * `translated` - エンジンの訳
    ///
    /// # Returns
    /// * `Outcome` - 書き戻した結果
    pub fn apply(&self, translated: &str) -> Outcome {
        let translated = translated.trim();
        match self {
            Self::Run(run) => run.apply(translated),
            Self::Attr(_) if translated.is_empty() => Outcome::Kept,
            Self::Attr(unit) => {
                set_attr(&unit.element, plain_name(unit.name), translated);
                Outcome::Translated
            }
        }
    }

    /// 語句ごとに訳し直すときにモデルへ渡す文字列を返す
    ///
    /// # Arguments
    /// * `self` - 訳す単位
    ///
    /// # Returns
    /// * `Vec<String>` - タグの間の語句 (属性では空)
    #[must_use]
    pub fn retry_texts(&self) -> Vec<String> {
        let Self::Run(run) = self else {
            return Vec::new();
        };
        run.slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Text(text) if has_word(text) => Some(text.trim().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// 語句ごとの訳を、タグを元の位置に置いたまま書き戻す
    ///
    /// # Arguments
    /// * `self` - 訳す単位
    /// * `texts` - `retry_texts` と同じ順の訳
    ///
    /// # Returns
    /// * `Outcome` - 書き戻せば `Translated`、できなければ `Kept`
    pub fn apply_retry(&self, texts: &[String]) -> Outcome {
        let Self::Run(run) = self else {
            return Outcome::Kept;
        };
        let mut texts = texts.iter();
        let mut middle = Vec::new();
        for slot in &run.slots {
            match slot {
                Slot::Text(text) if has_word(text) => {
                    let translated = texts
                        .next()
                        .map(|translated| translated.trim())
                        .filter(|translated| !translated.is_empty())
                        .unwrap_or_else(|| text.trim());
                    let before = if text.starts_with(' ') { " " } else { "" };
                    let after = if text.ends_with(' ') { " " } else { "" };
                    middle.push(Item::Text(format!("{before}{translated}{after}")));
                }
                Slot::Text(text) => middle.push(Item::Text(text.clone())),
                Slot::Group(index) => middle.extend(run.groups[*index].items.iter().cloned()),
            }
        }
        if run.splice(middle) {
            Outcome::Translated
        } else {
            Outcome::Kept
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

impl Run {
    /// インラインの並びを、モデルへ渡す文字列とプレースホルダの対応にする
    ///
    /// 訳す文字が無ければ `None` を返す
    fn new(parent: &Handle, nodes: Vec<Handle>) -> Option<Self> {
        let (lead, middle, trail) = peel(flatten(&nodes));
        let labels_only = !has_outside_word(&middle);
        let mut pieces = Pieces::from_items(middle);
        pieces.map_text(collapse);
        let has_text = pieces
            .pieces()
            .iter()
            .any(|piece| matches!(piece, Piece::Text(text) if has_word(text)));
        if !has_text {
            return None;
        }
        let mut next_group = 0;
        let slots: Vec<Slot> = pieces
            .pieces()
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => Slot::Text(text.clone()),
                Piece::Group(_) => {
                    next_group += 1;
                    Slot::Group(next_group - 1)
                }
            })
            .collect();
        let (text, placed) = pieces.place();
        Some(Self {
            parent: Rc::clone(parent),
            nodes,
            lead,
            trail,
            groups: placed,
            slots,
            labels_only,
            text,
        })
    }

    /// 訳文のプレースホルダを元の並びへ戻し、親の子を差し替える
    fn apply(&self, translated: &str) -> Outcome {
        let fallback = if self.labels_only {
            Outcome::Retry
        } else {
            Outcome::Kept
        };
        if translated.is_empty() {
            return fallback;
        }
        let scan = placeholder::scan(translated, &self.groups);
        if scan.complete() && self.splice(scan.items.clone()) {
            return Outcome::Translated;
        }
        if self.labels_only {
            return Outcome::Retry;
        }
        if self.simplify(scan).is_some_and(|items| self.splice(items)) {
            Outcome::Simplified
        } else {
            Outcome::Kept
        }
    }

    /// 戻せなかったタグを外した並びを返す
    ///
    /// 見つからないプレースホルダの要素は、開始と終了の両方を外して中身だけ残す
    /// 外しても入れ子が崩れていれば、段落の中のタグをすべて外す
    /// 残す節 (コード・画像など) や URL を含むプレースホルダが見つからなければ戻せないので `None` を返す
    fn simplify(&self, scan: Scan<Item>) -> Option<Vec<Item>> {
        let missing: Vec<&Group<Item>> = self
            .groups
            .iter()
            .zip(&scan.found)
            .filter(|(_, found)| !**found)
            .map(|(group, _)| group)
            .collect();
        let loses_content = missing.iter().any(|group| {
            group.items.iter().any(|item| match item {
                Item::Atomic(_) => true,
                Item::Text(text) => !text.chars().all(is_html_space),
                Item::Open(_) | Item::Close(_) => false,
            })
        });
        if loses_content {
            return None;
        }
        let lost: Vec<&Handle> = missing
            .iter()
            .flat_map(|group| group.items.iter())
            .filter_map(|item| match item {
                Item::Open(node) | Item::Close(node) => Some(node),
                Item::Text(_) | Item::Atomic(_) => None,
            })
            .collect();
        let mut items: Vec<Item> = scan
            .items
            .into_iter()
            .filter(|item| match item {
                Item::Open(node) | Item::Close(node) => {
                    !lost.iter().any(|lost| Rc::ptr_eq(lost, node))
                }
                Item::Text(_) | Item::Atomic(_) => true,
            })
            .collect();
        if !is_balanced(&items) {
            items.retain(|item| !matches!(item, Item::Open(_) | Item::Close(_)));
        }
        Some(items)
    }

    /// 訳す部分の並びに両端を足して組み直し、親の子を差し替える
    ///
    /// 入れ子が崩れているか、親の子が変わっていれば差し替えずに `false` を返す
    fn splice(&self, mut middle: Vec<Item>) -> bool {
        trim_ends(&mut middle);
        let items: Vec<Item> = self
            .lead
            .iter()
            .cloned()
            .chain(middle)
            .chain(self.trail.iter().cloned())
            .collect();
        if !is_balanced(&items) {
            return false;
        }
        let mut children = self.parent.children.borrow().clone();
        let Some(start) = children
            .iter()
            .position(|child| Rc::ptr_eq(child, &self.nodes[0]))
        else {
            return false;
        };
        let end = start + self.nodes.len();
        let contiguous = children.get(start..end).is_some_and(|range| {
            range
                .iter()
                .zip(&self.nodes)
                .all(|(child, node)| Rc::ptr_eq(child, node))
        });
        if !contiguous {
            return false;
        }
        children.splice(start..end, build(items));
        set_children(&self.parent, children);
        true
    }
}

/// インライン要素の外に文字や数字があるか
fn has_outside_word(items: &[Item]) -> bool {
    let mut depth = 0_usize;
    for item in items {
        match item {
            Item::Open(_) => depth += 1,
            Item::Close(_) => depth = depth.saturating_sub(1),
            Item::Text(text) if depth == 0 && has_word(text) => return true,
            Item::Text(_) | Item::Atomic(_) => {}
        }
    }
    false
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
