//! Word の段落を訳す単位に分けて、訳文を書き戻す
//!
//! 段落 (`w:p`) の中の文字 (`w:r` の `w:t`) をつないで 1 つの段落として訳す
//! 書式 (`w:rPr`) やリンクなどの囲み (`w:hyperlink` など) が段落の大半と違う部分は前後をプレースホルダで挟み、
//! タブ・画像・脚注の参照・フィールドの命令など文字でない部分はプレースホルダへ退避して、訳したあとに戻す
//! 段落内の改行 (`w:br` `w:cr`) があれば、改行の前後を別々に訳す
//! 書式を戻せなければ書式を外して訳文を使い、文字でない部分が訳文から消えた部分は原文のまま残す
//! テキストボックスの中の段落は、それを含む段落とは別の単位として訳す

use std::fmt::Write as _;
use std::rc::Rc;

use super::xml::{self, Element, Node};
use crate::engine::pipeline::Outcome;
use crate::engine::placeholder::{self, Fragment, Group, Piece, Pieces, Scan};

// ======================================================================
// 定数
// ======================================================================

/// 本文の名前空間
const MAIN_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
/// 名前空間の宣言が見つからないときの接頭辞
const DEFAULT_PREFIX: &str = "w";
/// 中の文字を訳す囲み (リンク・変更履歴の挿入・スマートタグ・単純なフィールドなど)
const WRAPPERS: [&str; 8] = [
    "hyperlink",
    "smartTag",
    "customXml",
    "ins",
    "fldSimple",
    "dir",
    "bdo",
    "moveTo",
];
/// 段落の中で捨てる要素 (文章校正の印)
const DROPPED: [&str; 1] = ["proofErr"];
/// 文字の連なりの中で捨てる要素 (任意ハイフン・前回の改ページ位置)
const DROPPED_IN_RUN: [&str; 2] = ["softHyphen", "lastRenderedPageBreak"];
/// 対訳の原文の写しにも残す、文字の連なりの中の区切り
const SPACING: [&str; 4] = ["tab", "br", "cr", "noBreakHyphen"];
/// 段落の書式 (`w:pPr`) の中で、前の改ページ (`w:pageBreakBefore`) より前に置く要素
const BEFORE_PAGE_BREAK: [&str; 3] = ["pStyle", "keepNext", "keepLines"];
/// 段落の書式 (`w:pPr`) の中で、段落番号 (`w:numPr`) より前に置く要素
const BEFORE_NUMBERING: [&str; 6] = [
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
];

// ======================================================================
// 型
// ======================================================================

/// 本文の名前空間の接頭辞
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// 接頭辞 (既定の名前空間なら空)
    prefix: String,
}

/// 訳す段落
pub struct Unit {
    /// 段落の要素
    paragraph: Rc<Element>,
    /// 本文の名前空間の接頭辞
    names: Names,
    /// 段落の書式 (`w:pPr`)
    props: Option<Rc<Element>>,
    /// 段落に出てくる書式 (囲みと `w:rPr` の組)
    styles: Vec<Style>,
    /// 段落の大半を占める書式 (`styles` の番号)
    base: usize,
    /// 文字でない部分
    atoms: Vec<Atom>,
    /// 原文の並び (対訳の原文の写しに使う)
    source: Vec<Item>,
    /// 段落内の改行で区切った部分 (先頭から)
    parts: Vec<Part>,
}

/// 段落を改行で区切った部分
enum Part {
    /// 訳さずにそのまま置く部分 (改行と、訳す文字の無い部分)
    Fixed(Vec<Item>),
    /// 訳す部分
    Line(Line),
}

/// 段落の中の、改行を含まない訳す単位
struct Line {
    /// 原文の並び (訳を使えないときに戻す)
    source: Vec<Item>,
    /// 訳文の前にそのまま置く部分
    lead: Vec<Item>,
    /// 訳文の後ろにそのまま置く部分
    trail: Vec<Item>,
    /// プレースホルダごとの退避した並び
    groups: Vec<Group<Item>>,
    /// プレースホルダに置き換えた、モデルへ渡す文字列
    text: String,
}

/// 書き戻した段落の差し替え
pub struct Rewrite {
    /// 差し替える段落の要素
    pub paragraph: Rc<Element>,
    /// 訳文だけのファイルで段落の代わりに置く節
    pub translated: Vec<Node>,
    /// 対訳のファイルで段落の代わりに置く節 (原文の写しと訳した段落)
    pub bilingual: Vec<Node>,
}

