//! `paragraph` のテスト

use super::super::xml::{Part, Replacements};
use super::*;

/// 本文の名前空間の宣言
const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

/// `<w:body>` の中身から文書を読む
fn document(body: &str) -> Part {
    Part::parse(&format!(
        "<w:document {W}><w:body>{body}</w:body></w:document>"
    ))
    .expect("parse")
}

/// 書き出した文書から `<w:body>` の中身を取り出す
fn body_of(xml: &str) -> String {
    let start = xml.find("<w:body>").expect("body") + "<w:body>".len();
    let end = xml.rfind("</w:body>").expect("body end");
    xml[start..end].to_owned()
}

/// 文書の訳す文字列を集める
fn texts(body: &str) -> Vec<String> {
    let part = document(body);
    let names = Names::of(&part.root);
    collect(&part.root, &names)
        .iter()
        .flat_map(Unit::texts)
        .map(str::to_owned)
        .collect()
}

/// 訳文の対応表で文書を訳し、(訳文だけの中身, 対訳の中身, 結果) を返す
fn translate(body: &str, answer: impl Fn(&str) -> String) -> (String, String, Vec<Outcome>) {
    let part = document(body);
    let names = Names::of(&part.root);
    let units = collect(&part.root, &names);
    let mut translated = Replacements::new();
    let mut bilingual = Replacements::new();
    let mut outcomes = Vec::new();
    for unit in &units {
        let answers: Vec<String> = unit.texts().map(&answer).collect();
        let (unit_outcomes, rewrite) = unit.apply(&answers);
        outcomes.extend(unit_outcomes);
        if let Some(rewrite) = rewrite {
            let key = Rc::as_ptr(&rewrite.paragraph);
            translated.insert(key, rewrite.translated);
            bilingual.insert(key, rewrite.bilingual);
        }
    }
    (
        body_of(&part.serialize(&translated)),
        body_of(&part.serialize(&bilingual)),
        outcomes,
    )
}

/// 同じ書式で分かれた文字の連なりと校正の印をつなぎ、1 つの段落として訳すこと
#[test]
fn joins_runs_with_same_format() {
    let body = "<w:p w:rsidR=\"1\"><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r w:rsidR=\"2\"><w:t xml:space=\"preserve\">Hello </w:t></w:r><w:proofErr w:type=\"spellStart\"/><w:r w:rsidR=\"3\"><w:t>wrld</w:t></w:r><w:proofErr w:type=\"spellEnd\"/><w:r><w:t>.</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["Hello wrld."]);

    let (translated, _, outcomes) = translate(body, |_| "こんにちは。".to_owned());
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(
        translated,
        "<w:p w:rsidR=\"1\"><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t xml:space=\"preserve\">こんにちは。</w:t></w:r></w:p>"
    );
}

/// 段落の大半と違う書式とリンクをプレースホルダで挟み、訳文へ戻すこと
#[test]
fn restores_formatting_and_links() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">Press the </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Save</w:t></w:r><w:r><w:t xml:space=\"preserve\"> button. See </w:t></w:r><w:hyperlink r:id=\"rId5\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t>the guide</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>";
    assert_eq!(
        texts(body),
        ["Press the Zxqa Save Zxqb button. See Zxqc the guide Zxqd."]
    );

    let (translated, _, outcomes) = translate(body, |_| {
        "Zxqa保存Zxqbを押します。Zxqcガイド Zxqdを参照。".to_owned()
    });
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(
        translated,
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">保存</w:t></w:r><w:r><w:t xml:space=\"preserve\">を押します。</w:t></w:r><w:hyperlink r:id=\"rId5\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">ガイド</w:t></w:r></w:hyperlink><w:r><w:t xml:space=\"preserve\">を参照。</w:t></w:r></w:p>"
    );
}

