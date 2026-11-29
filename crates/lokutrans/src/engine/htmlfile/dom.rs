//! HTML / XHTML の解析と直列化
//!
//! HTML は html5ever、XHTML は xml5ever で `RcDom` へ読み込む
//! 直列化は `<template>` の中身と DOCTYPE の識別子を保つよう自前で木をたどり、
//! 保存前に文字コードの宣言を UTF-8 へ、ルートの言語を訳文の言語へ書き換える

use std::cell::RefCell;
use std::fmt::Write as _;
use std::io;
use std::rc::Rc;

use html5ever::serialize::{Serialize, Serializer, TraversalScope};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Prefix, QualName, ns};
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom};

// ======================================================================
// 定数
// ======================================================================

/// XML の `xml:` 接頭辞の名前空間
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// HTML の空要素 (XHTML でも `<br />` のように閉じる)
const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

// ======================================================================
// 型
// ======================================================================

/// 文書の書式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// HTML (`.html` `.htm`、MHTML の中身)
    Html,
    /// XHTML (`.xhtml` `.xht`)。XML として読み書きする
    Xml,
}

/// 読み込んだ文書
pub struct Page {
    /// 文書の木
    dom: RcDom,
    /// 読み書きの書式
    syntax: Syntax,
}

/// `RcDom` の節を `<template>` の中身ごと直列化する包み
struct Tree(Handle);

/// 直列化の手順
enum Step {
    /// 節を書き出す
    Open(Handle),
    /// 要素を閉じる
    Close(QualName),
}

// ======================================================================
// パブリック関数
// ======================================================================

impl Page {
    /// 文字列を文書の木にする
    ///
    /// どちらの書式でも、壊れた入力は仕様どおりに補って読む (失敗しない)
    ///
    /// # Arguments
    /// * `text` - 文書の本文
    /// * `syntax` - 読み込む書式
    ///
    /// # Returns
    /// * `Page` - 読み込んだ文書
    #[must_use]
    pub fn parse(text: &str, syntax: Syntax) -> Self {
        let dom = match syntax {
            Syntax::Html => {
                html5ever::parse_document(RcDom::default(), html5ever::ParseOpts::default())
                    .one(text)
            }
            Syntax::Xml => xml5ever::driver::parse_document(
                RcDom::default(),
                xml5ever::driver::XmlParseOpts::default(),
            )
            .one(text),
        };
        Self { dom, syntax }
    }

    /// 文書の根の節を返す
    ///
    /// # Arguments
    /// * `self` - 文書
    ///
    /// # Returns
    /// * `&Handle` - `Document` の節
    #[must_use]
    pub const fn document(&self) -> &Handle {
        &self.dom.document
    }

