//! `detect` のテスト

use super::script::{ScriptCounts, is_hiragana, is_kanji, is_katakana};
use super::*;

/// 日本語らしい文字列を日本語と判定すること
#[test]
fn detects_japanese() {
    assert_eq!(detect_language("猫はかわいいです。"), Language::Ja);
    assert_eq!(detect_language("カタカナと漢字"), Language::Ja);
    assert_eq!(
        analyze_language("猫はかわいいです。").confidence,
        DetectionConfidence::High
    );
}

/// 英字中心の文字列を英語と判定すること
#[test]
fn detects_english() {
    assert_eq!(detect_language("This is a cat."), Language::En);
    assert_eq!(detect_language("12345"), Language::En);
    assert_eq!(
        analyze_language("This is a cat.").confidence,
        DetectionConfidence::High
    );
    assert_eq!(
        analyze_language("12345").confidence,
        DetectionConfidence::Low
    );
}

/// 仮名があれば英単語が混ざっても日本語と判定すること
#[test]
fn kana_outweighs_latin_loanwords() {
    assert_eq!(detect_language("API の使い方を確認する"), Language::Ja);
    assert_eq!(detect_language("This is 猫です"), Language::Ja);
}

/// 漢字のみは日本語にするが自信は低くすること
#[test]
fn kanji_only_is_japanese_with_low_confidence() {
    let guess = analyze_language("東京都庁");
    assert_eq!(guess.language, Language::Ja);
    assert_eq!(guess.confidence, DetectionConfidence::Low);

    let chinese = analyze_language("今天天气很好");
    assert_eq!(chinese.language, Language::Ja);
    assert_eq!(chinese.confidence, DetectionConfidence::Low);
}

/// ハングルは日本語にしないこと
#[test]
fn hangul_is_not_japanese() {
    let guess = analyze_language("안녕하세요");
    assert_eq!(guess.language, Language::En);
    assert_eq!(guess.confidence, DetectionConfidence::Low);
}

/// 長い英文に仮名が 1 字だけ混ざるときは英語のままにすること
#[test]
fn stray_kana_does_not_flip_long_english() {
    let text = "This is a reasonably long English sentence with a stray あ";
    assert_eq!(detect_language(text), Language::En);
}

/// 自動判定では日本語入力が日英になること
#[test]
fn auto_resolves_japanese_to_ja_en() {
    assert_eq!(
        resolve_direction(DirectionMode::Auto, "今日は晴れです"),
        TranslationDirection::JaEn
    );
}

/// 表示名が空でないこと
#[test]
fn labels_are_nonempty() {
    assert_ne!(Language::En.label(), "");
    assert_ne!(Language::Ja.label(), "");
    assert_ne!(DirectionMode::Auto.description(), "");
}

/// 手動上書きが自動判定より優先されること
#[test]
fn override_wins_over_auto() {
    assert_eq!(
        resolve_direction(DirectionMode::EnJa, "今日は晴れです"),
        TranslationDirection::EnJa
    );
    assert_eq!(
        resolve_direction(DirectionMode::JaEn, "Hello"),
        TranslationDirection::JaEn
    );
    assert!(
        !resolve_language(DirectionMode::EnJa, "今日は晴れです")
            .confidence
            .is_low()
    );
}

/// 固定方向のモードだけが方向を持ち、方向から言語コードと原文の言語が引けること
#[test]
fn fixed_mode_maps_to_direction_and_languages() {
    assert_eq!(DirectionMode::Auto.fixed(), None);
    for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
        assert_eq!(direction.as_mode().fixed(), Some(direction));
    }
    assert_eq!(TranslationDirection::EnJa.target_code(), "ja");
    assert_eq!(TranslationDirection::JaEn.target_code(), "en");
    assert_eq!(TranslationDirection::EnJa.source_language(), Language::En);
    assert_eq!(TranslationDirection::JaEn.source_language(), Language::Ja);
    // 手動モードの言語は自信が高く、入力を見ない
    let guess = resolve_language(DirectionMode::JaEn, "Hello");
    assert_eq!(guess.language, Language::Ja);
    assert_eq!(guess.confidence, DetectionConfidence::High);
}

/// 文字種判定が仮名・漢字・ハングルを分けること
#[test]
fn script_classifiers_split_kana_kanji_hangul() {
    assert!(is_hiragana('あ'));
    assert!(!is_hiragana('ア'));
    assert!(is_katakana('ア'));
    assert!(is_kana('ん'));
    assert!(is_kanji('漢'));
    assert!(!is_kanji('あ'));
    assert!(is_hangul('한'));
    assert!(is_japanese_char('語'));
    assert!(!is_japanese_char('A'));
}

