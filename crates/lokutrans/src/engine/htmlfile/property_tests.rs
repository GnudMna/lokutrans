//! HTML・MHTML 読み込みの入力耐性テスト
//!
//! 壊れた HTML・文字コード宣言・MHTML を与えても panic せず、
//! 読み取った構造の組み直しや訳文の書き戻しが崩れないことを確かめる

use proptest::prelude::*;

use super::charset;
use super::dom::{Page, Syntax};
use super::mhtml::Archive;
use super::segment::{self, Unit};

// ======================================================================
// 定数
// ======================================================================

/// 1 つの性質あたりの試行数
const CASES: u32 = 256;
/// HTML の構造に当たりやすい断片
const HTML_FRAGMENTS: [&str; 44] = [
    "<html>",
    "</html>",
    "<head>",
    "</head>",
    "<body>",
    "</body>",
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    "<span>",
    "</span>",
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<a href=\"x\">",
    "</a>",
    "<br>",
    "<code>",
    "</code>",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<ul><li>",
    "</li></ul>",
    "<table><tr><td>",
    "</td></tr></table>",
    "<img alt=\"A cat\" src=\"a.png\">",
    "<!--",
    "-->",
    "<![CDATA[",
    "&amp;",
    "&#x41;",
    "<meta charset=\"utf-8\">",
    "<title>",
    "</title>",
    "Hello world. ",
    "日本語の文です。",
    " ",
    "\n",
    "<",
    "\"",
];
/// 文字コードの宣言に使う名前
const CHARSET_LABELS: [&str; 8] = [
    "utf-8",
    "UTF-8",
    "shift_jis",
    "Shift_JIS",
    "euc-jp",
    "iso-8859-1",
    "x-unknown",
    "",
];

// ======================================================================
// 戦略
// ======================================================================

/// タグと文を並べた文字列
fn htmlish() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(HTML_FRAGMENTS.to_vec()), 0..40)
        .prop_map(|parts| parts.concat())
}

/// 任意の文字列か、タグを並べた文字列
fn any_markup() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), htmlish()]
}

/// 空白をすべて除いた文字列
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

fn any_syntax() -> impl Strategy<Value = Syntax> {
    prop_oneof![Just(Syntax::Html), Just(Syntax::Xml)]
}

/// 部分を組み立てた MHTML (改行は CRLF か LF)
fn structured_mhtml() -> impl Strategy<Value = Vec<u8>> {
    let part = (
        prop::sample::select(vec![
            "text/html",
            "text/html; charset=\"utf-8\"",
            "text/css",
            "image/png",
            "multipart/alternative",
            "",
        ]),
        prop::sample::select(vec!["", "quoted-printable", "base64", "7bit", "binary"]),
        prop::collection::vec(any::<u8>(), 0..64),
    );
    (
        prop::collection::vec(part, 0..5),
        prop::sample::select(vec!["----B", "B", "a b", ""]),
        any::<bool>(),
    )
        .prop_map(|(parts, boundary, crlf)| {
            let eol = if crlf { "\r\n" } else { "\n" };
            let mut out = Vec::new();
            out.extend_from_slice(
                format!("Content-Type: multipart/related; boundary=\"{boundary}\"{eol}{eol}")
                    .as_bytes(),
            );
            for (content_type, encoding, body) in parts {
                out.extend_from_slice(format!("--{boundary}{eol}").as_bytes());
                if !content_type.is_empty() {
                    out.extend_from_slice(format!("Content-Type: {content_type}{eol}").as_bytes());
                }
                if !encoding.is_empty() {
                    out.extend_from_slice(
                        format!("Content-Transfer-Encoding: {encoding}{eol}").as_bytes(),
                    );
                }
                out.extend_from_slice(eol.as_bytes());
                out.extend_from_slice(&body);
                out.extend_from_slice(eol.as_bytes());
            }
            out.extend_from_slice(format!("--{boundary}--{eol}").as_bytes());
            out
        })
}

/// 構造化した MHTML か、任意のバイト列
fn any_mhtml_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        structured_mhtml(),
        prop::collection::vec(any::<u8>(), 0..256),
    ]
}

// ======================================================================
// テスト
// ======================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// 任意のバイト列と宣言を与えても、文字コードの判定が panic しないこと
    #[test]
    fn charset_decode_never_panics(
        bytes in prop::collection::vec(any::<u8>(), 0..256),
        declared in prop::option::of(prop::sample::select(CHARSET_LABELS.to_vec())),
        xml in any::<bool>(),
    ) {
        let _ = charset::decode(&bytes, declared, xml);
    }

    /// 壊れた HTML・XML を読み、直列化と補助の書き換えをしても panic しないこと
    #[test]
    fn page_parse_and_serialize_never_panic(text in any_markup(), syntax in any_syntax()) {
        let page = Page::parse(&text, syntax);
        let _ = page.title();
        page.declare_utf8();
        page.set_language("ja");
        page.insert_base("https://example.com/");
        let _ = page.serialize();
    }

    /// 訳す単位を拾い、任意の訳を書き戻しても panic せず、直列化できること
    #[test]
    fn segment_apply_never_panics(
        text in any_markup(),
        syntax in any_syntax(),
        translated in any_markup(),
    ) {
        let page = Page::parse(&text, syntax);
        let units = segment::collect(page.document());
        for unit in &units {
            let _ = unit.apply(&translated);
            let retry = unit.retry_texts();
            let _ = unit.apply_retry(&retry);
            let _ = unit.apply_retry(std::slice::from_ref(&translated));
        }
        let _ = page.serialize();
    }

    /// 訳す単位の原文をそのまま書き戻しても、空白を除いた単位の中身が変わらないこと
    ///
    /// HTML では要素の端の空白が畳まれるため、空白の差は許す
    #[test]
    fn identity_translation_keeps_unit_texts(text in htmlish()) {
        let page = Page::parse(&text, Syntax::Html);
        let units = segment::collect(page.document());
        let before: Vec<String> = units.iter().map(|unit| squeeze(unit.text())).collect();
        for unit in &units {
            let _ = unit.apply(unit.text());
        }
        let reparsed = Page::parse(&page.serialize(), Syntax::Html);
        let after: Vec<String> = segment::collect(reparsed.document())
            .iter()
            .map(|unit: &Unit| squeeze(unit.text()))
            .collect();
        prop_assert_eq!(before, after);
    }

    /// 任意の MHTML を読んで組み直しても panic しないこと
    #[test]
    fn archive_parse_never_panics(bytes in any_mhtml_bytes()) {
        if let Ok(archive) = Archive::parse(&bytes) {
            let _ = archive.root_html();
            let _ = archive.with_root("<p>x</p>");
            let _ = archive.with_frames("<iframe></iframe>", "<p>a</p>", "<p>b</p>");
        }
    }

    /// ルートを入れ替えて組み直した MHTML は、読み直すと入れ替えた HTML が取り出せること
    #[test]
    fn archive_with_root_round_trips(bytes in structured_mhtml(), html in any::<String>()) {
        prop_assume!(!html.contains('\r'));
        if let Ok(archive) = Archive::parse(&bytes) {
            let rebuilt = archive.with_root(&html);
            let reparsed = Archive::parse(&rebuilt).expect("reparse");
            let root = String::from_utf8(reparsed.root_html().bytes).expect("utf-8");
            prop_assert_eq!(root.replace("\r\n", "\n"), html);
        }
    }
}
