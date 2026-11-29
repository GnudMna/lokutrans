//! Word 文書の XML 部品を、元の綴りを保ったまま木に読み書きする
//!
//! 属性・文字・コメントは元の綴りのまま持ち、手を加えなければ読み込んだ内容と同じバイト列に戻る
//! 名前空間は解決せず、接頭辞付きの名前で比べる

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

// ======================================================================
// 定数
// ======================================================================

/// 読み込む要素の入れ子の上限。これより深い部品は読まない
const MAX_DEPTH: usize = 512;

// ======================================================================
// 型
// ======================================================================

/// 要素
pub struct Element {
    /// 接頭辞付きの名前 (`w:p` など)
    pub name: String,
    /// 名前のあとから `>` (または `/>`) の前までの、元の綴りの属性
    pub attrs: String,
    /// 子の節
    pub children: RefCell<Vec<Node>>,
    /// 空要素 (`<w:tab/>`) として書かれていた
    empty: bool,
}

/// 木の節
#[derive(Clone)]
pub enum Node {
    /// 要素
    Element(Rc<Element>),
    /// 文字 (文字参照を解かない元の綴り)
    Text(String),
    /// コメント・処理命令・CDATA など、そのまま書き戻す部分
    Raw(String),
}

/// 読み込んだ XML 部品
pub struct Part {
    /// ルート要素の前 (XML 宣言など)
    prolog: String,
    /// ルート要素
    pub root: Rc<Element>,
    /// ルート要素のあと
    epilog: String,
}

/// 書き出すときに要素を差し替える表 (要素の指す先 → 代わりに書く節)
pub type Replacements = HashMap<*const Element, Vec<Node>>;

/// 読み込み中の開いた要素
struct Open {
    /// 名前
    name: String,
    /// 元の綴りの属性
    attrs: String,
    /// 読み終えた子
    children: Vec<Node>,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl Element {
    /// 子を持つ要素を作る
    ///
    /// # Arguments
    /// * `name` - 接頭辞付きの名前
    /// * `attrs` - 元の綴りの属性 (先頭に空白を含める)
    /// * `children` - 子の節
    ///
    /// # Returns
    /// * `Rc<Element>` - 作った要素
    #[must_use]
    pub fn new(name: impl Into<String>, attrs: impl Into<String>, children: Vec<Node>) -> Rc<Self> {
        Rc::new(Self {
            name: name.into(),
            attrs: attrs.into(),
            children: RefCell::new(children),
            empty: false,
        })
    }

    /// 空要素 (`<w:numId w:val="0"/>` など) を作る
    ///
    /// # Arguments
    /// * `name` - 接頭辞付きの名前
    /// * `attrs` - 元の綴りの属性 (先頭に空白を含める)
    ///
    /// # Returns
    /// * `Rc<Element>` - 作った要素
    #[must_use]
    pub fn leaf(name: impl Into<String>, attrs: impl Into<String>) -> Rc<Self> {
        Rc::new(Self {
            name: name.into(),
            attrs: attrs.into(),
            children: RefCell::new(Vec::new()),
            empty: true,
        })
    }

    /// 子の要素を元の順に返す
    ///
    /// # Arguments
    /// * `self` - 要素
    ///
    /// # Returns
    /// * `Vec<Rc<Element>>` - 文字・コメントを除いた子
    #[must_use]
    pub fn child_elements(&self) -> Vec<Rc<Self>> {
        self.children
            .borrow()
            .iter()
            .filter_map(|node| match node {
                Node::Element(element) => Some(Rc::clone(element)),
                Node::Text(_) | Node::Raw(_) => None,
            })
            .collect()
    }

    /// 属性の値を返す
    ///
    /// # Arguments
    /// * `self` - 要素
    /// * `name` - 接頭辞付きの属性名
    ///
    /// # Returns
    /// * `Option<String>` - 文字参照を解いた値。無ければ `None`
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<String> {
        attributes(&self.attrs)
            .into_iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| decode(value))
    }

    /// 子の文字をつないで返す (文字参照を解く)
    ///
    /// # Arguments
    /// * `self` - 要素
    ///
    /// # Returns
    /// * `String` - 直下の文字をつないだもの
    #[must_use]
    pub fn text(&self) -> String {
        self.children
            .borrow()
            .iter()
            .filter_map(|node| match node {
                Node::Text(raw) => Some(decode(raw)),
                Node::Element(_) | Node::Raw(_) => None,
            })
            .collect()
    }
}