/// 端のブックマークと脚注の参照はプレースホルダにせず、そのまま前後に置くこと
#[test]
fn keeps_edge_atoms_outside_text() {
    let body = "<w:p><w:bookmarkStart w:id=\"0\" w:name=\"_Toc1\"/><w:r><w:t>Overview</w:t></w:r><w:bookmarkEnd w:id=\"0\"/><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"1\"/></w:r></w:p>";
    assert_eq!(texts(body), ["Overview"]);

    let (translated, _, _) = translate(body, |_| "概要".to_owned());
    assert_eq!(
        translated,
        "<w:p><w:bookmarkStart w:id=\"0\" w:name=\"_Toc1\"/><w:r><w:t xml:space=\"preserve\">概要</w:t></w:r><w:bookmarkEnd w:id=\"0\"/><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"1\"/></w:r></w:p>"
    );
}

/// 文中のタブが訳文から消えた段落は原文のまま残すこと
#[test]
fn keeps_paragraph_when_atom_is_lost() {
    let body = "<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Value here</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["Name:Zxqa Value here"]);

    let (translated, bilingual, outcomes) = translate(body, |_| "名前: 値".to_owned());
    assert_eq!(outcomes, [Outcome::Kept]);
    assert_eq!(translated, body);
    assert_eq!(bilingual, body);

    let (translated, _, outcomes) = translate(body, |_| "名前:Zxqa値".to_owned());
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(
        translated,
        "<w:p><w:r><w:t xml:space=\"preserve\">名前:</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">値</w:t></w:r></w:p>"
    );
}

/// 書式のプレースホルダが消えたら、書式を外して訳文を使うこと
#[test]
fn drops_lost_formatting() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">This is </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>very</w:t></w:r><w:r><w:t xml:space=\"preserve\"> important text.</w:t></w:r></w:p>";
    let (translated, _, outcomes) = translate(body, |_| "これはとても重要な文です。".to_owned());
    assert_eq!(outcomes, [Outcome::Simplified]);
    assert_eq!(
        translated,
        "<w:p><w:r><w:t xml:space=\"preserve\">これはとても重要な文です。</w:t></w:r></w:p>"
    );

    // 1 文字だけ崩れた綴りも当てる
    let (translated, _, outcomes) =
        translate(body, |_| "これは Zxqaとても Xxqb重要です。".to_owned());
    assert_eq!(outcomes, [Outcome::Translated]);
    assert!(
        translated.contains("<w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">とても</w:t>"),
        "{translated}"
    );
}

/// テキストボックスの中の段落を別の単位として訳し、外側の段落の中で差し替えること
#[test]
fn translates_text_box_paragraphs() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">Figure caption </w:t></w:r><w:r><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:t>Inside box</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></w:r><w:r><w:t xml:space=\"preserve\"> follows.</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["Figure caption Zxqa follows.", "Inside box"]);

    let (translated, _, outcomes) = translate(body, |text| match text {
        "Inside box" => "箱の中".to_owned(),
        _ => "図の説明Zxqaが続く。".to_owned(),
    });
    assert_eq!(outcomes, [Outcome::Translated, Outcome::Translated]);
    assert_eq!(
        translated,
        "<w:p><w:r><w:t xml:space=\"preserve\">図の説明</w:t></w:r><w:r><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:t xml:space=\"preserve\">箱の中</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></w:r><w:r><w:t xml:space=\"preserve\">が続く。</w:t></w:r></w:p>"
    );
}

/// フィールドの命令は退避し、表示している結果の文字は訳すこと
#[test]
fn protects_field_instructions() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">See page </w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGEREF _Toc1 \\h </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t xml:space=\"preserve\"> for details.</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["See page Zxqa 3 Zxqb for details."]);

    // 命令と結果の印の順が入れ替わった訳は使わない
    let (_, _, outcomes) = translate(body, |_| "詳しくはZxqb 3 Zxqaページを参照。".to_owned());
    assert_eq!(outcomes, [Outcome::Kept]);
    let (translated, _, outcomes) =
        translate(body, |_| "詳しくはZxqa 3 Zxqbページを参照。".to_owned());
    assert_eq!(outcomes, [Outcome::Translated]);
    assert!(
        translated
            .contains("<w:instrText xml:space=\"preserve\"> PAGEREF _Toc1 \\h </w:instrText>"),
        "{translated}"
    );
}