/// 拡張A・互換漢字・拡張B以降も漢字として数えること
#[test]
fn kanji_covers_extension_and_compatibility_blocks() {
    // 拡張A / 互換漢字 / 拡張B (𠮷) / 互換漢字補助 / 拡張G
    for ch in ['\u{3400}', '\u{F900}', '𠮷', '\u{2F800}', '\u{30000}'] {
        assert!(is_kanji(ch), "{ch:?}");
        assert!(is_japanese_char(ch), "{ch:?}");
    }
    // 範囲の外側
    assert!(!is_kanji('\u{33FF}'));
    assert!(!is_kanji('\u{FB00}'));
    // 𠮷だけの入力は漢字のみとして低自信の日本語になる
    let guess = analyze_language("𠮷");
    assert_eq!(guess.language, Language::Ja);
    assert_eq!(guess.confidence, DetectionConfidence::Low);
}

/// 半角カナの濁点・半濁点をカタカナとして数えること
#[test]
fn halfwidth_katakana_includes_voiced_marks() {
    assert!(is_katakana('\u{FF9E}'));
    assert!(is_katakana('\u{FF9F}'));
    assert!(!is_katakana('\u{FFA0}'));
    // 半角カナ「ﾊﾟｿｺﾝ」は濁点類も含めて 5 字すべてカタカナ
    let counts = ScriptCounts::from_text("ﾊﾟｿｺﾝ");
    assert_eq!(counts.katakana, 5);
}

/// 空や記号だけの入力は英語・低自信にすること
#[test]
fn empty_or_symbol_only_is_english_with_low_confidence() {
    let empty = analyze_language("");
    assert_eq!(empty.language, Language::En);
    assert_eq!(empty.confidence, DetectionConfidence::Low);
    let symbols = analyze_language("...");
    assert_eq!(symbols.language, Language::En);
    assert_eq!(symbols.confidence, DetectionConfidence::Low);
}

/// 漢字とラテンが混ざると自信を低くすること
#[test]
fn mixed_kanji_and_latin_is_low_confidence() {
    let guess = analyze_language("Tokyo東京");
    assert_eq!(guess.confidence, DetectionConfidence::Low);
}

/// 自動では文ごとに言語を判定し、日本語の文書中の英文を英日にすること
#[test]
fn sentence_direction_follows_each_sentence_in_auto() {
    let fallback = TranslationDirection::JaEn;
    assert_eq!(
        resolve_sentence_direction_in(
            DirectionMode::Auto,
            "This is an English paragraph.",
            fallback,
            false
        ),
        TranslationDirection::EnJa
    );
    assert_eq!(
        resolve_sentence_direction_in(
            DirectionMode::Auto,
            "これは日本語です。",
            TranslationDirection::EnJa,
            false
        ),
        TranslationDirection::JaEn
    );
}

/// 自信が低い文と語数の少ない英語は文書全体の方向に従うこと
#[test]
fn weak_sentence_inherits_fallback_direction() {
    for fallback in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
        // 漢字のみ・数字のみ・単語 1 つ
        for sentence in ["東京都庁", "12345", "Rust", "Tokyo東京"] {
            assert_eq!(
                resolve_sentence_direction_in(DirectionMode::Auto, sentence, fallback, false),
                fallback,
                "{sentence}"
            );
        }
    }
}

/// 多言語の解決でも、漢字だけの文は日本語・中国語の文書全体の方向に従うこと
#[test]
fn multilingual_kanji_only_sentence_inherits_fallback_direction() {
    let zh_ja = TranslationDirection::between(Language::ZhHans, Language::Ja).expect("zh-ja");
    for fallback in [TranslationDirection::JaEn, zh_ja] {
        for sentence in ["目次", "第一章 総則", "会社概要"] {
            assert_eq!(
                resolve_sentence_direction_in(DirectionMode::Auto, sentence, fallback, true),
                fallback,
                "{sentence}"
            );
        }
    }
    // 日本語で使わない字を含む文は、日本語の文書の中でも中国語として訳す
    assert_eq!(
        resolve_sentence_direction_in(
            DirectionMode::Auto,
            "我们今天在这里说话。",
            TranslationDirection::JaEn,
            true
        ),
        zh_ja
    );
}

/// 漢字を使わない言語の文書では、漢字だけの文を中国語として訳すこと
#[test]
fn multilingual_kanji_only_sentence_stays_chinese_in_other_documents() {
    let between = |source, target| TranslationDirection::between(source, target).expect("pair");
    // 訳し先が自動
    for fallback in [
        TranslationDirection::EnJa,
        between(Language::Fr, Language::Ja),
    ] {
        assert_eq!(
            resolve_sentence_direction_in(DirectionMode::Auto, "中国人民大学", fallback, true),
            between(Language::ZhHans, Language::Ja)
        );
    }
    // 訳し先を英語に固定した英語の文書。全体の方向は英日になるが、中国語の行は英語へ訳す
    assert_eq!(
        resolve_sentence_direction_in(
            DirectionMode::Into(Language::En),
            "中国人民大学",
            TranslationDirection::EnJa,
            true
        ),
        between(Language::ZhHans, Language::En)
    );
}

/// 手動モードは文の内容によらず固定した方向にすること
#[test]
fn sentence_direction_ignores_text_in_manual_mode() {
    let fallback = TranslationDirection::EnJa;
    assert_eq!(
        resolve_sentence_direction_in(DirectionMode::JaEn, "This is English.", fallback, false),
        TranslationDirection::JaEn
    );
    assert_eq!(
        resolve_sentence_direction_in(DirectionMode::EnJa, "これは日本語です。", fallback, false),
        TranslationDirection::EnJa
    );
}