/// 文字の書式
struct Style {
    /// 外側から順の囲み (`w:hyperlink` など)
    chain: Vec<Rc<Element>>,
    /// 文字の連なりの書式 (`w:rPr`)
    props: Option<Rc<Element>>,
    /// 同じ書式か比べるための綴り
    key: String,
}

/// 文字でない部分
struct Atom {
    /// 元の節 (文字の連なりの中の部分は、同じ書式の `w:r` で包む)
    node: Node,
    /// 外側から順の囲み
    chain: Vec<Rc<Element>>,
    /// タブ・改行など、対訳の原文の写しにも残す区切り
    spacing: bool,
}

/// 段落の並びの 1 要素
#[derive(Clone)]
enum Item {
    /// 文字
    Text(String),
    /// 書式の始まり (`Unit::styles` の番号)
    Open(usize),
    /// 書式の終わり (`Unit::styles` の番号)
    Close(usize),
    /// 文字でない部分 (`Unit::atoms` の番号)
    Atom(usize),
}

/// 読み取った段落の 1 要素
enum Flat {
    /// 文字と書式
    Text(String, usize),
    /// 文字でない部分
    Atom(usize),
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
        text.trim().is_empty()
    }
}

/// 段落を読み取る途中の状態
struct Reader<'a> {
    /// 本文の名前空間の接頭辞
    names: &'a Names,
    /// 段落の書式
    props: Option<Rc<Element>>,
    /// 出てきた書式
    styles: Vec<Style>,
    /// 文字でない部分
    atoms: Vec<Atom>,
    /// 読み取った並び
    flats: Vec<Flat>,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl Names {
    /// ルート要素の名前空間の宣言から、本文の接頭辞を決める
    ///
    /// # Arguments
    /// * `root` - 部品のルート要素
    ///
    /// # Returns
    /// * `Names` - 本文の名前空間の接頭辞。宣言が無ければ `w`
    #[must_use]
    pub fn of(root: &Element) -> Self {
        let prefix = xml::attributes(&root.attrs)
            .into_iter()
            .find(|(_, value)| xml::decode(value) == MAIN_NAMESPACE)
            .and_then(|(key, _)| {
                if key == "xmlns" {
                    Some(String::new())
                } else {
                    key.strip_prefix("xmlns:").map(str::to_owned)
                }
            })
            .unwrap_or_else(|| DEFAULT_PREFIX.to_owned());
        Self { prefix }
    }

    /// 本文の名前空間の要素なら、接頭辞を除いた名前を返す
    fn local<'a>(&self, element: &'a Element) -> Option<&'a str> {
        let rest = element.name.strip_prefix(self.prefix.as_str())?;
        if self.prefix.is_empty() {
            (!rest.contains(':')).then_some(rest)
        } else {
            rest.strip_prefix(':')
        }
    }

    /// 接頭辞を付けた名前を返す
    fn name(&self, local: &str) -> String {
        if self.prefix.is_empty() {
            local.to_owned()
        } else {
            format!("{}:{local}", self.prefix)
        }
    }
}

/// 部品から訳す段落を集める
///
/// テキストボックスの中の段落も、文書の順で別の単位として集める。訳す文字の無い段落は含めない
///
/// # Arguments
/// * `root` - 部品のルート要素
/// * `names` - 本文の名前空間の接頭辞
///
/// # Returns
/// * `Vec<Unit>` - 訳す段落
#[must_use]
pub fn collect(root: &Rc<Element>, names: &Names) -> Vec<Unit> {
    let mut units = Vec::new();
    visit(root, names, &mut units);
    units
}