impl Part {
    /// XML を木に読み込む
    ///
    /// # Arguments
    /// * `text` - XML の全体
    ///
    /// # Returns
    /// * `Option<Part>` - 読めなければ `None` (タグの対応が崩れている、ルート要素が 1 つでない、入れ子が深すぎる)
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut prolog = String::new();
        let mut epilog = String::new();
        let mut root: Option<Rc<Element>> = None;
        let mut stack: Vec<Open> = Vec::new();
        let mut pos = 0;
        while pos < text.len() {
            let rest = &text[pos..];
            if !rest.starts_with('<') {
                let end = rest.find('<').map_or(text.len(), |offset| pos + offset);
                let raw = &text[pos..end];
                match stack.last_mut() {
                    Some(open) => open.children.push(Node::Text(raw.to_owned())),
                    None if root.is_none() => prolog.push_str(raw),
                    None => epilog.push_str(raw),
                }
                pos = end;
                continue;
            }
            let special = [
                ("<?", "?>"),
                ("<!--", "-->"),
                ("<![CDATA[", "]]>"),
                ("<!", ">"),
            ]
            .into_iter()
            .find(|(open, _)| rest.starts_with(open));
            if let Some((open, close)) = special {
                let end = pos + open.len() + rest[open.len()..].find(close)? + close.len();
                let raw = &text[pos..end];
                match stack.last_mut() {
                    Some(element) => element.children.push(Node::Raw(raw.to_owned())),
                    None if root.is_none() => prolog.push_str(raw),
                    None => epilog.push_str(raw),
                }
                pos = end;
                continue;
            }
            if let Some(after) = rest.strip_prefix("</") {
                let end = after.find('>')?;
                let open = stack.pop()?;
                if after[..end].trim() != open.name {
                    return None;
                }
                let element = Rc::new(Element {
                    name: open.name,
                    attrs: open.attrs,
                    children: RefCell::new(open.children),
                    empty: false,
                });
                pos += 2 + end + 1;
                if !close_into(&mut stack, &mut root, element) {
                    return None;
                }
                continue;
            }
            let (name, attrs, empty, len) = start_tag(rest)?;
            pos += len;
            if empty {
                let element = Rc::new(Element {
                    name,
                    attrs,
                    children: RefCell::new(Vec::new()),
                    empty: true,
                });
                if !close_into(&mut stack, &mut root, element) {
                    return None;
                }
            } else {
                if stack.len() >= MAX_DEPTH {
                    return None;
                }
                stack.push(Open {
                    name,
                    attrs,
                    children: Vec::new(),
                });
            }
        }
        if !stack.is_empty() {
            return None;
        }
        Some(Self {
            prolog,
            root: root?,
            epilog,
        })
    }

    /// 木を XML に書き出す
    ///
    /// `replacements` にある要素は、その要素の代わりに表の節を書く
    ///
    /// # Arguments
    /// * `self` - 部品
    /// * `replacements` - 差し替える要素
    ///
    /// # Returns
    /// * `String` - XML の全体
    #[must_use]
    pub fn serialize(&self, replacements: &Replacements) -> String {
        let mut out = String::with_capacity(self.prolog.len() + self.epilog.len() + 4096);
        out.push_str(&self.prolog);
        write_element(&mut out, &self.root, replacements);
        out.push_str(&self.epilog);
        out
    }
}

/// 節の並びを XML に書き出す
///
/// # Arguments
/// * `out` - 書き足す先
/// * `nodes` - 節の並び
/// * `replacements` - 差し替える要素
pub fn write_nodes(out: &mut String, nodes: &[Node], replacements: &Replacements) {
    for node in nodes {
        match node {
            Node::Element(element) => write_element(out, element, replacements),
            Node::Text(raw) | Node::Raw(raw) => out.push_str(raw),
        }
    }
}

/// 元の綴りの属性を (名前, 文字参照を解く前の値) に分ける
///
/// # Arguments
/// * `attrs` - 元の綴りの属性
///
/// # Returns
/// * `Vec<(&str, &str)>` - 属性の並び。崩れた部分から先は含めない
pub fn attributes(attrs: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let Some(eq) = rest.find('=') else {
            return out;
        };
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|ch| matches!(ch, '"' | '\'')) else {
            return out;
        };
        let Some(len) = after[1..].find(quote) else {
            return out;
        };
        out.push((name, &after[1..=len]));
        rest = &after[len + 2..];
    }
}

