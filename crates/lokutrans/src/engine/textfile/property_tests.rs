//! テキスト・Markdown・字幕読み込みの入力耐性テスト
//!
//! 任意のバイト列・文字列を与えても panic せず、文字コードの往復・行構成の復元・記法の退避と復元が崩れないことを確かめる

use std::collections::HashSet;

use proptest::prelude::*;

use super::document::{Document, RenderStyle};
use super::{TextFormat, encoding, inline};

// ======================================================================
// 定数
// ======================================================================

/// 1 つの性質あたりの試行数
const CASES: u32 = 256;
/// Markdown・字幕・URL の記法に当たりやすい断片
const FRAGMENTS: [&str; 49] = [
    "# ",
    "## ",
    "```",
    "~~~",
    "- ```",
    "`",
    "``",
    "[",
    "]",
    "](",
    ")",
    "(",
    "![",
    "<",
    ">",
    "<b>",
    "</b>",
    "<code>",
    "</code>",
    "<!--",
    "-->",
    "- ",
    "1. ",
    "> ",
    "| a | b |\n|---|---|\n",
    "---\n",
    "\n",
    "\n\n",
    "  ",
    "\t",
    "http://example.com/a?b=c",
    "https://x.y/z).",
    "word",
    "Hello",
    "日本語",
    "。",
    ". ",
    "Dr. ",
    "[ref]: http://r.example\n",
    "Zxqa",
    "&amp;",
    "WEBVTT\n\n",
    "1\n",
    "00:00:01,000 --> 00:00:02,500\n",
    "00:03.000 --> 00:04.000 align:start\n",
    "{\\an8}",
    "<i>",
    "</i>",
    "<v Bob>",
];

// ======================================================================
// 戦略
// ======================================================================

/// 記法の断片を並べた文字列 (LF のみ)
fn markdownish() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(FRAGMENTS.to_vec()), 0..24)
        .prop_map(|parts| parts.concat())
}

/// 任意の文字列か、記法の断片を並べた文字列
fn any_text() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), markdownish()]
}

fn any_format() -> impl Strategy<Value = TextFormat> {
    prop_oneof![
        Just(TextFormat::Plain),
        Just(TextFormat::Markdown),
        Just(TextFormat::Subtitle)
    ]
}

// ======================================================================
// テスト
// ======================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// 任意のバイト列を読み込んでも panic せず、BOM なし UTF-8 と判定したものは中身を変えないこと
    #[test]
    fn decode_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        if let Ok(decoded) = encoding::decode(&bytes)
            && decoded.encoding == encoding::SourceEncoding::Utf8
        {
            prop_assert_eq!(decoded.text.as_bytes(), bytes.as_slice());
        }
    }

    /// UTF-8 で書き出した本文は同じ本文として読み戻せること
    #[test]
    fn utf8_round_trips(text in any::<String>(), bom in any::<bool>()) {
        prop_assume!(!text.contains('\0'));
        prop_assume!(!text.starts_with('\u{FEFF}'));
        let decoded = encoding::decode(&encoding::encode(&text, bom)).expect("decode");
        prop_assert_eq!(&decoded.text, &text);
        prop_assert_eq!(decoded.encoding.writes_bom(), bom);
    }

    /// 任意の本文を段落に分けて原文のまま組み直すと、元の本文に戻ること
    #[test]
    fn document_render_without_translation_is_identity(
        text in markdownish(),
        format in any_format(),
        crlf in any::<bool>(),
    ) {
        let text = if crlf { text.replace('\n', "\r\n") } else { text };
        let document = Document::parse(&text, format);
        let none = vec![None; document.segments().len()];
        prop_assert_eq!(document.render(&none, RenderStyle::Translated), text);
    }

    /// 段落を訳さずそのまま返しても、本文は変わらず対訳に重複も出ないこと
    #[test]
    fn document_render_with_identity_translation_is_identity(
        text in markdownish(),
        format in any_format(),
    ) {
        let document = Document::parse(&text, format);
        let same: Vec<Option<String>> = document
            .segments()
            .iter()
            .map(|segment| Some(segment.clone()))
            .collect();
        prop_assert_eq!(document.render(&same, RenderStyle::Translated), text.clone());
        prop_assert_eq!(document.render(&same, RenderStyle::Bilingual), text);
    }

    /// 任意の本文を分けて組み直しても panic しないこと
    ///
    /// 訳の長さが合わない場合を含む
    #[test]
    fn document_handles_mismatched_translations(
        text in any_text(),
        format in any_format(),
        translations in prop::collection::vec(prop::option::of(any::<String>()), 0..8),
    ) {
        let document = Document::parse(&text, format);
        let _ = document.render(&translations, RenderStyle::Translated);
        let _ = document.render(&translations, RenderStyle::Bilingual);
    }

    /// 退避したあとのモデル入力をそのまま返すと、原文へ戻ること
    ///
    /// リンク宛先 `](` を含む入力は、括弧を補う補正が働くため対象外とする (panic しないことだけ見る)
    #[test]
    fn protect_then_restore_round_trips(source in any_text(), format in any_format()) {
        let labels = HashSet::new();
        let protected = inline::protect(&source, format, &labels);
        let restored = protected.restore(protected.text());
        if !source.contains("](") {
            prop_assert_eq!(restored, Some(source));
        }
    }

    /// 任意の訳文を戻そうとしても panic しないこと
    #[test]
    fn restore_never_panics(
        source in markdownish(),
        format in any_format(),
        translated in any_text(),
    ) {
        let labels = HashSet::new();
        let protected = inline::protect(&source, format, &labels);
        let _ = protected.restore(&translated);
    }

    /// 退避後の文字列に、退避した記法の中身が残らないこと
    #[test]
    fn protected_text_hides_code_spans(body in "[0-9]{3,10}") {
        let source = format!("Run `{body}` now.");
        let protected = inline::protect(&source, TextFormat::Markdown, &HashSet::new());
        prop_assert!(!protected.text().contains(&body));
    }
}