impl Unit {
    /// モデルへ渡す文字列を返す
    ///
    /// # Arguments
    /// * `self` - 訳す段落
    ///
    /// # Returns
    /// * `impl Iterator<Item = &str>` - 改行で区切った部分ごとの訳す文字列 (1 つ以上)
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.lines().map(|line| line.text.as_str())
    }

    /// 訳文から段落の差し替えを作る
    ///
    /// 改行で区切った部分ごとに、書式と文字でない部分をすべて戻せればそのまま使う
    /// 書式だけを戻せなければ書式を外し、文字でない部分や URL が欠けたらその部分は原文のまま残す
    /// すべての部分を原文のまま残すときは差し替えを作らない
    ///
    /// # Arguments
    /// * `self` - 訳す段落
    /// * `translated` - `texts` と同じ順のエンジンの訳 (足りない分は原文のまま残す)
    ///
    /// # Returns
    /// * `(Vec<Outcome>, Option<Rewrite>)` - `texts` と同じ順の結果と、差し替え
    #[must_use]
    pub fn apply(&self, translated: &[String]) -> (Vec<Outcome>, Option<Rewrite>) {
        let mut translated = translated.iter();
        let mut outcomes = Vec::new();
        let mut items = Vec::new();
        let mut changed = false;
        for part in &self.parts {
            match part {
                Part::Fixed(fixed) => items.extend(fixed.iter().cloned()),
                Part::Line(line) => {
                    let text = translated.next().map_or("", |text| text.trim());
                    let (outcome, restored) = Self::restore(line, text);
                    outcomes.push(outcome);
                    match restored {
                        Some(restored) => {
                            changed |= text != line.text;
                            items.extend(restored);
                        }
                        None => items.extend(line.source.iter().cloned()),
                    }
                }
            }
        }
        let rewrite = outcomes
            .iter()
            .any(|outcome| *outcome != Outcome::Kept)
            .then(|| self.rewrite(&items, changed));
        (outcomes, rewrite)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 要素とその子孫から段落を集める
fn visit(element: &Rc<Element>, names: &Names, units: &mut Vec<Unit>) {
    if names.local(element) == Some("p")
        && let Some(unit) = Unit::new(element, names)
    {
        units.push(unit);
    }
    for child in element.child_elements() {
        visit(&child, names, units);
    }
}

impl Reader<'_> {
    /// 段落 (または囲み) の子を読み取る
    fn walk(&mut self, children: &[Node], chain: &[Rc<Element>]) {
        for node in children {
            let Node::Element(element) = node else {
                continue;
            };
            match self.names.local(element) {
                Some("pPr") if chain.is_empty() => self.props = Some(Rc::clone(element)),
                Some("r") => self.run(element, chain),
                Some(name) if WRAPPERS.contains(&name) => {
                    let mut inner = chain.to_vec();
                    inner.push(Rc::clone(element));
                    let children = element.children.borrow().clone();
                    self.walk(&children, &inner);
                }
                Some(name) if DROPPED.contains(&name) => {}
                _ => self.push_atom(node.clone(), chain, false),
            }
        }
    }

    /// 文字の連なり (`w:r`) を読み取る
    ///
    /// `w:t` は文字に、それ以外 (タブ・画像・フィールドの印など) は同じ書式の `w:r` で包んだ文字でない部分にする
    fn run(&mut self, run: &Rc<Element>, chain: &[Rc<Element>]) {
        let children = run.child_elements();
        let props = children
            .iter()
            .find(|child| self.names.local(child) == Some("rPr"))
            .cloned();
        for child in &children {
            match self.names.local(child) {
                Some("rPr") => {}
                Some("t") => {
                    // 空の `w:t` で書式を登録しない (書き戻すと消え、読み直すと書式の順が変わるため)
                    let text = child.text();
                    if !text.is_empty() {
                        let style = self.style(chain, props.as_ref());
                        self.push_text(text, style);
                    }
                }
                Some(name) if DROPPED_IN_RUN.contains(&name) => {}
                name => {
                    let spacing = name.is_some_and(|name| SPACING.contains(&name))
                        && !is_page_break(child, self.names);
                    let mut nodes: Vec<Node> = props.iter().cloned().map(Node::Element).collect();
                    nodes.push(Node::Element(Rc::clone(child)));
                    let wrapped = Element::new(run.name.clone(), run.attrs.clone(), nodes);
                    self.push_atom(Node::Element(wrapped), chain, spacing);
                }
            }
        }
    }

    /// 書式の番号を返す。初めての書式なら足す
    fn style(&mut self, chain: &[Rc<Element>], props: Option<&Rc<Element>>) -> usize {
        let mut key = chain.iter().fold(String::new(), |mut key, wrapper| {
            let _ = write!(key, "{:p}/", Rc::as_ptr(wrapper));
            key
        });
        if let Some(props) = props {
            key.push_str(&xml::to_xml(props));
        }
        if let Some(index) = self.styles.iter().position(|style| style.key == key) {
            return index;
        }
        self.styles.push(Style {
            chain: chain.to_vec(),
            props: props.cloned(),
            key,
        });
        self.styles.len() - 1
    }

    /// 文字を足す。直前も同じ書式の文字ならつなぐ
    fn push_text(&mut self, text: String, style: usize) {
        if let Some(Flat::Text(last, last_style)) = self.flats.last_mut()
            && *last_style == style
        {
            last.push_str(&text);
            return;
        }
        self.flats.push(Flat::Text(text, style));
    }

    /// 文字でない部分を足す
    fn push_atom(&mut self, node: Node, chain: &[Rc<Element>], spacing: bool) {
        self.atoms.push(Atom {
            node,
            chain: chain.to_vec(),
            spacing,
        });
        self.flats.push(Flat::Atom(self.atoms.len() - 1));
    }
}