/// 対訳は原文の写しのあとに訳した段落を置き、節の区切りと段落番号を片方に寄せること
#[test]
fn bilingual_places_copy_before_translation() {
    let body = "<w:p w14:paraId=\"1A\"><w:pPr><w:pStyle w:val=\"ListNumber\"/><w:pageBreakBefore/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr><w:spacing w:after=\"0\"/><w:sectPr><w:pgSz w:w=\"11906\"/></w:sectPr></w:pPr><w:bookmarkStart w:id=\"0\" w:name=\"a\"/><w:r><w:t>First item</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>end</w:t></w:r><w:bookmarkEnd w:id=\"0\"/></w:p>";
    let (_, bilingual, _) = translate(body, |_| "最初の項目Zxqa終わり".to_owned());
    assert_eq!(
        bilingual,
        "<w:p><w:pPr><w:pStyle w:val=\"ListNumber\"/><w:pageBreakBefore/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr><w:spacing w:after=\"0\"/></w:pPr><w:r><w:t xml:space=\"preserve\">First item</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">end</w:t></w:r></w:p>\
<w:p w14:paraId=\"1A\"><w:pPr><w:pStyle w:val=\"ListNumber\"/><w:pageBreakBefore w:val=\"0\"/><w:numPr><w:numId w:val=\"0\"/></w:numPr><w:spacing w:after=\"0\"/><w:sectPr><w:pgSz w:w=\"11906\"/></w:sectPr></w:pPr><w:bookmarkStart w:id=\"0\" w:name=\"a\"/><w:r><w:t xml:space=\"preserve\">最初の項目</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">終わり</w:t></w:r><w:bookmarkEnd w:id=\"0\"/></w:p>"
    );
}

/// 対訳の訳した段落は、スタイルから受け継ぐ前の改ページと段落番号も打ち消すこと
#[test]
fn bilingual_overrides_inherited_page_break() {
    let body = "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/><w:keepNext/><w:framePr w:w=\"100\"/></w:pPr><w:r><w:t>Chapter one</w:t></w:r></w:p>";
    let (_, bilingual, _) = translate(body, |_| "第 1 章".to_owned());
    // 改ページは framePr の前、段落番号は framePr のあとのスキーマの順に置く
    assert!(
        bilingual.ends_with("<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/><w:keepNext/><w:pageBreakBefore w:val=\"0\"/><w:framePr w:w=\"100\"/><w:numPr><w:numId w:val=\"0\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">第 1 章</w:t></w:r></w:p>"),
        "{bilingual}"
    );
}

/// 同じプレースホルダが 2 回出ても、書式をすべて戻せれば書式を外したとは数えないこと
#[test]
fn repeated_placeholder_is_not_simplified() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">Press </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Save</w:t></w:r><w:r><w:t xml:space=\"preserve\"> now.</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["Press Zxqa Save Zxqb now."]);

    let (translated, _, outcomes) =
        translate(body, |_| "今すぐZxqa保存Zxqbを押す Zxqb。".to_owned());
    assert_eq!(outcomes, [Outcome::Translated]);
    assert!(
        translated.contains("<w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">保存</w:t>"),
        "{translated}"
    );
}

/// 訳文が原文と同じ段落は、対訳でも 1 つだけ置くこと
#[test]
fn bilingual_skips_unchanged_paragraph() {
    let body = "<w:p><w:r><w:t>API</w:t></w:r></w:p>";
    let (_, bilingual, outcomes) = translate(body, str::to_owned);
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(
        bilingual,
        "<w:p><w:r><w:t xml:space=\"preserve\">API</w:t></w:r></w:p>"
    );
}

/// 訳す文字の無い段落と削除した文字は集めないこと
#[test]
fn skips_paragraphs_without_words() {
    assert_eq!(texts(
            "<w:p/><w:p><w:r><w:t>  - </w:t></w:r></w:p><w:p><w:del><w:r><w:delText>Removed</w:delText></w:r></w:del></w:p>"
        ).len(), 0);
}

/// URL は訳さずにプレースホルダへ退避すること
#[test]
fn protects_urls() {
    assert_eq!(
        texts("<w:p><w:r><w:t>Visit https://example.com/docs today.</w:t></w:r></w:p>"),
        ["Visit Zxqa today."]
    );
}

/// 空の `w:t` だけの書式は数えず、訳文をそのまま書き戻して読み直しても訳す文字列が変わらないこと
///
/// 書式ごとの文字数が同数のとき、先に出た書式を段落の大半とする。空の `w:t` が書式の順を左右してはならない
#[test]
fn empty_text_does_not_reorder_formats() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\"></w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>日本語の文です。</w:t></w:r><w:r><w:t>Zxqa</w:t><w:tab/><w:t>Zxqa</w:t></w:r></w:p>";

    let (translated, _, outcomes) = translate(body, str::to_owned);
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(texts(&translated), texts(body));
}

