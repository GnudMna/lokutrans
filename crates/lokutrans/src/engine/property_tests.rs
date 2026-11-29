//! 文分割・行構成・言語判定の入力耐性テスト
//!
//! 任意の文字列を与えても panic せず、分割が文字を失わないことを確かめる

use proptest::prelude::*;

use crate::detect::{self, DirectionMode, Language, TranslationDirection};
use crate::layout::TextLayout;
use crate::sentence::{self, join_directed_translations, join_translations, split_sentences};

// ======================================================================
// 定数
// ======================================================================

/// 1 つの性質あたりの試行数
const CASES: u32 = 256;
/// 文の切れ目に当たりやすい断片
const FRAGMENTS: [&str; 36] = [
    "Hello",
    "world",
    ". ",
    ".",
    "! ",
    "? ",
    "。",
    "！",
    "？",
    "…",
    "...",
    "Dr. ",
    "Mr.",
    "e.g. ",
    "3.14",
    "v1.2.3",
    "http://a.b/c.d",
    "a@b.com",
    "\"",
    "'",
    "」",
    "』",
    ")",
    "(",
    "「",
    "\n",
    "\n\n",
    "\r\n",
    "  ",
    "- ",
    "1. ",
    "* ",
    "、",
    ", ",
    "日本語",
    "trans-\nlation",
];

// ======================================================================
// 戦略
// ======================================================================

/// 文の区切り記号を含む断片を並べた文字列
fn sentenceish() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(FRAGMENTS.to_vec()), 0..30)
        .prop_map(|parts| parts.concat())
}

/// 任意の文字列か、断片を並べた文字列
fn any_text() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), sentenceish()]
}

/// 訳せる言語のどれか
fn any_language() -> impl Strategy<Value = Language> {
    prop::sample::select(Language::ALL.to_vec())
}

/// 英日・日英と、ほかの言語の組を含む方向
fn any_direction() -> impl Strategy<Value = TranslationDirection> {
    prop_oneof![
        Just(TranslationDirection::EnJa),
        Just(TranslationDirection::JaEn),
        (any_language(), any_language()).prop_map(|(source, target)| {
            TranslationDirection::between(source, target)
                .unwrap_or_else(|| TranslationDirection::with_auto_target(source))
        }),
    ]
}

/// 自動・固定・訳し先だけの固定を含む方向モード
fn any_mode() -> impl Strategy<Value = DirectionMode> {
    prop_oneof![
        Just(DirectionMode::Auto),
        any_direction().prop_map(TranslationDirection::as_mode),
        any_language().prop_map(DirectionMode::Into),
    ]
}

/// 空白をすべて除いた文字列
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

// ======================================================================
// テスト
// ======================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// 文分割は空白以外の文字を失わず、順序も変えず、空の文を作らないこと
    #[test]
    fn split_sentences_keeps_every_character(text in any_text()) {
        let pieces = split_sentences(&text);
        prop_assert!(pieces.iter().all(|piece| !piece.is_empty()));
        prop_assert!(pieces.iter().all(|piece| piece.trim() == *piece));
        prop_assert_eq!(squeeze(&pieces.concat()), squeeze(&text));
    }

    /// 節への分割は、つなげると元の文に戻ること
    #[test]
    fn split_clauses_concatenates_to_input(text in any_text()) {
        prop_assert_eq!(sentence::split_clauses(&text).concat(), text);
    }

    /// 文の結合は panic せず、訳の数が合わなくても空白以外の文字を失わないこと
    #[test]
    fn join_keeps_every_part(
        parts in prop::collection::vec(any::<String>(), 0..8),
        directions in prop::collection::vec(any_direction(), 0..10),
        direction in any_direction(),
    ) {
        let expected: String = parts.iter().map(|part| squeeze(part)).collect();
        prop_assert_eq!(squeeze(&join_translations(direction, &parts)), expected.clone());
        prop_assert_eq!(squeeze(&join_directed_translations(&directions, &parts)), expected);
    }

    /// 行構成の分解と組み直しが panic せず、文は空にならないこと
    #[test]
    fn layout_parse_and_render_never_panic(
        text in any_text(),
        direction in any_direction(),
        short in 0_usize..6,
    ) {
        let layout = TextLayout::parse(&text);
        let sentences = layout.sentences();
        prop_assert!(sentences.iter().all(|sentence| !sentence.trim().is_empty()));
        let parts: Vec<String> = sentences.iter().map(|sentence| (*sentence).to_owned()).collect();
        let _ = layout.render(direction, &parts);
        // 訳が文より少ない場合も組み直せる
        let _ = layout.render(direction, &parts[..short.min(parts.len())]);
    }

    /// 文を原文のまま戻すと、空白以外の文字が行構成を通って残ること
    ///
    /// 単語区切りのハイフンだけは、行末にあれば取り除いてつなぐ
    #[test]
    fn layout_identity_render_keeps_words(text in "[A-Za-z0-9 .,!?\n]{0,80}") {
        let layout = TextLayout::parse(&text);
        let parts: Vec<String> = layout.sentences().iter().map(|s| (*s).to_owned()).collect();
        let rendered = layout.render(TranslationDirection::JaEn, &parts);
        prop_assert_eq!(squeeze(&rendered), squeeze(&text));
    }

    /// 言語判定と方向の解決は任意の文字列で panic しないこと
    #[test]
    fn detection_never_panics(text in any_text(), mode in any_mode()) {
        let _ = detect::analyze_language(&text);
        let _ = detect::detect_language(&text);
        let _ = detect::resolve_direction(mode, &text);
        let _ = detect::resolve_language(mode, &text);
        let _ = detect::guess_source_language(&text);
        for multilingual in [false, true] {
            let direction = detect::resolve_direction_in(mode, &text, multilingual);
            let _ = detect::resolve_language_in(mode, &text, multilingual);
            // 英語と日本語だけを訳す系統では、ほかの言語の組を返さない
            prop_assert!(multilingual || direction.is_en_ja());
        }
    }

    /// 方向とモードはコードを通して元に戻り、任意のコードで panic しないこと
    #[test]
    fn direction_codes_roundtrip(
        direction in any_direction(),
        mode in any_mode(),
        code in any::<String>(),
    ) {
        prop_assert_eq!(TranslationDirection::from_code(&direction.code()), Some(direction));
        prop_assert_eq!(DirectionMode::from_code(&mode.code()), Some(mode));
        let _ = TranslationDirection::from_code(&code);
        let _ = DirectionMode::from_code(&code);
    }
}