impl Atom {
    /// 段落内の改行 (改ページと段区切りを除く `w:br` と `w:cr`) か
    fn is_line_break(&self, names: &Names) -> bool {
        // 区切りは、同じ書式の `w:r` の末尾に包んである
        let Node::Element(run) = &self.node else {
            return false;
        };
        self.spacing
            && run
                .child_elements()
                .last()
                .is_some_and(|child| matches!(names.local(child), Some("br" | "cr")))
    }
}

/// 改ページ・段区切り (`w:br` の `w:type` が `page` か `column`) か
fn is_page_break(element: &Element, names: &Names) -> bool {
    element
        .attr(&names.name("type"))
        .is_some_and(|kind| kind != "textWrapping")
}

impl Unit {
    /// 段落を、モデルへ渡す文字列とプレースホルダの対応にする
    ///
    /// 訳す文字が無ければ `None` を返す
    fn new(paragraph: &Rc<Element>, names: &Names) -> Option<Self> {
        let mut reader = Reader {
            names,
            props: None,
            styles: Vec::new(),
            atoms: Vec::new(),
            flats: Vec::new(),
        };
        let children = paragraph.children.borrow().clone();
        reader.walk(&children, &[]);
        let Reader {
            props,
            styles,
            atoms,
            flats,
            ..
        } = reader;

        let mut weights = vec![0_usize; styles.len()];
        for flat in &flats {
            if let Flat::Text(text, style) = flat {
                weights[*style] += text.chars().filter(|ch| !ch.is_whitespace()).count();
            }
        }
        let base = weights
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|(_, weight)| **weight)
            .map(|(index, _)| index)?;
        let source: Vec<Item> = flats
            .into_iter()
            .flat_map(|flat| match flat {
                Flat::Text(text, style) if style == base => vec![Item::Text(text)],
                Flat::Text(text, style) => {
                    vec![Item::Open(style), Item::Text(text), Item::Close(style)]
                }
                Flat::Atom(index) => vec![Item::Atom(index)],
            })
            .collect();

