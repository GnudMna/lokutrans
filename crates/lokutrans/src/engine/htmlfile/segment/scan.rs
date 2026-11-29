//! HTML の木から訳す単位を集める
//!
//! 要素を扱いごと (`Role`) に分け、ブロックの中で続くインラインの並びと訳す属性を拾う

use std::rc::Rc;

use markup5ever_rcdom::{Handle, NodeData};

use super::text::{collapse, has_word, is_html_space};
use super::{AttrUnit, Item, Run};
use crate::htmlfile::dom::{attr, children_of, is_html};

// ======================================================================
// 定数
// ======================================================================

/// 段落を区切らず、タグをプレースホルダにして中身を訳すインライン要素
const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "data", "del", "dfn", "em", "font",
    "i", "ins", "label", "mark", "nobr", "q", "ruby", "s", "small", "span", "strike", "strong",
    "sub", "sup", "time", "u",
];
/// 段落を区切らず、中身ごと訳さずに残す要素
const ATOMIC_TAGS: &[&str] = &[
    "area", "audio", "canvas", "code", "embed", "iframe", "img", "input", "kbd", "map", "meter",
    "noscript", "object", "output", "picture", "progress", "samp", "script", "select", "slot",
    "style", "template", "textarea", "tt", "var", "video", "wbr",
];
/// 語として文に加わる、訳さずに残す要素 (段落の端にあっても段落から外さない)
const WORD_TAGS: &[&str] = &["code", "kbd", "samp", "tt", "var"];
/// ルビの読み。訳したルビでは落とす
const RUBY_TEXT_TAGS: &[&str] = &["rp", "rt"];
/// 段落を区切り、中を訳さない要素
const SKIPPED_TAGS: &[&str] = &["head", "listing", "plaintext", "pre", "title", "xmp"];
/// 属性を訳さない要素 (中身も見ない)
const OPAQUE_TAGS: &[&str] = &["noscript", "script", "style", "template"];
/// どの要素でも訳す属性
const GLOBAL_ATTRS: [&str; 2] = ["title", "aria-label"];
/// 訳すときに呼ぶ `class` の印 (Google 翻訳と同じ)
const NO_TRANSLATE_CLASS: &str = "notranslate";

// ======================================================================
// 型
// ======================================================================

/// 要素の扱い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// 段落を区切らずに中身を訳す
    Inline,
    /// 段落を区切らず、中身ごと残す
    Atomic,
    /// ルビの読み
    RubyText,
    /// 段落を区切り、中を別の段落として訳す
    Block,
    /// 段落を区切る改行 (`<br>`)。改行をまたいで文をつなぐと、モデルが後ろの文を落としやすい
    Break,
    /// 段落を区切り、中を訳さない
    Skipped,
}

// ======================================================================
// 関数
// ======================================================================

/// 属性を集める
pub(super) fn collect_attrs(document: &Handle) -> Vec<AttrUnit> {
    let mut units = Vec::new();
    let mut stack = vec![Rc::clone(document)];
    while let Some(node) = stack.pop() {
        if let NodeData::Element { name, .. } = &node.data {
            if name.ns != html5ever::ns!(html)
                || OPAQUE_TAGS.contains(&&*name.local)
                || is_no_translate(&node)
            {
                continue;
            }
            for attr_name in translatable_attrs(&node, &name.local) {
                if let Some(value) = attr(&node, attr_name) {
                    let text = collapse(&value).trim().to_owned();
                    if has_word(&text) {
                        units.push(AttrUnit {
                            element: Rc::clone(&node),
                            name: attr_name,
                            text,
                        });
                    }
                }
            }
        }
        stack.extend(node.children.borrow().iter().rev().cloned());
    }
    units
}

/// 要素で訳す属性の名前を返す
fn translatable_attrs(node: &Handle, local: &str) -> Vec<&'static str> {
    let mut names = GLOBAL_ATTRS.to_vec();
    match local {
        "img" | "area" => names.push("alt"),
        "input" => {
            names.push("placeholder");
            if attr(node, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("image")) {
                names.push("alt");
            }
        }
        "textarea" => names.push("placeholder"),
        "meta"
            if attr(node, "name")
                .is_some_and(|name| name.trim().eq_ignore_ascii_case("description")) =>
        {
            names.push("content");
        }
        _ => {}
    }
    names
}

/// 本文のインラインの並びを集める
pub(super) fn collect_runs(document: &Handle) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut stack = vec![Rc::clone(document)];
    while let Some(container) = stack.pop() {
        let mut pending: Vec<Handle> = Vec::new();
        let mut nested: Vec<Handle> = Vec::new();
        for child in children_of(&container) {
            match role(&child) {
                Role::Inline if has_block(&child) => {
                    flush(&container, &mut pending, &mut runs);
                    nested.push(child);
                }
                Role::Inline | Role::Atomic | Role::RubyText => pending.push(child),
                Role::Block => {
                    flush(&container, &mut pending, &mut runs);
                    nested.push(child);
                }
                Role::Break | Role::Skipped => flush(&container, &mut pending, &mut runs),
            }
        }
        flush(&container, &mut pending, &mut runs);
        stack.extend(nested.into_iter().rev());
    }
    runs
}

/// たまったインラインの並びを、訳す文字があれば段落にする
pub(super) fn flush(container: &Handle, pending: &mut Vec<Handle>, runs: &mut Vec<Run>) {
    if pending.is_empty() {
        return;
    }
    if let Some(run) = Run::new(container, std::mem::take(pending)) {
        runs.push(run);
    }
}