/// 本文の名前空間の接頭辞が `w` 以外でも段落を見つけること
#[test]
fn follows_declared_prefix() {
    let part = Part::parse("<x:document xmlns:x=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:w=\"urn:other\"><x:body><w:p><w:r><w:t>Other</w:t></w:r></w:p><x:p><x:r><x:t>Main text</x:t></x:r></x:p></x:body></x:document>").expect("parse");
    let names = Names::of(&part.root);
    let texts: Vec<String> = collect(&part.root, &names)
        .iter()
        .flat_map(Unit::texts)
        .map(str::to_owned)
        .collect();
    assert_eq!(texts, ["Main text"]);
}

/// 段落内の改行の前後を別々に訳し、改行と書式を元の位置に残すこと
#[test]
fn splits_at_line_breaks() {
    let body = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>First line</w:t><w:br/><w:t>Second</w:t></w:r><w:r><w:t xml:space=\"preserve\"> line is longer.</w:t><w:cr/><w:t>Third one.</w:t></w:r></w:p>";
    assert_eq!(
        texts(body),
        [
            "First line",
            "Zxqa Second Zxqb line is longer.",
            "Third one."
        ]
    );

    let (translated, bilingual, outcomes) = translate(body, |text| match text {
        "First line" => "1 行目".to_owned(),
        "Third one." => "3 行目。".to_owned(),
        _ => "Zxqa次の行Zxqbは長いです。".to_owned(),
    });
    assert_eq!(outcomes, [Outcome::Translated; 3]);
    assert_eq!(
        translated,
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">1 行目</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:br/></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">次の行</w:t></w:r><w:r><w:t xml:space=\"preserve\">は長いです。</w:t></w:r><w:r><w:cr/></w:r><w:r><w:t xml:space=\"preserve\">3 行目。</w:t></w:r></w:p>"
    );
    // 対訳の原文の写しにも改行を残す
    assert!(bilingual.contains("<w:br/>"), "{bilingual}");
    assert!(bilingual.contains("3 行目。"), "{bilingual}");
}

/// 訳を戻せない部分だけを原文のまま残し、ほかの行は訳すこと
#[test]
fn keeps_only_the_failed_line() {
    let body =
        "<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Value</w:t><w:br/><w:t>Next line</w:t></w:r></w:p>";
    let (translated, _, outcomes) = translate(body, |text| match text {
        "Next line" => "次の行".to_owned(),
        _ => "名前: 値".to_owned(),
    });
    assert_eq!(outcomes, [Outcome::Kept, Outcome::Translated]);
    assert!(translated.contains(">Name:</w:t>"), "{translated}");
    assert!(translated.contains(">次の行</w:t>"), "{translated}");
}

/// 改ページと段区切りでは段落を分けないこと
#[test]
fn page_breaks_do_not_split() {
    let body = "<w:p><w:r><w:t>Before</w:t><w:br w:type=\"page\"/><w:t>after</w:t></w:r></w:p>";
    assert_eq!(texts(body), ["Before Zxqa after"]);
}