/// 手動モードの `resolve_language` は入力を見ないこと
#[test]
fn resolve_language_manual_ignores_text() {
    let guess = resolve_language(DirectionMode::JaEn, "Hello");
    assert_eq!(guess.language, Language::Ja);
    assert!(!guess.confidence.is_low());
    let auto = resolve_language(DirectionMode::Auto, "Hello");
    assert_eq!(auto.language, Language::En);
}

/// 方向とモードを言語コードで保存し、知らないコードは読み込みで拒むこと
#[test]
fn directions_and_modes_roundtrip_through_codes() {
    let fr_ja = TranslationDirection::between(Language::Fr, Language::Ja).expect("fr-ja");
    for (direction, code) in [
        (TranslationDirection::EnJa, "en-ja"),
        (TranslationDirection::JaEn, "ja-en"),
        (fr_ja, "fr-ja"),
    ] {
        assert_eq!(direction.code(), code);
        assert_eq!(TranslationDirection::from_code(code), Some(direction));
    }
    // 英日・日英はほかの組の形にしない
    assert_eq!(
        TranslationDirection::between(Language::En, Language::Ja),
        Some(TranslationDirection::EnJa)
    );
    assert_eq!(
        TranslationDirection::between(Language::Fr, Language::Fr),
        None
    );
    assert_eq!(TranslationDirection::from_code("ja-ja"), None);

    for (mode, code) in [
        (DirectionMode::Auto, "auto"),
        (DirectionMode::EnJa, "en-ja"),
        (fr_ja.as_mode(), "fr-ja"),
        (DirectionMode::Into(Language::ZhHant), "auto-zh-hant"),
    ] {
        assert_eq!(mode.code(), code);
        assert_eq!(DirectionMode::from_code(code), Some(mode));
    }
    assert_eq!(DirectionMode::from_code("auto-xx"), None);
}

/// 訳す元と訳し先の選択から、自動の訳し先と同じ言語の扱いを含めてモードを作ること
#[test]
fn mode_from_choices_resolves_auto_target() {
    assert_eq!(DirectionMode::from_choices(None, None), DirectionMode::Auto);
    assert_eq!(
        DirectionMode::from_choices(None, Some(Language::Fr)),
        DirectionMode::Into(Language::Fr)
    );
    assert_eq!(
        DirectionMode::from_choices(Some(Language::Ja), None),
        DirectionMode::JaEn
    );
    assert_eq!(
        DirectionMode::from_choices(Some(Language::En), Some(Language::Ja)),
        DirectionMode::EnJa
    );
    // 同じ言語どうしは訳し先を自動にする
    assert_eq!(
        DirectionMode::from_choices(Some(Language::Ja), Some(Language::Ja)),
        DirectionMode::JaEn
    );
    let fr_de = DirectionMode::from_choices(Some(Language::Fr), Some(Language::De));
    assert_eq!(fr_de.source_choice(), Some(Language::Fr));
    assert_eq!(fr_de.target_choice(), Some(Language::De));
    assert!(fr_de.is_multilingual());
}

/// 英語と日本語だけを訳す系統向けに、ほかの言語を含むモードを直すこと
#[test]
fn bilingual_narrows_multilingual_modes() {
    let fr_de = DirectionMode::from_choices(Some(Language::Fr), Some(Language::De));
    assert_eq!(fr_de.bilingual(), DirectionMode::Auto);
    assert_eq!(
        DirectionMode::Into(Language::Ja).bilingual(),
        DirectionMode::EnJa
    );
    assert_eq!(
        DirectionMode::Into(Language::En).bilingual(),
        DirectionMode::JaEn
    );
    assert_eq!(
        DirectionMode::Into(Language::Ko).bilingual(),
        DirectionMode::Auto
    );
    assert!(!DirectionMode::Into(Language::Ja).is_multilingual());
    assert!(DirectionMode::Into(Language::Ko).is_multilingual());
    // 英日・日英だけの解決では、ほかの言語を含むモードでも英日・日英を返す
    assert_eq!(
        resolve_direction_in(fr_de, "これは日本語です。", false),
        TranslationDirection::JaEn
    );
}

/// 多言語の解決では、訳し先だけを固定したモードで原文と訳し先が同じなら自動の訳し先にすること
#[test]
fn multilingual_into_same_language_falls_back_to_auto_target() {
    assert_eq!(
        resolve_direction_in(
            DirectionMode::Into(Language::Ja),
            "これは日本語の文です。",
            true
        ),
        TranslationDirection::JaEn
    );
    assert_eq!(
        resolve_direction_in(
            DirectionMode::Into(Language::Ja),
            "Il fait beau aujourd'hui, allons nous promener dans le parc.",
            true
        ),
        TranslationDirection::between(Language::Fr, Language::Ja).expect("fr-ja")
    );
}