        let is_break =
            |item: &Item| matches!(item, Item::Atom(index) if atoms[*index].is_line_break(names));
        let mut parts = Vec::new();
        for chunk in source.chunk_by(|left, right| !is_break(left) && !is_break(right)) {
            match Line::new(chunk) {
                Some(line) => parts.push(Part::Line(line)),
                None => parts.push(Part::Fixed(chunk.to_vec())),
            }
        }
        if !parts.iter().any(|part| matches!(part, Part::Line(_))) {
            return None;
        }
        Some(Self {
            paragraph: Rc::clone(paragraph),
            names: names.clone(),
            props,
            styles,
            base,
            atoms,
            source,
            parts,
        })
    }

    /// 訳す部分を順に返す
    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.parts.iter().filter_map(|part| match part {
            Part::Fixed(_) => None,
            Part::Line(line) => Some(line),
        })
    }

    /// 1 つの部分の訳文を、書式と文字でない部分を戻した並びにする
    ///
    /// 戻せなければ `Outcome::Kept` と `None` を返す
    fn restore(line: &Line, translated: &str) -> (Outcome, Option<Vec<Item>>) {
        if translated.is_empty() {
            return (Outcome::Kept, None);
        }
        let scan = placeholder::scan(translated, &line.groups);
        if scan.complete()
            && let Some(items) = Self::assemble(line, scan.items.clone())
        {
            return (Outcome::Translated, Some(items));
        }
        match Self::simplify(line, scan).and_then(|items| Self::assemble(line, items)) {
            Some(items) => (Outcome::Simplified, Some(items)),
            None => (Outcome::Kept, None),
        }
    }

    /// 戻せなかった書式を外した並びを返す
    ///
    /// 見つからないプレースホルダの書式は、段落の中の同じ書式の始まりと終わりをすべて外す
    /// 外しても対応が崩れていれば、段落の中の書式をすべて外す
    /// 文字でない部分や URL を含むプレースホルダが見つからなければ戻せないので `None` を返す
    fn simplify(line: &Line, scan: Scan<Item>) -> Option<Vec<Item>> {
        let missing: Vec<&Group<Item>> = line
            .groups
            .iter()
            .zip(&scan.found)
            .filter(|(_, found)| !**found)
            .map(|(group, _)| group)
            .collect();
        let loses_content = missing.iter().any(|group| {
            group.items.iter().any(|item| match item {
                Item::Atom(_) => true,
                Item::Text(text) => !text.trim().is_empty(),
                Item::Open(_) | Item::Close(_) => false,
            })
        });
        if loses_content {
            return None;
        }
        let lost: Vec<usize> = missing
            .iter()
            .flat_map(|group| group.items.iter())
            .filter_map(|item| match item {
                Item::Open(style) | Item::Close(style) => Some(*style),
                Item::Text(_) | Item::Atom(_) => None,
            })
            .collect();
        let mut items: Vec<Item> = scan
            .items
            .into_iter()
            .filter(|item| match item {
                Item::Open(style) | Item::Close(style) => !lost.contains(style),
                Item::Text(_) | Item::Atom(_) => true,
            })
            .collect();
        if !is_balanced(&line.lead, &items, &line.trail) {
            items.retain(|item| !matches!(item, Item::Open(_) | Item::Close(_)));
        }
        Some(items)
    }

    /// 訳す部分の並びに両端を足す
    ///
    /// 書式の対応が崩れているか、文字でない部分の順が元と変わっていれば `None` を返す
    fn assemble(line: &Line, mut middle: Vec<Item>) -> Option<Vec<Item>> {
        trim_ends(&mut middle);
        if !is_balanced(&line.lead, &middle, &line.trail) {
            return None;
        }
        let items: Vec<Item> = line
            .lead
            .iter()
            .cloned()
            .chain(middle)
            .chain(line.trail.iter().cloned())
            .collect();
        let atoms: Vec<usize> = items
            .iter()
            .filter_map(|item| match item {
                Item::Atom(index) => Some(*index),
                _ => None,
            })
            .collect();
        atoms.is_sorted().then_some(items)
    }

    /// 組み直した並びから段落の差し替えを作る
    ///
    /// 対訳では、文字と区切りだけの原文の写しを前に置き、訳した段落を後ろに置く
    /// 訳文が原文と同じ段落は写しを置かない
    fn rewrite(&self, items: &[Item], changed: bool) -> Rewrite {
        let content = self.render(items, |_| true);
        let paragraph = |props: Option<Rc<Element>>, attrs: &str, content: Vec<Node>| {
            let children = props
                .map(Node::Element)
                .into_iter()
                .chain(content)
                .collect();
            Node::Element(Element::new(self.paragraph.name.clone(), attrs, children))
        };
        let attrs = self.paragraph.attrs.as_str();
        let translated_only = vec![paragraph(self.props.clone(), attrs, content.clone())];
        let bilingual = if changed {
            let copy = self.render(&self.source, |atom| atom.spacing);
            vec![
                paragraph(self.copy_props(), "", copy),
                paragraph(self.follow_props(), attrs, content),
            ]
        } else {
            translated_only.clone()
        };
        Rewrite {
            paragraph: Rc::clone(&self.paragraph),
            translated: translated_only,
            bilingual,
        }
    }

    /// 並びを文字の連なりと囲みの節にする
    ///
    /// `keep` が `false` を返す文字でない部分は書かない
    fn render(&self, items: &[Item], keep: impl Fn(&Atom) -> bool) -> Vec<Node> {
        let mut placed: Vec<(Vec<Rc<Element>>, Node)> = Vec::new();
        let mut current = self.base;
        let mut pending = String::new();
        for item in items {
            match item {
                Item::Text(text) => pending.push_str(text),
                Item::Open(style) => {
                    self.flush(&mut pending, current, &mut placed);
                    current = *style;
                }
                Item::Close(_) => {
                    self.flush(&mut pending, current, &mut placed);
                    current = self.base;
                }
                Item::Atom(index) => {
                    self.flush(&mut pending, current, &mut placed);
                    let atom = &self.atoms[*index];
                    if keep(atom) {
                        placed.push((atom.chain.clone(), atom.node.clone()));
                    }
                }
            }
        }
        self.flush(&mut pending, current, &mut placed);
        wrap(placed)
    }

    /// ためた文字を、書式を付けた文字の連なり (`w:r`) にして足す
    fn flush(
        &self,
        pending: &mut String,
        style: usize,
        placed: &mut Vec<(Vec<Rc<Element>>, Node)>,
    ) {
        if pending.is_empty() {
            return;
        }
        let style = &self.styles[style];
        placed.push((style.chain.clone(), self.text_run(style, pending)));
        pending.clear();
    }

    /// 文字を、書式を付けた文字の連なり (`w:r`) にする
    fn text_run(&self, style: &Style, text: &str) -> Node {
        let names = &self.names;
        let body = Element::new(
            names.name("t"),
            " xml:space=\"preserve\"",
            vec![Node::Text(xml::escape(text))],
        );
        let children = style
            .props
            .iter()
            .cloned()
            .map(Node::Element)
            .chain([Node::Element(body)])
            .collect();
        Node::Element(Element::new(names.name("r"), "", children))
    }

    /// 対訳の原文の写しの段落書式を返す
    ///
    /// 節の区切り (`w:sectPr`) は訳した段落の側にだけ残す
    fn copy_props(&self) -> Option<Rc<Element>> {
        let props = self.props.as_ref()?;
        let children = props
            .children
            .borrow()
            .iter()
            .filter(|node| !self.is_named(node, &["sectPr"]))
            .cloned()
            .collect();
        Some(Element::new(
            props.name.clone(),
            props.attrs.clone(),
            children,
        ))
    }

    /// 対訳で原文のあとに置く、訳した段落の段落書式を返す
    ///
    /// 段落番号が原文と訳文で 2 つ進まないよう番号を外し (`w:numId` を 0 にする)、前の改ページも外す
    ///
    /// スタイルから受け継ぐ番号と改ページも打ち消すよう、外す設定を明示して書く
    fn follow_props(&self) -> Option<Rc<Element>> {
        let props = self.props.as_ref()?;
        let mut children: Vec<Node> = props
            .children
            .borrow()
            .iter()
            .filter(|node| !self.is_named(node, &["numPr", "pageBreakBefore"]))
            .cloned()
            .collect();
        let names = &self.names;
        let off = format!(" {}=\"0\"", names.name("val"));
        let page_break = Element::leaf(names.name("pageBreakBefore"), off.as_str());
        children.insert(
            self.insert_at(&children, &BEFORE_PAGE_BREAK),
            Node::Element(page_break),
        );
        let numbering = Element::new(
            names.name("numPr"),
            "",
            vec![Node::Element(Element::leaf(names.name("numId"), off))],
        );
        children.insert(
            self.insert_at(&children, &BEFORE_NUMBERING),
            Node::Element(numbering),
        );
        Some(Element::new(
            props.name.clone(),
            props.attrs.clone(),
            children,
        ))
    }

    /// 段落の書式の子で、`before` に無い最初の要素の位置を返す (無ければ末尾)
    fn insert_at(&self, children: &[Node], before: &[&str]) -> usize {
        children
            .iter()
            .position(|node| match node {
                Node::Element(element) => self
                    .names
                    .local(element)
                    .is_none_or(|name| !before.contains(&name)),
                Node::Text(_) | Node::Raw(_) => false,
            })
            .unwrap_or(children.len())
    }

    /// 本文の名前空間の、いずれかの名前の要素か
    fn is_named(&self, node: &Node, locals: &[&str]) -> bool {
        match node {
            Node::Element(element) => self
                .names
                .local(element)
                .is_some_and(|name| locals.contains(&name)),
            Node::Text(_) | Node::Raw(_) => false,
        }
    }
}