    /// 文書を文字列に戻す
    ///
    /// # Arguments
    /// * `self` - 文書
    ///
    /// # Returns
    /// * `String` - 直列化した本文
    #[must_use]
    pub fn serialize(&self) -> String {
        let mut out = Vec::new();
        for child in self.dom.document.children.borrow().iter() {
            match &child.data {
                NodeData::Doctype {
                    name,
                    public_id,
                    system_id,
                } => {
                    out.extend_from_slice(doctype(name, public_id, system_id).as_bytes());
                    out.push(b'\n');
                }
                NodeData::ProcessingInstruction { target, contents } => {
                    out.extend_from_slice(format!("<?{target} {contents}?>\n").as_bytes());
                }
                _ => match self.syntax {
                    Syntax::Html => {
                        // Vec への書き込みは失敗しない
                        let _ = html5ever::serialize::serialize(
                            &mut out,
                            &Tree(Rc::clone(child)),
                            html5ever::serialize::SerializeOpts {
                                traversal_scope: TraversalScope::IncludeNode,
                                ..Default::default()
                            },
                        );
                    }
                    Syntax::Xml => write_xml(&mut out, child),
                },
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// 文字コードの宣言を UTF-8 に書き換える
    ///
    /// `<meta charset>`・`http-equiv` の `content`・XML 宣言の `encoding` を直す
    /// HTML で `<meta>` の宣言が無ければ `<head>` の先頭に `<meta charset="utf-8">` を足す
    ///
    /// # Arguments
    /// * `self` - 文書
    pub fn declare_utf8(&self) {
        let mut declared = false;
        for meta in elements(&self.dom.document)
            .into_iter()
            .filter(|node| is_html(node, "meta"))
        {
            if attr(&meta, "charset").is_some() {
                set_attr(&meta, plain_name("charset"), "utf-8");
                declared = true;
            }
            let is_content_type = attr(&meta, "http-equiv")
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("content-type"));
            if is_content_type && let Some(content) = attr(&meta, "content") {
                set_attr(&meta, plain_name("content"), &utf8_content_type(&content));
                declared = true;
            }
        }
        if self.syntax == Syntax::Xml {
            self.rewrite_xml_declaration();
        } else if !declared && let Some(head) = find(&self.dom.document, "head") {
            let meta = element("meta", vec![(plain_name("charset"), "utf-8")]);
            insert_child(&head, 0, meta);
        }
    }

    /// ルートの要素の言語を書き換える
    ///
    /// `lang` と `xml:lang` のうちあるものを書き換え、どちらも無ければ `lang` を足す
    ///
    /// # Arguments
    /// * `self` - 文書
    /// * `language` - 言語コード (`ja` / `en`)
    pub fn set_language(&self, language: &str) {
        let Some(root) = root_element(&self.dom.document) else {
            return;
        };
        let NodeData::Element { attrs, .. } = &root.data else {
            return;
        };
        let mut attrs = attrs.borrow_mut();
        let mut found = false;
        for attribute in attrs.iter_mut() {
            let local = &*attribute.name.local;
            let is_lang = local == "lang"
                && (attribute.name.ns == ns!() || attribute.name.prefix.as_deref() == Some("xml"));
            if is_lang {
                attribute.value = StrTendril::from_slice(language);
                found = true;
            }
        }
        if !found {
            attrs.push(Attribute {
                name: plain_name("lang"),
                value: StrTendril::from_slice(language),
            });
        }
    }

    /// `<head>` の先頭に `<base href>` を足す (既にあれば足さない)
    ///
    /// MHTML の原文と訳文を枠に並べるとき、相対パスの画像や CSS を元の URL で引くために使う
    ///
    /// # Arguments
    /// * `self` - 文書
    /// * `href` - 基準の URL
    pub fn insert_base(&self, href: &str) {
        if find(&self.dom.document, "base").is_some() {
            return;
        }
        if let Some(head) = find(&self.dom.document, "head") {
            let base = element("base", vec![(plain_name("href"), href)]);
            insert_child(&head, 0, base);
        }
    }

    /// `<title>` の文字列を返す
    ///
    /// # Arguments
    /// * `self` - 文書
    ///
    /// # Returns
    /// * `Option<String>` - 空白を詰めたタイトル。無いか空なら `None`
    #[must_use]
    pub fn title(&self) -> Option<String> {
        let title = find(&self.dom.document, "title")?;
        let text: String = title
            .children
            .borrow()
            .iter()
            .filter_map(|child| match &child.data {
                NodeData::Text { contents } => Some(contents.borrow().to_string()),
                _ => None,
            })
            .collect();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then_some(text)
    }

    /// XML 宣言の `encoding` を UTF-8 にする
    fn rewrite_xml_declaration(&self) {
        let mut children = self.dom.document.children.borrow_mut();
        for child in children.iter_mut() {
            let NodeData::ProcessingInstruction { target, contents } = &child.data else {
                continue;
            };
            if &**target != "xml" {
                continue;
            }
            let Some(rewritten) = utf8_xml_declaration(contents) else {
                continue;
            };
            let node = Node::new(NodeData::ProcessingInstruction {
                target: target.clone(),
                contents: StrTendril::from_slice(&rewritten),
            });
            node.parent.set(child.parent.take());
            *child = node;
        }
    }
}

impl Serialize for Tree {
    fn serialize<S>(&self, serializer: &mut S, traversal_scope: TraversalScope) -> io::Result<()>
    where
        S: Serializer,
    {
        let mut steps: Vec<Step> = match traversal_scope {
            TraversalScope::IncludeNode => vec![Step::Open(Rc::clone(&self.0))],
            TraversalScope::ChildrenOnly(_) => children_of(&self.0)
                .into_iter()
                .rev()
                .map(Step::Open)
                .collect(),
        };
        while let Some(step) = steps.pop() {
            match step {
                Step::Open(node) => match &node.data {
                    NodeData::Element { name, attrs, .. } => {
                        serializer.start_elem(
                            name.clone(),
                            attrs
                                .borrow()
                                .iter()
                                .map(|attribute| (&attribute.name, &attribute.value[..])),
                        )?;
                        steps.push(Step::Close(name.clone()));
                        steps.extend(children_of(&node).into_iter().rev().map(Step::Open));
                    }
                    NodeData::Doctype { name, .. } => serializer.write_doctype(name)?,
                    NodeData::Text { contents } => serializer.write_text(&contents.borrow())?,
                    NodeData::Comment { contents } => serializer.write_comment(contents)?,
                    NodeData::ProcessingInstruction { target, contents } => {
                        serializer.write_processing_instruction(target, contents)?;
                    }
                    NodeData::Document => {
                        steps.extend(children_of(&node).into_iter().rev().map(Step::Open));
                    }
                },
                Step::Close(name) => serializer.end_elem(name)?,
            }
        }
        Ok(())
    }
}

/// HTML の名前空間にある、指定した名前の要素か
///
/// # Arguments
/// * `node` - 調べる節
/// * `local` - 要素名 (小文字)
///
/// # Returns
/// * `bool` - 一致すれば `true`
#[must_use]
pub fn is_html(node: &Handle, local: &str) -> bool {
    matches!(&node.data, NodeData::Element { name, .. } if name.ns == ns!(html) && &*name.local == local)
}

/// 名前空間の無い属性の値を返す
///
/// # Arguments
/// * `node` - 要素
/// * `local` - 属性名 (小文字)
///
/// # Returns
/// * `Option<String>` - 値。要素でないか属性が無ければ `None`
#[must_use]
pub fn attr(node: &Handle, local: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|attribute| attribute.name.ns == ns!() && &*attribute.name.local == local)
        .map(|attribute| attribute.value.to_string())
}

/// 属性の値を書き換える (無ければ足す)
///
/// # Arguments
/// * `node` - 要素
/// * `name` - 属性名
/// * `value` - 新しい値
pub fn set_attr(node: &Handle, name: QualName, value: &str) {
    let NodeData::Element { attrs, .. } = &node.data else {
        return;
    };
    let mut attrs = attrs.borrow_mut();
    match attrs.iter_mut().find(|attribute| attribute.name == name) {
        Some(attribute) => attribute.value = StrTendril::from_slice(value),
        None => attrs.push(Attribute {
            name,
            value: StrTendril::from_slice(value),
        }),
    }
}

/// 名前空間の無い属性名を作る
///
/// # Arguments
/// * `local` - 属性名
///
/// # Returns
/// * `QualName` - 属性名
#[must_use]
pub fn plain_name(local: &str) -> QualName {
    QualName::new(None::<Prefix>, ns!(), LocalName::from(local))
}

/// 節の子 (`<template>` なら中身の子) を返す
///
/// # Arguments
/// * `node` - 節
///
/// # Returns
/// * `Vec<Handle>` - 子の並び
#[must_use]
pub fn children_of(node: &Handle) -> Vec<Handle> {
    if let NodeData::Element {
        template_contents, ..
    } = &node.data
        && let Some(contents) = template_contents.borrow().as_ref()
    {
        return contents.children.borrow().clone();
    }
    node.children.borrow().clone()
}

/// 子の並びを差し替え、親の印を付け直す
///
/// # Arguments
/// * `parent` - 親の節
/// * `children` - 新しい子の並び
pub fn set_children(parent: &Handle, children: Vec<Handle>) {
    for child in &children {
        child.parent.set(Some(Rc::downgrade(parent)));
    }
    *parent.children.borrow_mut() = children;
}

/// 文字の節を作る
///
/// # Arguments
/// * `text` - 文字列
///
/// # Returns
/// * `Handle` - 新しい節
#[must_use]
pub fn text_node(text: &str) -> Handle {
    Node::new(NodeData::Text {
        contents: RefCell::new(StrTendril::from_slice(text)),
    })
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 文書の要素をすべて、文書順で返す (`<template>` の中身は含めない)
fn elements(root: &Handle) -> Vec<Handle> {
    let mut found = Vec::new();
    let mut stack = vec![Rc::clone(root)];
    while let Some(node) = stack.pop() {
        if matches!(node.data, NodeData::Element { .. }) {
            found.push(Rc::clone(&node));
        }
        stack.extend(node.children.borrow().iter().rev().cloned());
    }
    found
}

/// 指定した名前の最初の HTML 要素を返す
fn find(root: &Handle, local: &str) -> Option<Handle> {
    elements(root).into_iter().find(|node| is_html(node, local))
}

/// 文書の最初の要素 (`<html>`) を返す
fn root_element(document: &Handle) -> Option<Handle> {
    document
        .children
        .borrow()
        .iter()
        .find(|child| matches!(child.data, NodeData::Element { .. }))
        .cloned()
}

/// HTML の要素を作る
fn element(local: &str, attrs: Vec<(QualName, &str)>) -> Handle {
    Node::new(NodeData::Element {
        name: QualName::new(None, ns!(html), LocalName::from(local)),
        attrs: RefCell::new(
            attrs
                .into_iter()
                .map(|(name, value)| Attribute {
                    name,
                    value: StrTendril::from_slice(value),
                })
                .collect(),
        ),
        template_contents: RefCell::new(None),
        mathml_annotation_xml_integration_point: false,
    })
}

/// 子を指定した位置へ差し込む
fn insert_child(parent: &Handle, index: usize, child: Handle) {
    child.parent.set(Some(Rc::downgrade(parent)));
    let mut children = parent.children.borrow_mut();
    let index = index.min(children.len());
    children.insert(index, child);
}

/// XML として節を書き出す
///
/// 要素と接頭辞付きの属性 (`epub:type` など) の名前空間は、まだ宣言されていなければその要素で宣言する
/// HTML の空要素以外は `<p></p>` のように閉じタグを書き、HTML として読まれても崩れないようにする
fn write_xml(out: &mut Vec<u8>, root: &Handle) {
    enum XmlStep {
        Open(Handle),
        Close(String, usize),
    }
    let mut bindings: Vec<(Option<String>, String)> = vec![
        (None, String::new()),
        (Some("xml".to_owned()), XML_NAMESPACE.to_owned()),
    ];
    let mut steps = vec![XmlStep::Open(Rc::clone(root))];
    while let Some(step) = steps.pop() {
        let node = match step {
            XmlStep::Close(name, added) => {
                out.extend_from_slice(format!("</{name}>").as_bytes());
                bindings.truncate(bindings.len() - added);
                continue;
            }
            XmlStep::Open(node) => node,
        };
        match &node.data {
            NodeData::Element { name, attrs, .. } => {
                let before = bindings.len();
                let mut declarations = String::new();
                let attrs = attrs.borrow();
                let attrs: Vec<_> = attrs
                    .iter()
                    .filter(|attribute| {
                        attribute.name.prefix.as_deref() != Some("xmlns")
                            && !(attribute.name.prefix.is_none()
                                && &*attribute.name.local == "xmlns")
                    })
                    .collect();
                let mut wanted = vec![(name.prefix.as_deref(), &*name.ns)];
                wanted.extend(attrs.iter().filter_map(|attribute| {
                    attribute
                        .name
                        .prefix
                        .as_deref()
                        .map(|prefix| (Some(prefix), &*attribute.name.ns))
                }));
                for (prefix, namespace) in wanted {
                    let bound = bindings
                        .iter()
                        .rev()
                        .find(|(key, _)| key.as_deref() == prefix)
                        .map(|(_, value)| value.as_str());
                    if bound != Some(namespace) {
                        bindings.push((prefix.map(str::to_owned), namespace.to_owned()));
                        let declared = prefix
                            .map_or_else(|| "xmlns".to_owned(), |prefix| format!("xmlns:{prefix}"));
                        let _ = write!(
                            declarations,
                            " {declared}=\"{}\"",
                            escape_xml(namespace, true)
                        );
                    }
                }
                let qualified = qualified_name(name.prefix.as_deref(), &name.local);
                out.extend_from_slice(format!("<{qualified}{declarations}").as_bytes());
                for attribute in attrs {
                    let attr_name =
                        qualified_name(attribute.name.prefix.as_deref(), &attribute.name.local);
                    out.extend_from_slice(
                        format!(" {attr_name}=\"{}\"", escape_xml(&attribute.value, true))
                            .as_bytes(),
                    );
                }
                let children = children_of(&node);
                let added = bindings.len() - before;
                let self_closing = name.ns != ns!(html) || VOID_TAGS.contains(&&*name.local);
                if children.is_empty() && self_closing {
                    out.extend_from_slice(b" />");
                    bindings.truncate(before);
                } else {
                    out.push(b'>');
                    steps.push(XmlStep::Close(qualified, added));
                    steps.extend(children.into_iter().rev().map(XmlStep::Open));
                }
            }
            NodeData::Text { contents } => {
                out.extend_from_slice(escape_xml(&contents.borrow(), false).as_bytes());
            }
            NodeData::Comment { contents } => {
                out.extend_from_slice(format!("<!--{contents}-->").as_bytes());
            }
            NodeData::ProcessingInstruction { target, contents } => {
                out.extend_from_slice(format!("<?{target} {contents}?>").as_bytes());
            }
            NodeData::Doctype { .. } => {}
            NodeData::Document => {
                steps.extend(children_of(&node).into_iter().rev().map(XmlStep::Open));
            }
        }
    }
}

/// 接頭辞付きの名前を返す
fn qualified_name(prefix: Option<&str>, local: &str) -> String {
    prefix.map_or_else(|| local.to_owned(), |prefix| format!("{prefix}:{local}"))
}

/// XML の本文と属性値に使えるよう文字参照にする
///
/// ノーブレークスペースは見分けやすいよう `&#160;` にする
fn escape_xml(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\u{a0}' => out.push_str("&#160;"),
            _ => out.push(ch),
        }
    }
    out
}