/// 文字参照を解く
///
/// 定義済みの 5 つと数値の文字参照を解き、それ以外はそのまま残す
///
/// # Arguments
/// * `raw` - 元の綴り
///
/// # Returns
/// * `String` - 解いた文字
#[must_use]
pub fn decode(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.bytes().take(12).position(|byte| byte == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..semi];
        let resolved = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .map_or_else(
                    || {
                        name.strip_prefix('#')
                            .and_then(|digits| digits.parse().ok())
                    },
                    |hex| u32::from_str_radix(hex, 16).ok(),
                )
                .and_then(char::from_u32),
        };
        if let Some(ch) = resolved {
            out.push(ch);
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// 文字を XML の文字として書ける綴りにする
///
/// `&` `<` `>` を文字参照にし、XML に書けない制御文字は除く
///
/// # Arguments
/// * `text` - 文字
///
/// # Returns
/// * `String` - XML の綴り
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(ch),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// 要素を XML に書き出して文字列で返す (書式の比較に使う)
///
/// # Arguments
/// * `element` - 要素
///
/// # Returns
/// * `String` - XML の綴り
#[must_use]
pub fn to_xml(element: &Rc<Element>) -> String {
    let mut out = String::new();
    write_element(&mut out, element, &Replacements::new());
    out
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 閉じた要素を親の子にする。親が無ければルートにする
///
/// ルートが既にあれば `false` を返す
fn close_into(stack: &mut [Open], root: &mut Option<Rc<Element>>, element: Rc<Element>) -> bool {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(Node::Element(element));
        return true;
    }
    if root.is_some() {
        return false;
    }
    *root = Some(element);
    true
}

/// 開始タグを読む
///
/// 返り値は (名前, 元の綴りの属性, 空要素か, タグの長さ)。引用符の中の `>` は読み飛ばす
fn start_tag(rest: &str) -> Option<(String, String, bool, usize)> {
    let body = &rest[1..];
    let name_len = body
        .find(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
        .unwrap_or(body.len());
    if name_len == 0 {
        return None;
    }
    let mut quote: Option<char> = None;
    for (offset, ch) in body[name_len..].char_indices() {
        let offset = name_len + offset;
        match (quote, ch) {
            (Some(open), _) if ch == open => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => {
                let empty = body[..offset].ends_with('/');
                let attrs_end = if empty { offset - 1 } else { offset };
                if attrs_end < name_len {
                    return None;
                }
                return Some((
                    body[..name_len].to_owned(),
                    body[name_len..attrs_end].to_owned(),
                    empty,
                    1 + offset + 1,
                ));
            }
            (Some(_) | None, _) => {}
        }
    }
    None
}

/// 要素を書き出す。差し替える要素は表の節を書く
fn write_element(out: &mut String, element: &Rc<Element>, replacements: &Replacements) {
    if let Some(nodes) = replacements.get(&Rc::as_ptr(element)) {
        write_nodes(out, nodes, replacements);
        return;
    }
    let children = element.children.borrow();
    if element.empty && children.is_empty() {
        let _ = write!(out, "<{}{}/>", element.name, element.attrs);
        return;
    }
    let _ = write!(out, "<{}{}>", element.name, element.attrs);
    write_nodes(out, &children, replacements);
    let _ = write!(out, "</{}>", element.name);
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 手を加えなければ元と同じ綴りで書き出すこと
    #[test]
    fn round_trips_unchanged() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w:document xmlns:w=\"urn:w\"><!-- note --><w:body><w:p w:rsidR=\"00A1\"><w:r><w:t xml:space=\"preserve\"> a &amp; b </w:t></w:r><w:r><w:tab/></w:r></w:p><w:sectPr a='x>y' /></w:body></w:document>";
        let part = Part::parse(xml).expect("parse");
        assert_eq!(part.serialize(&Replacements::new()), xml);
    }

    /// タグの対応が崩れた XML とルートが 2 つの XML は読まないこと
    #[test]
    fn rejects_malformed() {
        assert!(Part::parse("<a><b></a></b>").is_none());
        assert!(Part::parse("<a></a><b/>").is_none());
        assert!(Part::parse("<a>").is_none());
        assert!(Part::parse("text only").is_none());
        assert!(Part::parse("<a x=\"1></a>").is_none());
    }

    /// 属性の値と文字の文字参照を解くこと
    #[test]
    fn reads_attributes_and_text() {
        let part = Part::parse("<a w:val = 'x &amp; y' b=\"2\">1 &lt; 2 &#x41;&#66; &bogus; &</a>")
            .expect("parse");
        assert_eq!(part.root.attr("w:val").as_deref(), Some("x & y"));
        assert_eq!(part.root.attr("b").as_deref(), Some("2"));
        assert_eq!(part.root.attr("c"), None);
        assert_eq!(part.root.text(), "1 < 2 AB &bogus; &");
    }

    /// 書けない文字を除き、`&` `<` `>` を文字参照にすること
    #[test]
    fn escapes_text() {
        assert_eq!(escape("a<b>&c\u{1}\u{b}d\te"), "a&lt;b&gt;&amp;cd\te");
    }

    /// 表にある要素は差し替えて書き出すこと
    #[test]
    fn serialize_applies_replacements() {
        let part = Part::parse("<a><b>x</b><c/></a>").expect("parse");
        let b = part.root.child_elements()[0].clone();
        let mut replacements = Replacements::new();
        replacements.insert(
            Rc::as_ptr(&b),
            vec![
                Node::Element(Element::new("d", "", vec![Node::Text("y".to_owned())])),
                Node::Raw("<!--z-->".to_owned()),
            ],
        );
        assert_eq!(part.serialize(&replacements), "<a><d>y</d><!--z--><c/></a>");
    }
}