impl Line {
    /// 改行を含まない並びを、モデルへ渡す文字列とプレースホルダの対応にする
    ///
    /// 訳す文字が無ければ `None` を返す
    fn new(source: &[Item]) -> Option<Self> {
        let (lead, middle, trail) = peel(source.to_vec());
        let pieces = Pieces::from_items(middle);
        let has_word = pieces.pieces().iter().any(
            |piece| matches!(piece, Piece::Text(text) if text.chars().any(char::is_alphanumeric)),
        );
        if !has_word {
            return None;
        }
        let (text, groups) = pieces.place();
        Some(Self {
            source: source.to_vec(),
            lead,
            trail,
            groups,
            text,
        })
    }
}

/// 囲みの並びが同じ節を、1 つの囲みの要素にまとめる
///
/// 囲みは元の要素の名前と属性で作り直す (中身だけを入れ替える)
fn wrap(placed: Vec<(Vec<Rc<Element>>, Node)>) -> Vec<Node> {
    let mut root: Vec<Node> = Vec::new();
    let mut stack: Vec<(Rc<Element>, Vec<Node>)> = Vec::new();
    let close = |stack: &mut Vec<(Rc<Element>, Vec<Node>)>, root: &mut Vec<Node>| {
        if let Some((wrapper, children)) = stack.pop() {
            let node = Node::Element(Element::new(
                wrapper.name.clone(),
                wrapper.attrs.clone(),
                children,
            ));
            match stack.last_mut() {
                Some((_, parent)) => parent.push(node),
                None => root.push(node),
            }
        }
    };
    for (chain, node) in placed {
        let common = stack
            .iter()
            .zip(&chain)
            .take_while(|((open, _), wrapper)| Rc::ptr_eq(open, wrapper))
            .count();
        while stack.len() > common {
            close(&mut stack, &mut root);
        }
        for wrapper in &chain[common..] {
            stack.push((Rc::clone(wrapper), Vec::new()));
        }
        match stack.last_mut() {
            Some((_, children)) => children.push(node),
            None => root.push(node),
        }
    }
    while !stack.is_empty() {
        close(&mut stack, &mut root);
    }
    root
}

