//! 退避した並びから節を組み直す
//!
//! 入れ子の確認と、端の空白をタグの外へ出しながらの組み立てを行う

use std::rc::Rc;

use markup5ever_rcdom::{Handle, NodeData};

use super::Item;
use super::text::{is_html_space, is_tight_after};
use crate::htmlfile::dom::{set_children, text_node};

// ======================================================================
// 関数
// ======================================================================

/// 並びの先頭と末尾の空白を削る (訳す部分の外側の空白は `lead` と `trail` が持つ)
///
/// 空の文字は飛ばして、端に最も近い文字を削る
pub(super) fn trim_ends(items: &mut [Item]) {
    let is_blank = |item: &Item| matches!(item, Item::Text(text) if text.is_empty());
    if let Some(Item::Text(text)) = items.iter_mut().find(|item| !is_blank(item)) {
        *text = text.trim_start_matches(is_html_space).to_owned();
    }
    if let Some(Item::Text(text)) = items.iter_mut().rev().find(|item| !is_blank(item)) {
        text.truncate(text.trim_end_matches(is_html_space).len());
    }
}

/// 開始と終了のタグが正しく入れ子になっているか
pub(super) fn is_balanced(items: &[Item]) -> bool {
    let mut stack: Vec<&Handle> = Vec::new();
    for item in items {
        match item {
            Item::Open(node) => stack.push(node),
            Item::Close(node) => {
                if !stack.pop().is_some_and(|open| Rc::ptr_eq(open, node)) {
                    return false;
                }
            }
            Item::Text(_) | Item::Atomic(_) => {}
        }
    }
    stack.is_empty()
}

/// 並びから節を組み直す
///
/// インライン要素と残す節は元の節を使い回す。入れ子は `is_balanced` で確かめてから呼ぶ
/// モデルがタグの内側に入れた端の空白は、タグの外へ出す (`<a> ここ </a>` を `<a>ここ</a>` にする)
pub(super) fn build(items: Vec<Item>) -> Vec<Handle> {
    let mut stack = vec![Frame::default()];
    for item in items {
        match item {
            Item::Text(text) => {
                if let Some(frame) = stack.last_mut() {
                    frame.push_text(&text);
                }
            }
            Item::Atomic(node) => {
                if let Some(frame) = stack.last_mut() {
                    frame.push_node(node);
                }
            }
            Item::Open(node) => {
                if let Some(frame) = stack.last_mut() {
                    frame.flush();
                }
                stack.push(Frame {
                    node: Some(node),
                    ..Frame::default()
                });
            }
            Item::Close(_) => {
                if stack.len() < 2 {
                    continue;
                }
                let Some(frame) = stack.pop() else { break };
                let Some(parent) = stack.last_mut() else {
                    break;
                };
                frame.close_into(parent);
            }
        }
    }
    let Some(mut root) = stack.pop() else {
        return Vec::new();
    };
    root.soft_space = false;
    root.flush();
    root.children
}

/// 組み直し中の要素
#[derive(Default)]
struct Frame {
    /// 組み直す要素 (いちばん外側は `None`)
    node: Option<Handle>,
    /// 組み終えた子
    children: Vec<Handle>,
    /// まだ節にしていない文字
    text: String,
    /// 子のタグの外へ出した空白。後ろに文字か節が続くときだけ 1 つ置く
    soft_space: bool,
}

impl Frame {
    /// 文字を足す
    ///
    /// 外したタグの跡に空白が重なるときは 1 つにする
    fn push_text(&mut self, more: &str) {
        let more = if self.ends_with_space() {
            more.trim_start_matches(' ')
        } else {
            more
        };
        if more.is_empty() {
            return;
        }
        if std::mem::take(&mut self.soft_space)
            && !more.starts_with(is_html_space)
            && !more.starts_with(is_tight_after)
            && !self.ends_with_space()
        {
            self.text.push(' ');
        }
        self.text.push_str(more);
    }

    /// 節を足す
    fn push_node(&mut self, node: Handle) {
        self.flush();
        self.children.push(node);
    }

    /// たまった文字を節にする
    fn flush(&mut self) {
        if std::mem::take(&mut self.soft_space) && !self.ends_with_space() {
            self.text.push(' ');
        }
        if !self.text.is_empty() {
            self.children
                .push(text_node(&std::mem::take(&mut self.text)));
        }
    }

    /// 末尾が空白か (何も無ければ空白とみなし、先頭に空白を置かない)
    fn ends_with_space(&self) -> bool {
        if !self.text.is_empty() {
            return self.text.ends_with(is_html_space);
        }
        match self.children.last().map(|node| &node.data) {
            None => true,
            Some(NodeData::Text { contents }) => contents.borrow().ends_with(is_html_space),
            Some(_) => false,
        }
    }

    /// 要素を閉じて親へ足す。端の空白はタグの外へ出す
    fn close_into(mut self, parent: &mut Self) {
        let Some(node) = self.node.take() else {
            return;
        };
        let kept = self.text.trim_end_matches(is_html_space).len();
        let trailing = kept < self.text.len();
        self.text.truncate(kept);
        self.soft_space = false;
        self.flush();
        let first_text = self.children.first().and_then(|first| match &first.data {
            NodeData::Text { contents } => Some(contents.borrow().to_string()),
            _ => None,
        });
        let trimmed = first_text
            .as_deref()
            .map(|text| text.trim_start_matches(is_html_space))
            .filter(|trimmed| {
                first_text
                    .as_ref()
                    .is_some_and(|text| trimmed.len() < text.len())
            });
        let leading = trimmed.is_some();
        match trimmed {
            Some("") => {
                self.children.remove(0);
            }
            Some(trimmed) => self.children[0] = text_node(trimmed),
            None => {}
        }
        set_children(&node, self.children);
        if leading && !parent.ends_with_space() {
            parent.text.push(' ');
        }
        parent.push_node(node);
        parent.soft_space = trailing;
    }
}