/// 節の扱いを決める
fn role(node: &Handle) -> Role {
    let NodeData::Element { name, .. } = &node.data else {
        return match node.data {
            NodeData::Text { .. } => Role::Inline,
            NodeData::Document => Role::Block,
            _ => Role::Atomic,
        };
    };
    if name.ns != html5ever::ns!(html) {
        return Role::Atomic;
    }
    let local = &*name.local;
    let no_translate = is_no_translate(node);
    if SKIPPED_TAGS.contains(&local) {
        Role::Skipped
    } else if local == "br" {
        Role::Break
    } else if ATOMIC_TAGS.contains(&local) {
        Role::Atomic
    } else if RUBY_TEXT_TAGS.contains(&local) {
        Role::RubyText
    } else if INLINE_TAGS.contains(&local) {
        if no_translate {
            Role::Atomic
        } else {
            Role::Inline
        }
    } else if no_translate {
        Role::Skipped
    } else {
        Role::Block
    }
}

/// `translate="no"` か `class="notranslate"` が付いた要素か
fn is_no_translate(node: &Handle) -> bool {
    attr(node, "translate").is_some_and(|value| value.trim().eq_ignore_ascii_case("no"))
        || attr(node, "class").is_some_and(|class| {
            class
                .split_ascii_whitespace()
                .any(|token| token.eq_ignore_ascii_case(NO_TRANSLATE_CLASS))
        })
}

/// インライン要素の中に、段落を区切る要素があるか
fn has_block(node: &Handle) -> bool {
    let mut stack = node.children.borrow().clone();
    while let Some(child) = stack.pop() {
        match role(&child) {
            Role::Block | Role::Break | Role::Skipped => return true,
            Role::Inline => stack.extend(child.children.borrow().iter().cloned()),
            Role::Atomic | Role::RubyText => {}
        }
    }
    false
}

/// インラインの節の並びを、文字とタグの並びに開く
///
/// ルビの中の読み (`<rt>` `<rp>`) は落とす
pub(super) fn flatten(nodes: &[Handle]) -> Vec<Item> {
    enum Visit {
        Node(Handle, bool),
        Close(Handle),
    }
    let mut items = Vec::new();
    let mut stack: Vec<Visit> = nodes
        .iter()
        .rev()
        .map(|node| Visit::Node(Rc::clone(node), false))
        .collect();
    while let Some(visit) = stack.pop() {
        let (node, in_ruby) = match visit {
            Visit::Close(node) => {
                items.push(Item::Close(node));
                continue;
            }
            Visit::Node(node, in_ruby) => (node, in_ruby),
        };
        if let NodeData::Text { contents } = &node.data {
            items.push(Item::Text(contents.borrow().to_string()));
            continue;
        }
        match role(&node) {
            Role::RubyText if in_ruby => {}
            Role::Inline => {
                let ruby = in_ruby || is_html(&node, "ruby");
                items.push(Item::Open(Rc::clone(&node)));
                stack.push(Visit::Close(Rc::clone(&node)));
                stack.extend(
                    node.children
                        .borrow()
                        .iter()
                        .rev()
                        .map(|child| Visit::Node(Rc::clone(child), ruby)),
                );
            }
            _ => items.push(Item::Atomic(node)),
        }
    }
    items
}

/// 段落の両端から、訳さずにそのまま置く部分を外す
///
/// 端の空白、端にある語でない要素 (画像・改行など)、段落全体を包むタグを外す
/// 返り値は (前に置く部分, 訳す部分, 後ろに置く部分)
pub(super) fn peel(mut items: Vec<Item>) -> (Vec<Item>, Vec<Item>, Vec<Item>) {
    let mut lead = Vec::new();
    let mut trail = Vec::new();
    loop {
        if let Some(Item::Text(text)) = items.first() {
            let kept = text.trim_start_matches(is_html_space).len();
            if kept < text.len() {
                let text = text.clone();
                let cut = text.len() - kept;
                lead.push(Item::Text(text[..cut].to_owned()));
                if kept == 0 {
                    items.remove(0);
                } else {
                    items[0] = Item::Text(text[cut..].to_owned());
                }
                continue;
            }
        }
        if let Some(Item::Text(text)) = items.last() {
            let kept = text.trim_end_matches(is_html_space).len();
            if kept < text.len() {
                let text = text.clone();
                trail.push(Item::Text(text[kept..].to_owned()));
                items.pop();
                if kept > 0 {
                    items.push(Item::Text(text[..kept].to_owned()));
                }
                continue;
            }
        }
        if matches!(items.first(), Some(Item::Atomic(node)) if !is_word(node)) {
            lead.push(items.remove(0));
            continue;
        }
        if matches!(items.last(), Some(Item::Atomic(node)) if !is_word(node)) {
            trail.extend(items.pop());
            continue;
        }
        let wraps = items.len() >= 2
            && matches!(
                (items.first(), items.last()),
                (Some(Item::Open(open)), Some(Item::Close(close))) if Rc::ptr_eq(open, close)
            );
        if wraps {
            lead.push(items.remove(0));
            trail.extend(items.pop());
            continue;
        }
        break;
    }
    trail.reverse();
    (lead, items, trail)
}

/// 語として文に加わる要素か
fn is_word(node: &Handle) -> bool {
    match &node.data {
        NodeData::Element { name, .. } => {
            (name.ns == html5ever::ns!(html) && WORD_TAGS.contains(&&*name.local))
                || name.ns == html5ever::ns!(mathml)
                || is_no_translate(node)
        }
        _ => false,
    }
}
