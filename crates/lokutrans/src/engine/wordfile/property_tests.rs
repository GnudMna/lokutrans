//! Word 文書の XML 読み込みと段落の書き戻しの入力耐性テスト
//!
//! 壊れた XML や任意の段落の並び・任意の訳を与えても panic せず、
//! 書き戻した XML が読み直せる形を保つことを確かめる

use std::rc::Rc;

use proptest::prelude::*;

use super::paragraph::{self, Names};
use super::xml::{self, Part, Replacements};

// ======================================================================
// 定数
// ======================================================================

/// 1 つの性質あたりの試行数
const CASES: u32 = 256;
/// 本文の名前空間の宣言
const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
/// XML の構造に当たりやすい断片
const XML_FRAGMENTS: [&str; 26] = [
    "<w:p>",
    "</w:p>",
    "<w:r>",
    "</w:r>",
    "<w:t>",
    "</w:t>",
    "<w:rPr><w:b/></w:rPr>",
    "<w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr><w:sectPr/></w:pPr>",
    "<w:tab/>",
    "<w:br w:type=\"page\"/>",
    "<w:hyperlink r:id=\"x\">",
    "</w:hyperlink>",
    "<w:bookmarkStart w:id=\"0\"/>",
    "<w:proofErr/>",
    "<w:instrText>X</w:instrText>",
    "<w:txbxContent>",
    "</w:txbxContent>",
    "<?pi x?>",
    "<!--c-->",
    "<![CDATA[a]]>",
    "Hello world. ",
    "日本語の文です。",
    "&amp;&#x41;",
    " ",
    "<",
    "'\"",
];
/// 段落の中の文字に使う文
const SAMPLE_TEXTS: [&str; 6] = [
    "Hello world. ",
    "日本語の文です。",
    "See https://example.com/a for details",
    "Zxqa",
    " ",
    "",
];

// ======================================================================
// 戦略
// ======================================================================

/// タグと文を並べた文字列
fn xmlish() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(XML_FRAGMENTS.to_vec()), 0..40)
        .prop_map(|parts| parts.concat())
}

/// 文字の連なりの中身の文字
fn run_text() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(SAMPLE_TEXTS.to_vec()).prop_map(str::to_owned),
        any::<String>(),
    ]
}

/// 段落の中の 1 要素 (書式付きの文字・リンク・タブ・ブックマーク・フィールド・テキストボックス)
fn inline() -> impl Strategy<Value = String> {
    (0_usize..7, run_text()).prop_map(|(kind, text)| {
        let text = xml::escape(&text);
        match kind {
            0 => format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>"),
            1 => format!("<w:r><w:rPr><w:b/></w:rPr><w:t>{text}</w:t></w:r>"),
            2 => format!(
                "<w:hyperlink r:id=\"rId1\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t>{text}</w:t></w:r></w:hyperlink>"
            ),
            3 => format!("<w:r><w:t>{text}</w:t><w:tab/><w:t>{text}</w:t></w:r>"),
            4 => "<w:bookmarkStart w:id=\"0\" w:name=\"a\"/><w:bookmarkEnd w:id=\"0\"/>".to_owned(),
            5 => format!(
                "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> REF a </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>{text}</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
            ),
            _ => format!(
                "<w:r><w:drawing><w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r>"
            ),
        }
    })
}

/// 段落を並べた本文
fn structured_body() -> impl Strategy<Value = String> {
    let paragraph = (
        any::<bool>(),
        prop::collection::vec(inline(), 0..8),
    )
        .prop_map(|(props, inlines)| {
            let props = if props {
                "<w:pPr><w:pStyle w:val=\"Heading1\"/><w:numPr><w:numId w:val=\"2\"/></w:numPr><w:sectPr/></w:pPr>"
            } else {
                ""
            };
            format!("<w:p>{props}{}</w:p>", inlines.concat())
        });
    prop::collection::vec(paragraph, 0..6).prop_map(|paragraphs| paragraphs.concat())
}

/// 構造化した本文か、断片を並べた本文
fn any_body() -> impl Strategy<Value = String> {
    prop_oneof![structured_body(), xmlish()]
}

/// 本文を文書の XML にする
fn document(body: &str) -> String {
    format!("<?xml version=\"1.0\"?><w:document {W}><w:body>{body}</w:body></w:document>")
}

/// 文書の訳す文字列を集める (空白を除く)
fn unit_texts(part: &Part) -> Vec<String> {
    let names = Names::of(&part.root);
    paragraph::collect(&part.root, &names)
        .iter()
        .flat_map(paragraph::Unit::texts)
        .map(|text| text.split_whitespace().collect())
        .collect()
}

/// 段落を訳して書き戻した (訳文だけ, 対訳) の XML を返す
fn rewrite(part: &Part, answer: impl Fn(&str) -> String) -> (String, String) {
    let names = Names::of(&part.root);
    let mut translated = Replacements::new();
    let mut bilingual = Replacements::new();
    for unit in paragraph::collect(&part.root, &names) {
        let answers: Vec<String> = unit.texts().map(&answer).collect();
        if let (_, Some(rewrite)) = unit.apply(&answers) {
            let key = Rc::as_ptr(&rewrite.paragraph);
            translated.insert(key, rewrite.translated);
            bilingual.insert(key, rewrite.bilingual);
        }
    }
    (part.serialize(&translated), part.serialize(&bilingual))
}

// ======================================================================
// テスト
// ======================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// 任意の文字列を読んでも panic せず、読めたら元と同じ綴りで書き出すこと
    #[test]
    fn parse_round_trips(text in prop_oneof![any::<String>(), xmlish().prop_map(|body| document(&body))]) {
        if let Some(part) = Part::parse(&text) {
            prop_assert_eq!(part.serialize(&Replacements::new()), text);
        }
    }

    /// 任意の訳を書き戻しても panic せず、書き出した XML を読み直せること
    #[test]
    fn apply_keeps_xml_well_formed(body in any_body(), translated in prop_oneof![run_text(), xmlish()]) {
        let Some(part) = Part::parse(&document(&body)) else {
            return Ok(());
        };
        let (only, both) = rewrite(&part, |_| translated.clone());
        prop_assert!(Part::parse(&only).is_some(), "{}", only);
        prop_assert!(Part::parse(&both).is_some(), "{}", both);
    }

    /// 訳す文字列をそのまま書き戻すと、読み直したときの訳す文字列が変わらないこと
    #[test]
    fn identity_translation_keeps_unit_texts(body in structured_body()) {
        let part = Part::parse(&document(&body)).expect("parse");
        let before = unit_texts(&part);
        let (only, _) = rewrite(&part, str::to_owned);
        let reparsed = Part::parse(&only).expect("reparse");
        prop_assert_eq!(before, unit_texts(&reparsed));
    }
}