/// 段落の両端から、訳さずにそのまま置く部分を外す
///
/// 端の空白、端の文字でない部分 (ブックマーク・画像・脚注の参照など)、段落全体を包む書式を外す
/// 返り値は (前に置く部分, 訳す部分, 後ろに置く部分)
fn peel(mut items: Vec<Item>) -> (Vec<Item>, Vec<Item>, Vec<Item>) {
    let mut lead = Vec::new();
    let mut trail = Vec::new();
    loop {
        if let Some(Item::Text(text)) = items.first() {
            let kept = text.trim_start().len();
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
            let kept = text.trim_end().len();
            if kept < text.len() {
                let text = text.clone();
                trail.insert(0, Item::Text(text[kept..].to_owned()));
                items.pop();
                if kept > 0 {
                    items.push(Item::Text(text[..kept].to_owned()));
                }
                continue;
            }
        }
        if matches!(items.first(), Some(Item::Atom(_))) {
            lead.push(items.remove(0));
            continue;
        }
        if matches!(items.last(), Some(Item::Atom(_))) {
            trail.insert(0, items.remove(items.len() - 1));
            continue;
        }
        let opens = items
            .iter()
            .filter(|item| matches!(item, Item::Open(_)))
            .count();
        let wraps = items.len() >= 2
            && opens == 1
            && matches!(
                (items.first(), items.last()),
                (Some(Item::Open(open)), Some(Item::Close(close))) if open == close
            );
        if wraps {
            lead.push(items.remove(0));
            trail.insert(0, items.remove(items.len() - 1));
            continue;
        }
        return (lead, items, trail);
    }
}

/// 訳す並びの両端の空白を除く
fn trim_ends(items: &mut [Item]) {
    let is_blank = |item: &Item| matches!(item, Item::Text(text) if text.is_empty());
    if let Some(Item::Text(text)) = items.iter_mut().find(|item| !is_blank(item)) {
        *text = text.trim_start().to_owned();
    }
    if let Some(Item::Text(text)) = items.iter_mut().rev().find(|item| !is_blank(item)) {
        text.truncate(text.trim_end().len());
    }
}

/// 書式の始まりと終わりが、入れ子にならずに対応しているか
fn is_balanced(lead: &[Item], middle: &[Item], trail: &[Item]) -> bool {
    let mut open: Option<usize> = None;
    for item in lead.iter().chain(middle).chain(trail) {
        match (item, open) {
            (Item::Open(style), None) => open = Some(*style),
            (Item::Close(style), Some(current)) if *style == current => open = None,
            (Item::Open(_) | Item::Close(_), _) => return false,
            (Item::Text(_) | Item::Atom(_), _) => {}
        }
    }
    open.is_none()
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