/// DOCTYPE を公開識別子・システム識別子ごと書き出す
///
/// 識別子を落とすと、古い DOCTYPE のページが互換モードの表示に変わるため保つ
fn doctype(name: &str, public_id: &str, system_id: &str) -> String {
    let mut out = format!("<!DOCTYPE {name}");
    if !public_id.is_empty() {
        let _ = write!(out, " PUBLIC \"{public_id}\"");
        if !system_id.is_empty() {
            let _ = write!(out, " \"{system_id}\"");
        }
    } else if !system_id.is_empty() {
        let _ = write!(out, " SYSTEM \"{system_id}\"");
    }
    out.push('>');
    out
}

/// `content` の `charset` を UTF-8 にした値を返す
fn utf8_content_type(content: &str) -> String {
    let mime = content.split(';').next().unwrap_or("text/html").trim();
    let mime = if mime.is_empty() { "text/html" } else { mime };
    format!("{mime}; charset=utf-8")
}

/// XML 宣言の中身の `encoding` を UTF-8 にした値を返す (`encoding` が無ければ `None`)
fn utf8_xml_declaration(contents: &str) -> Option<String> {
    let at = contents.find("encoding")?;
    let rest = &contents[at + "encoding".len()..];
    let eq = rest.find('=')?;
    let after_eq = &rest[eq + 1..];
    let quote_at = after_eq.find(['"', '\''])?;
    let quote = after_eq[quote_at..].chars().next()?;
    let value_start = quote_at + 1;
    let value_end = value_start + after_eq[value_start..].find(quote)?;
    let start = at + "encoding".len() + eq + 1;
    Some(format!(
        "{}{}UTF-8{}",
        &contents[..start],
        &after_eq[..value_start],
        &after_eq[value_end..]
    ))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// `<template>` の中身と DOCTYPE の識別子を保って書き出すこと
    #[test]
    fn serialize_keeps_template_and_doctype() {
        let html = concat!(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">",
            "<html><head><template><p>t</p></template></head><body><p>a &amp; b</p></body></html>"
        );
        let out = Page::parse(html, Syntax::Html).serialize();
        assert!(out.starts_with(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">\n"
        ));
        assert!(out.contains("<template><p>t</p></template>"));
        assert!(out.contains("<p>a &amp; b</p>"));
    }

    /// 文字コードの宣言を UTF-8 に書き換え、無ければ足すこと
    #[test]
    fn declare_utf8_rewrites_or_inserts_meta() {
        let page = Page::parse(
            "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=Shift_JIS\"></head></html>",
            Syntax::Html,
        );
        page.declare_utf8();
        assert!(
            page.serialize()
                .contains("content=\"text/html; charset=utf-8\"")
        );

        let page = Page::parse("<html><head><title>x</title></head></html>", Syntax::Html);
        page.declare_utf8();
        assert!(
            page.serialize()
                .contains("<head><meta charset=\"utf-8\"><title>")
        );
    }

    /// XHTML の XML 宣言と `xml:lang` を書き換えること
    #[test]
    fn xhtml_declaration_and_language() {
        let xhtml = concat!(
            "<?xml version=\"1.0\" encoding=\"Shift_JIS\"?>",
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\"><head><title>T</title></head>",
            "<body><p>Hi<br/></p></body></html>"
        );
        let page = Page::parse(xhtml, Syntax::Xml);
        page.declare_utf8();
        page.set_language("ja");
        let out = page.serialize();
        assert!(
            out.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"),
            "{out}"
        );
        assert!(out.contains("xml:lang=\"ja\""), "{out}");
        assert!(
            out.contains("xmlns=\"http://www.w3.org/1999/xhtml\""),
            "{out}"
        );
    }

    /// XHTML の接頭辞付きの名前空間を宣言し、空要素の書き方を HTML と両立させること
    #[test]
    fn xhtml_declares_prefixed_namespaces() {
        let xhtml = concat!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">",
            "<body><section epub:type=\"chapter\"><p>A&#160;&amp;<br/></p><div/>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">",
            "<use xlink:href=\"#a\"/></svg></section></body></html>"
        );
        let out = Page::parse(xhtml, Syntax::Xml).serialize();
        assert_eq!(
            out,
            concat!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>",
                "<section xmlns:epub=\"http://www.idpf.org/2007/ops\" epub:type=\"chapter\">",
                "<p>A&#160;&amp;<br /></p><div></div>",
                "<svg xmlns=\"http://www.w3.org/2000/svg\">",
                "<use xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"#a\" /></svg>",
                "</section></body></html>"
            )
        );
    }

    /// 言語の属性が無ければ `lang` を足し、`<base>` は 1 つだけ置くこと
    #[test]
    fn set_language_and_base() {
        let page = Page::parse("<html><head></head><body>x</body></html>", Syntax::Html);
        page.set_language("en");
        page.insert_base("https://example.com/a/");
        page.insert_base("https://example.com/b/");
        let out = page.serialize();
        assert!(
            out.starts_with(
                "<html lang=\"en\"><head><base href=\"https://example.com/a/\"></head>"
            )
        );
    }

    /// タイトルの空白を詰めて返すこと
    #[test]
    fn title_collapses_whitespace() {
        let page = Page::parse("<title>\n  A   page </title>", Syntax::Html);
        assert_eq!(page.title().as_deref(), Some("A page"));
        assert_eq!(Page::parse("<p>x</p>", Syntax::Html).title(), None);
    }
}
