//! `glossary` のテスト

use std::fs;

use super::*;
use crate::test_support::TempDir;

/// 原文に接頭辞が含まれないときの `index` 番目のプレースホルダ
fn ph(index: usize) -> String {
    placeholder(PLACEHOLDER_PREFIXES[0], index)
}

fn glossary(entries: &[(&str, &str, GlossaryScope)]) -> Glossary {
    Glossary {
        entries: entries
            .iter()
            .map(|(source, target, scope)| {
                let (source_language, target_language) = match scope {
                    GlossaryScope::JaEn => (Language::Ja, Language::En),
                    GlossaryScope::EnJa | GlossaryScope::Both => (Language::En, Language::Ja),
                };
                GlossaryEntry {
                    source: (*source).to_owned(),
                    target: (*target).to_owned(),
                    source_language,
                    target_language,
                    bidirectional: *scope == GlossaryScope::Both,
                }
            })
            .collect(),
    }
}

/// 英日で元語句を指定訳へ戻せること
#[test]
fn protect_replaces_english_term_on_en_ja() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::Both)]);
    let (protected, restore) = book.protect("Use OpenAI today.", TranslationDirection::EnJa);
    assert!(!protected.contains("OpenAI"));
    assert_eq!(restore.count(), 1);
    assert_eq!(
        restore.apply(&format!("Use {} today.", ph(0))),
        "Use オープンエーアイ today."
    );
}

/// 大文字小文字だけ違う語句は同じ範囲で上書きし、件数を消費しないこと
#[test]
fn add_overwrites_case_insensitively() {
    let mut book = Glossary::default();
    assert_eq!(book.add("Apple", "アップル", GlossaryScope::EnJa), Ok(true));
    assert_eq!(book.add("apple", "林檎", GlossaryScope::EnJa), Ok(false));
    assert_eq!(book.entries.len(), 1);
    assert_eq!(book.entries[0].target, "林檎");
    // 範囲が違えば別の項目として残す
    assert_eq!(book.add("APPLE", "リンゴ", GlossaryScope::Both), Ok(true));
    assert_eq!(book.entries.len(), 2);
}

/// 同じ語句は範囲を絞った指定を「両方向」より優先すること
#[test]
fn scoped_entry_beats_both_for_same_term() {
    for order in [[0, 1], [1, 0]] {
        let all = [
            ("Apple", "両方向", GlossaryScope::Both),
            ("apple", "英日のみ", GlossaryScope::EnJa),
        ];
        let book = glossary(&[all[order[0]], all[order[1]]]);
        let (_, restore) = book.protect("Apple", TranslationDirection::EnJa);
        assert_eq!(restore.count(), 1);
        assert_eq!(restore.apply(&ph(0)), "英日のみ");
    }
}

/// 長い語句を先に当てること
#[test]
fn protect_prefers_longer_match() {
    let book = glossary(&[
        ("API", "エーピーアイ", GlossaryScope::EnJa),
        ("REST API", "REST エーピーアイ", GlossaryScope::EnJa),
    ]);
    let (protected, restore) = book.protect("Call the REST API.", TranslationDirection::EnJa);
    assert_eq!(restore.count(), 1);
    let restored = restore.apply(&protected.replace(&ph(0), "X"));
    assert!(restored.contains('X'));
    let restored = restore.apply(&ph(0));
    assert_eq!(restored, "REST エーピーアイ");
}

/// ラテン語は単語の途中を置き換えないこと
#[test]
fn latin_term_uses_word_boundary() {
    let book = glossary(&[("AI", "人工知能", GlossaryScope::EnJa)]);
    let (protected, restore) = book.protect("OpenAI and AI.", TranslationDirection::EnJa);
    assert!(protected.contains("OpenAI"));
    assert_eq!(restore.count(), 1);
    assert_eq!(restore.apply(&ph(0)), "人工知能");
}

/// 英字の大文字小文字を区別せずに照合すること
#[test]
fn latin_term_ignores_case() {
    let book = glossary(&[("GitHub", "ギットハブ", GlossaryScope::EnJa)]);
    let (protected, restore) =
        book.protect("github and GITHUB and GitHub", TranslationDirection::EnJa);
    assert_eq!(restore.count(), 3);
    assert_eq!(protected, format!("{} and {} and {}", ph(0), ph(1), ph(2)));
    // 大文字小文字だけ違う登録は重複として 1 件にまとめる
    let book = glossary(&[
        ("GitHub", "ギットハブ", GlossaryScope::EnJa),
        ("github", "ギットハブ", GlossaryScope::EnJa),
    ]);
    let (_, restore) = book.protect("GitHub", TranslationDirection::EnJa);
    assert_eq!(restore.count(), 1);
}

/// 空白や記号を含む英字の語句も単語境界を守ること
#[test]
fn latin_phrase_uses_word_boundary() {
    let book = glossary(&[
        ("New York", "ニューヨーク", GlossaryScope::EnJa),
        ("Node.js", "ノード", GlossaryScope::EnJa),
    ]);
    let (protected, restore) = book.protect(
        "New Yorker, new york, Node.jsx, node.js, Node.js.",
        TranslationDirection::EnJa,
    );
    // New Yorker と Node.jsx は当てない
    assert_eq!(restore.count(), 3);
    assert!(protected.contains("New Yorker"));
    assert!(protected.contains("Node.jsx"));
    // 記号で終わる語句は後ろの文字を問わず当てる
    let book = glossary(&[("C++", "シープラスプラス", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("C++11 and C++", TranslationDirection::EnJa);
    assert_eq!(restore.count(), 2);
}

/// 残った元語句の戻しも大文字小文字を区別せず、空白を含む語句の境界を守ること
#[test]
fn leftover_ignores_case_and_keeps_boundary() {
    let book = glossary(&[("New York", "ニューヨーク", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("New York", TranslationDirection::EnJa);
    assert_eq!(
        restore.apply("new york and New Yorker"),
        "ニューヨーク and New Yorker"
    );
}

/// ASCII 以外の文字で書く語も単語の途中を置き換えないこと
///
/// 分解形のアクセントやデーヴァナーガリーの結合文字も語の一部とする
#[test]
fn non_ascii_word_uses_word_boundary() {
    for (term, text) in [
        ("кот", "который скот кот2"),
        ("cole", "école"),
        ("cole", "e\u{301}cole"),
        ("cafe", "cafe\u{301}"),
        ("ελ", "Ελλάδα"),
        ("क", "क्या"),
        ("한국", "대한국"),
        ("كتاب", "الكتاب"),
    ] {
        let book = glossary(&[(term, "x", GlossaryScope::EnJa)]);
        let (_, restore) = book.protect(text, TranslationDirection::EnJa);
        assert_eq!(restore.count(), 0, "{term} / {text}");
    }
}

/// 単語として現れる語句と、空白で区切らない言語の語句は当てること
///
/// 韓国語の助詞や、後ろに続く日本語は別の語とみなす
#[test]
fn term_matches_at_word_boundary_in_any_script() {
    for (term, text) in [
        ("кот", "Это кот."),
        ("école", "l'école"),
        ("한국", "한국에서"),
        ("API", "APIを使う"),
        ("API", "API를"),
        ("ไทย", "ภาษาไทย"),
        ("東京", "東京都"),
    ] {
        let book = glossary(&[(term, "x", GlossaryScope::EnJa)]);
        let (_, restore) = book.protect(text, TranslationDirection::EnJa);
        assert_eq!(restore.count(), 1, "{term} / {text}");
    }
}

/// ASCII 以外の文字も大文字小文字を区別せずに照合し、戻せること
///
/// 大文字と小文字でバイト長が違う文字も扱う
#[test]
fn non_ascii_term_ignores_case() {
    for (term, text) in [
        ("Кот", "кот КОТ"),
        ("école", "École ÉCOLE"),
        ("οδός", "ΟΔΌΣ οδόσ"),
        ("ß", "ẞ ß"),
        ("k", "\u{212a} K"),
    ] {
        let book = glossary(&[(term, "x", GlossaryScope::EnJa)]);
        let (protected, restore) = book.protect(text, TranslationDirection::EnJa);
        assert_eq!(restore.count(), 2, "{term} / {text}");
        assert_eq!(protected, format!("{} {}", ph(0), ph(1)));
        // 残った元語句の戻しも同じ照合にする
        assert_eq!(restore.apply(text), "x x", "{term} / {text}");
    }
}

/// 大文字小文字だけ違う語句は ASCII 以外でも上書きすること
#[test]
fn add_overwrites_non_ascii_case_variant() {
    let mut book = Glossary::default();
    assert_eq!(book.add("Кот", "a", GlossaryScope::EnJa), Ok(true));
    assert_eq!(book.add("кот", "b", GlossaryScope::EnJa), Ok(false));
}

/// 日本語は部分一致すること
#[test]
fn japanese_term_matches_substring() {
    let book = glossary(&[("経済産業省", "METI", GlossaryScope::JaEn)]);
    let (protected, restore) = book.protect("経済産業省は発表した。", TranslationDirection::JaEn);
    assert!(!protected.contains("経済産業省"));
    assert_eq!(restore.apply(&ph(0)), "METI");
}

/// 長い日本語の語句の内側に短い語句が含まれても panic せず長い方を当てること
#[test]
fn japanese_overlap_prefers_longer_without_panic() {
    let book = glossary(&[
        ("京都", "Kyoto", GlossaryScope::JaEn),
        ("東京都", "Tokyo Metropolis", GlossaryScope::JaEn),
    ]);
    let (protected, restore) = book.protect("東京都と京都", TranslationDirection::JaEn);
    // 「東京都」内の「京都」は飛ばし、単独の「京都」だけを当てる
    assert_eq!(restore.count(), 2);
    assert_eq!(protected, format!("{}と{}", ph(0), ph(1)));
    // 戻すと各語句の指定訳になる
    assert_eq!(restore.apply(&protected), "Tokyo MetropolisとKyoto");
}

/// 重なりを飛ばしたあとも同じ語句の後続の出現を当てること
#[test]
fn japanese_overlap_keeps_matching_after_skip() {
    let book = glossary(&[
        ("都", "to", GlossaryScope::JaEn),
        ("東京都", "Tokyo Metropolis", GlossaryScope::JaEn),
    ]);
    let (protected, restore) = book.protect("東京都の都", TranslationDirection::JaEn);
    // 「東京都」末尾の「都」を飛ばしたあと、後ろの「都」を当てる
    assert_eq!(restore.count(), 2);
    assert_eq!(restore.apply(&protected), "Tokyo Metropolisのto");
}

/// 両方向の日英では訳し先を探して元へ戻すこと
#[test]
fn both_scope_reverses_on_ja_en() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::Both)]);
    let (protected, restore) = book.protect("オープンエーアイを使う", TranslationDirection::JaEn);
    assert!(!protected.contains("オープンエーアイ"));
    assert_eq!(restore.apply(&ph(0)), "OpenAI");
}

/// プレースホルダが消えても残った元語句を訳へ戻すこと
#[test]
fn restore_replaces_leftover_source_term() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("Use OpenAI.", TranslationDirection::EnJa);
    assert_eq!(restore.apply("Use OpenAI."), "Use オープンエーアイ.");
    assert_eq!(
        restore.apply("OpenAI and OpenAI."),
        "オープンエーアイ and オープンエーアイ."
    );
}

/// 残った元語句の戻しでもラテン語は単語境界を守ること
#[test]
fn leftover_latin_keeps_word_boundary() {
    let book = glossary(&[("AI", "人工知能", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("AI", TranslationDirection::EnJa);
    assert_eq!(restore.apply("OpenAI and AI"), "OpenAI and 人工知能");
}

/// 範囲外の方向では何もしないこと
#[test]
fn unused_scope_is_ignored() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::EnJa)]);
    let (protected, restore) = book.protect("オープンエーアイ", TranslationDirection::JaEn);
    assert_eq!(protected, "オープンエーアイ");
    assert_eq!(restore.count(), 0);
}

/// 空や長すぎる追加を拒否すること
#[test]
fn add_rejects_empty_and_too_long() {
    let mut book = Glossary::default();
    assert_eq!(
        book.add("  ", "x", GlossaryScope::Both),
        Err(GlossaryAddError::Empty)
    );
    let long = "あ".repeat(MAX_TERM_CHARS + 1);
    assert_eq!(
        book.add(&long, "x", GlossaryScope::Both),
        Err(GlossaryAddError::TooLong)
    );
    assert!(
        book.add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
            .is_ok()
    );
    assert!(
        !book
            .add("OpenAI", "別訳", GlossaryScope::Both)
            .expect("overwrite")
    );
    assert_eq!(book.entries[0].target, "別訳");
}

/// 保存した用語集を読み戻せること
#[test]
fn roundtrip_persists_entries() {
    let dir = TempDir::new("glossary-roundtrip");
    let path = dir.join("glossary.toml");
    let mut book = Glossary::default();
    book.add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
        .expect("add");
    book.save_to(&path).expect("save");
    let loaded = Glossary::load_from(&path).expect("load");
    assert_eq!(loaded, book);
}

/// 表示名が空でないこと
#[test]
fn scope_labels_are_nonempty() {
    assert_ne!(GlossaryScope::EnJa.label(), "");
    assert_ne!(GlossaryScope::JaEn.label(), "");
    assert_ne!(GlossaryScope::Both.label(), "");
}

/// 範囲が指定方向にだけ当たること
#[test]
fn scope_applies_only_to_matching_direction() {
    assert!(GlossaryScope::Both.applies_to(TranslationDirection::EnJa));
    assert!(GlossaryScope::Both.applies_to(TranslationDirection::JaEn));
    assert!(GlossaryScope::EnJa.applies_to(TranslationDirection::EnJa));
    assert!(!GlossaryScope::EnJa.applies_to(TranslationDirection::JaEn));
    assert!(GlossaryScope::JaEn.applies_to(TranslationDirection::JaEn));
    assert!(!GlossaryScope::JaEn.applies_to(TranslationDirection::EnJa));
}

/// 件数上限では新規追加を拒否し、既存の上書きは許すこと
#[test]
fn add_rejects_too_many_but_allows_overwrite() {
    let mut book = Glossary::default();
    for index in 0..MAX_GLOSSARY_ENTRIES {
        book.add(
            &format!("src{index}"),
            &format!("tgt{index}"),
            GlossaryScope::Both,
        )
        .expect("add");
    }
    assert_eq!(
        book.add("new", "新しい", GlossaryScope::Both),
        Err(GlossaryAddError::TooMany)
    );
    assert!(
        !book
            .add("src0", "上書き", GlossaryScope::Both)
            .expect("overwrite")
    );
    assert_eq!(book.entries[0].target, "上書き");
    assert_eq!(book.entries.len(), MAX_GLOSSARY_ENTRIES);
}

/// プレースホルダの添字を英小文字で振り、26 件目以降は 2 文字にすること
#[test]
fn placeholder_uses_letter_suffix() {
    assert_eq!(ph(0), "Zxqa");
    assert_eq!(ph(25), "Zxqz");
    assert_eq!(ph(26), "Zxqaa");
    assert_eq!(ph(27), "Zxqab");
    assert_eq!(ph(26 + 26 * 26), "Zxqaaa");
}

/// 原文に含まれる接頭辞は避けること
#[test]
fn protect_avoids_prefix_found_in_source() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::EnJa)]);
    let (protected, restore) = book.protect("ZXQ team uses OpenAI.", TranslationDirection::EnJa);
    assert_eq!(protected, "ZXQ team uses Qzva.");
    // 原文由来の ZXQ はそのまま残る
    assert_eq!(
        restore.apply("ZXQ チームは Qzva を使う。"),
        "ZXQ チームは オープンエーアイ を使う。"
    );
}

/// モデルが大文字小文字を変えたり空白を挟んだりしても戻すこと
#[test]
fn restore_tolerates_case_and_spacing() {
    let book = glossary(&[
        ("山田", "Yamada-san", GlossaryScope::JaEn),
        ("鈴木", "Suzuki-san", GlossaryScope::JaEn),
    ]);
    let (protected, restore) =
        book.protect("山田さんは鈴木さんと話した。", TranslationDirection::JaEn);
    assert_eq!(protected, "ZxqaさんはZxqbさんと話した。");
    // ZxQb (大文字化) と Zx qb (空白挿入) のどちらも当てる
    assert_eq!(
        restore.apply("ZXQA spoke with ZxQb."),
        "Yamada-san spoke with Suzuki-san."
    );
    assert_eq!(
        restore.apply("Zx qa spoke with Zxq b."),
        "Yamada-san spoke with Suzuki-san."
    );
}

/// 英数字に続くプレースホルダ風の綴りは当てないこと
#[test]
fn restore_ignores_placeholder_inside_word() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("OpenAI", TranslationDirection::EnJa);
    assert_eq!(restore.apply("xZxqa Zxqabc"), "xZxqa Zxqabc");
    assert_eq!(restore.apply("(Zxqa)"), "(オープンエーアイ)");
}

/// 戻した訳がほかのプレースホルダに見えても置き換えないこと
#[test]
fn restore_does_not_rescan_inserted_target() {
    let book = glossary(&[
        ("alpha", "Zxqb", GlossaryScope::EnJa),
        ("beta", "ベータ", GlossaryScope::EnJa),
    ]);
    let (protected, restore) = book.protect("alpha beta", TranslationDirection::EnJa);
    assert_eq!(protected, "Zxqa Zxqb");
    assert_eq!(restore.apply("Zxqa と Zxqb"), "Zxqb と ベータ");
}

/// 訳が原語を含んでも、戻し済みの訳に取りこぼし補正をかけないこと
#[test]
fn leftover_does_not_touch_restored_target() {
    let book = glossary(&[("Rust", "Rust 言語", GlossaryScope::EnJa)]);
    let (protected, restore) = book.protect("Rust and Rust.", TranslationDirection::EnJa);
    assert_eq!(protected, "Zxqa and Zxqb.");
    // 2 つ目のプレースホルダが落ち、原語のまま出力された
    assert_eq!(restore.apply("Zxqa と Rust。"), "Rust 言語 と Rust 言語。");
}

/// プレースホルダが全部消えても、置き換えた訳をさらに置き換えないこと
#[test]
fn leftover_does_not_rescan_replaced_target() {
    let book = glossary(&[("Rust", "Rust 言語", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("Rust and Rust.", TranslationDirection::EnJa);
    assert_eq!(restore.apply("Rust と Rust。"), "Rust 言語 と Rust 言語。");
}

/// 追加失敗の表示が空でないこと
#[test]
fn add_error_messages_are_nonempty() {
    assert_ne!(GlossaryAddError::Empty.message(), "");
    assert_ne!(GlossaryAddError::TooLong.message(), "");
    assert_ne!(GlossaryAddError::TooMany.message(), "");
}

/// 指定位置を消し、範囲外は何もしないこと
#[test]
fn remove_drops_entry_and_ignores_oob() {
    let mut book = glossary(&[
        ("A", "ア", GlossaryScope::Both),
        ("B", "イ", GlossaryScope::Both),
    ]);
    assert!(book.remove(0));
    assert_eq!(book.entries.len(), 1);
    assert_eq!(book.entries[0].source, "B");
    assert!(!book.remove(3));
    assert!(!book.remove(1));
}

/// 空の入力や空の用語集では原文のままであること
#[test]
fn protect_is_noop_when_empty() {
    let empty = Glossary::default();
    let (protected, restore) = empty.protect("hello", TranslationDirection::EnJa);
    assert_eq!(protected, "hello");
    assert_eq!(restore.count(), 0);

    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::Both)]);
    let (protected, restore) = book.protect("", TranslationDirection::EnJa);
    assert_eq!(protected, "");
    assert_eq!(restore.count(), 0);
}

/// 同じ語句が複数回あってもすべて退避すること
#[test]
fn protect_replaces_repeated_terms() {
    let book = glossary(&[("OpenAI", "オープンエーアイ", GlossaryScope::Both)]);
    let (protected, restore) = book.protect("OpenAI and OpenAI.", TranslationDirection::EnJa);
    assert_eq!(restore.count(), 2);
    assert!(!protected.contains("OpenAI"));
    assert_eq!(
        restore.apply(&format!("{} and {}.", ph(0), ph(1))),
        "オープンエーアイ and オープンエーアイ."
    );
}

/// URL とメールアドレスの中の語句は置き換えないこと
///
/// 同じ文の地の文にある語句は置き換える
#[test]
fn protect_keeps_urls_and_emails() {
    let book = glossary(&[("rust", "ラスト", GlossaryScope::Both)]);
    for literal in [
        "https://www.rust-lang.org",
        "HTTP://example.com/rust?q=rust#rust",
        "ssh://git@example.com/rust.git",
        "https://de.example.org/wiki/für-rust",
        "www.rust-lang.org",
        "rust@example.com",
        "dev.rust+news@mail.rust-lang.org",
    ] {
        let text = format!("Rust: ({literal}), rust.");
        let (protected, restore) = book.protect(&text, TranslationDirection::EnJa);
        assert_eq!(
            protected,
            format!("{}: ({}), {}.", ph(0), ph(1), ph(2)),
            "{literal}"
        );
        assert_eq!(restore.count(), 2, "{literal}");
        assert_eq!(
            restore.restore(&protected),
            Some(format!("ラスト: ({literal}), ラスト.")),
            "{literal}"
        );
    }
}

/// `mailto:` の後ろのメールアドレスの中の語句は置き換えないこと
#[test]
fn protect_keeps_email_after_mailto() {
    let book = glossary(&[("rust", "ラスト", GlossaryScope::Both)]);
    let (protected, restore) = book.protect("mailto:rust@example.com", TranslationDirection::EnJa);
    assert_eq!(protected, format!("mailto:{}", ph(0)));
    assert_eq!(restore.count(), 0);
}

/// `_` で強調した URL とメールアドレスの中の語句は置き換えないこと
#[test]
fn protect_keeps_underscored_literals() {
    let book = glossary(&[("rust", "ラスト", GlossaryScope::Both)]);
    for text in [
        "_admin@rust-lang.org_",
        "__admin@rust-lang.org__.",
        "_www.rust-lang.org_",
        "_https://rust-lang.org_",
    ] {
        let (_, restore) = book.protect(text, TranslationDirection::EnJa);
        assert_eq!(restore.count(), 0, "{text}");
    }
}

/// 記号で囲んだ URL は、URL 全体を登録した語句が当たること
#[test]
fn protect_replaces_whole_url_wrapped_in_marks() {
    let book = glossary(&[("https://a.com", "公式サイト", GlossaryScope::EnJa)]);
    for (open, close) in [("`", "`"), ("**", "**"), ("*", "*"), ("~~", "~~")] {
        let text = format!("See {open}https://a.com{close}.");
        let (protected, _) = book.protect(&text, TranslationDirection::EnJa);
        assert_eq!(protected, format!("See {open}{}{close}.", ph(0)), "{text}");
    }
}

/// URL やメールアドレスでない並びの語句は置き換えること
#[test]
fn protect_replaces_terms_next_to_literal_like_text() {
    let book = glossary(&[("rust", "ラスト", GlossaryScope::Both)]);
    for text in [
        "@rust",
        "rust@localhost",
        "rust://",
        "www. rust",
        "rust.org",
    ] {
        let (_, restore) = book.protect(text, TranslationDirection::EnJa);
        assert_eq!(restore.count(), 1, "{text}");
    }
}

/// 日本語が空白なしで続く URL は、日本語の手前で終わること
#[test]
fn protect_ends_url_before_unspaced_text() {
    let book = glossary(&[("参照", "reference", GlossaryScope::JaEn)]);
    for text in [
        "https://example.com/参照",
        "rust@example.com参照",
        "www.example.com参照",
    ] {
        let (_, restore) = book.protect(text, TranslationDirection::JaEn);
        assert_eq!(restore.count(), 1, "{text}");
    }
}

/// URL やメールアドレスの全体を含む語句は置き換えること
#[test]
fn protect_replaces_term_covering_whole_literal() {
    let book = glossary(&[("rust@example.com", "窓口", GlossaryScope::EnJa)]);
    let (protected, restore) = book.protect("Ask rust@example.com.", TranslationDirection::EnJa);
    assert_eq!(protected, format!("Ask {}.", ph(0)));
    assert_eq!(restore.count(), 1);
}

/// URL やメールアドレスが一部だけ一致する訳は、残っていないとみなすこと
#[test]
fn keeps_literals_compares_whole_literals() {
    let book = Glossary::default();
    let (_, restore) = book.protect(
        "See https://a.com and https://a.com/b.",
        TranslationDirection::EnJa,
    );
    assert!(restore.keeps_literals("https://a.com/b と https://a.com を参照。"));
    // 末尾に足された文字や、別の URL の一部は数えない
    assert!(!restore.keeps_literals("https://a.com/b と https://a.comm を参照。"));
    assert!(!restore.keeps_literals("https://a.com/b を参照。"));
}

/// 取りこぼし補正でも URL とメールアドレスを書き換えないこと
#[test]
fn leftover_keeps_urls_and_emails() {
    let book = glossary(&[("rust", "ラスト", GlossaryScope::EnJa)]);
    let (_, restore) = book.protect("rust", TranslationDirection::EnJa);
    assert_eq!(
        restore.apply("rust https://rust-lang.org rust@example.com"),
        "ラスト https://rust-lang.org rust@example.com"
    );
}

/// 用語が無くても URL とメールアドレスを退避し、原文のまま戻すこと
#[test]
fn protect_keeps_literals_without_terms() {
    let book = Glossary::default();
    let text = "Mail a@example.com or see www.example.com.";
    let (protected, restore) = book.protect(text, TranslationDirection::EnJa);
    assert_eq!(protected, format!("Mail {} or see {}.", ph(0), ph(1)));
    assert_eq!(restore.count(), 0);
    assert!(!restore.is_literal_only());
    assert_eq!(restore.restore(&protected).as_deref(), Some(text));
    // 目印が消えた訳は戻せない
    assert_eq!(restore.restore("メールしてください"), None);
    // URL だけの文は訳す文字が無い
    let (_, restore) = book.protect("<https://example.com>.", TranslationDirection::EnJa);
    assert!(restore.is_literal_only());
}

/// 壊れた TOML は退避し、空の用語集で起動できること
#[test]
fn recover_corrupt_toml_backs_up_and_returns_empty() {
    let dir = TempDir::new("glossary-corrupt");
    let path = dir.join("glossary.toml");
    fs::write(&path, "entries = [[[[").expect("write");
    let loaded = Glossary::load_recovering(&path);
    assert!(loaded.persistable);
    assert_eq!(loaded.glossary.entries, []);
    assert!(loaded.warning.is_some());
    let bak = crate::persist::sibling_backup_path(&path);
    assert!(bak.is_file());
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "entries = [[[[");
    // 本ファイルは空の用語集へ書き戻され、次回起動で警告が繰り返されない
    let reloaded = Glossary::load_recovering(&path);
    assert!(reloaded.warning.is_none());
    assert_eq!(reloaded.glossary.entries, []);
}

/// 退避できないときは本ファイルを書き換えず保存不可にすること
#[test]
fn recover_without_backup_does_not_overwrite_or_persist() {
    let dir = TempDir::new("glossary-nobak");
    let path = dir.join("glossary.toml");
    fs::write(&path, "entries = [[[[not-toml").expect("write");
    let bak = crate::persist::sibling_backup_path(&path);
    fs::create_dir_all(&bak).expect("bak dir");
    let loaded = Glossary::load_recovering(&path);
    assert!(!loaded.persistable);
    assert_eq!(loaded.glossary.entries, []);
    assert_eq!(
        fs::read_to_string(&path).expect("original"),
        "entries = [[[[not-toml"
    );
}

/// 壊れた項目は読み込み時に落とすこと
#[test]
fn load_sanitizes_empty_entries() {
    let dir = TempDir::new("glossary-sanitize");
    let path = dir.join("glossary.toml");
    fs::write(
        &path,
        "[[entries]]\nsource = \"\"\ntarget = \"x\"\nsource_language = \"en\"\ntarget_language = \"ja\"\n\n[[entries]]\nsource = \"OpenAI\"\ntarget = \"オープンエーアイ\"\nsource_language = \"en\"\ntarget_language = \"ja\"\nbidirectional = true\n",
    )
    .expect("write");
    let loaded = Glossary::load_from(&path).expect("load");
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].source, "OpenAI");
}

fn fr_ja() -> TranslationDirection {
    TranslationDirection::between(Language::Fr, Language::Ja).expect("fr-ja")
}

fn ja_fr() -> TranslationDirection {
    TranslationDirection::between(Language::Ja, Language::Fr).expect("ja-fr")
}

/// 片方向の用語は、その言語の組で訳すときだけ使うこと
#[test]
fn one_way_entry_applies_only_to_its_pair() {
    let mut glossary = Glossary::default();
    glossary
        .add_between("Paris", "パリ市", Language::Fr, Language::Ja, false)
        .expect("add");

    let (protected, restore) = glossary.protect("J'habite à Paris.", fr_ja());
    assert_eq!(restore.count(), 1);
    assert!(!protected.contains("Paris"));
    assert_eq!(
        restore.apply(&format!("私は{}に住んでいる。", ph(0))),
        "私はパリ市に住んでいる。"
    );

    // 逆の組・英日では使わない
    assert_eq!(glossary.protect("パリ市に住む。", ja_fr()).1.count(), 0);
    assert_eq!(
        glossary
            .protect("I live in Paris.", TranslationDirection::EnJa)
            .1
            .count(),
        0
    );
}

/// 両方向の用語は、逆の組では訳し先を探して元の語句へ戻すこと
#[test]
fn bidirectional_entry_applies_in_reverse() {
    let mut glossary = Glossary::default();
    glossary
        .add_between(
            "Lokutrans",
            "ロクトランス",
            Language::Fr,
            Language::Ja,
            true,
        )
        .expect("add");
    let (_, restore) = glossary.protect("ロクトランスを使う。", ja_fr());
    assert_eq!(restore.count(), 1);
    assert_eq!(
        restore.apply(&format!("J'utilise {}.", ph(0))),
        "J'utilise Lokutrans."
    );
}

/// 英語と日本語の組も言語を保存し、日英の両方向は英語側を元にそろえること
#[test]
fn en_ja_pairs_store_languages() {
    let mut glossary = Glossary::default();
    glossary
        .add_between("OpenAI", "オープンAI社", Language::En, Language::Ja, false)
        .expect("en-ja");
    glossary
        .add_between("東京", "Tokyo", Language::Ja, Language::En, false)
        .expect("ja-en");
    glossary
        .add_between(
            "ロクトランス",
            "Lokutrans",
            Language::Ja,
            Language::En,
            true,
        )
        .expect("ja-en both");
    let shapes: Vec<_> = glossary
        .entries
        .iter()
        .map(|entry| (entry.languages(), entry.bidirectional))
        .collect();
    assert_eq!(
        shapes,
        vec![
            ((Language::En, Language::Ja), false),
            ((Language::Ja, Language::En), false),
            ((Language::En, Language::Ja), true),
        ]
    );
    assert_eq!(glossary.entries[2].source, "Lokutrans");
    assert_eq!(glossary.entries[2].label(), "英語 ⇄ 日本語");
    assert_eq!(glossary.entries[1].label(), "日本語 → 英語");
}

/// 同じ言語どうしの組は断ること
#[test]
fn add_between_rejects_same_language() {
    let mut glossary = Glossary::default();
    assert_eq!(
        glossary.add_between("a", "b", Language::Fr, Language::Fr, false),
        Err(GlossaryAddError::SameLanguage)
    );
}

/// 同じ組と向きで同じ元語句なら上書きし、組が違えば別の用語として足すこと
#[test]
fn add_between_overwrites_only_same_pair() {
    let mut glossary = Glossary::default();
    assert_eq!(
        glossary.add_between("Paris", "パリ", Language::Fr, Language::Ja, false),
        Ok(true)
    );
    assert_eq!(
        glossary.add_between("paris", "パリ市", Language::Fr, Language::Ja, false),
        Ok(false)
    );
    assert_eq!(
        glossary.add_between("Paris", "Parigi", Language::Fr, Language::It, false),
        Ok(true)
    );
    assert_eq!(glossary.entries.len(), 2);
    assert_eq!(glossary.entries[0].target, "パリ市");
}

/// 言語の組を保存して読み戻し、同じ言語どうしの用語は読み込みで落とすこと
#[test]
fn language_pairs_roundtrip_and_broken_pairs_are_dropped() {
    let dir = TempDir::new("glossary-languages");
    let path = dir.path().join("glossary.toml");
    let mut glossary = Glossary::default();
    glossary
        .add_between("Paris", "パリ", Language::Fr, Language::Ja, true)
        .expect("add");
    glossary.save_to(&path).expect("save");
    let raw = fs::read_to_string(&path).expect("read");
    assert!(raw.contains("source_language = \"fr\""));
    assert_eq!(Glossary::load_from(&path).expect("load"), glossary);

    fs::write(
        &path,
        "[[entries]]\nsource = \"c\"\ntarget = \"d\"\nsource_language = \"de\"\ntarget_language = \"de\"\n\n\
         [[entries]]\nsource = \"e\"\ntarget = \"f\"\nsource_language = \"en\"\ntarget_language = \"ja\"\n",
    )
    .expect("write");
    let loaded = Glossary::load_from(&path).expect("load");
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].source, "e");
}

/// 言語の無い用語を含むファイルは不正として扱うこと
#[test]
fn entries_without_languages_are_parse_errors() {
    let dir = TempDir::new("glossary-no-languages");
    let path = dir.path().join("glossary.toml");
    fs::write(
        &path,
        "[[entries]]\nsource = \"OpenAI\"\ntarget = \"オープンエーアイ\"\n",
    )
    .expect("write");
    assert!(matches!(
        Glossary::load_from(&path),
        Err(Error::Config(crate::error::ConfigError::Parse(_)))
    ));
}

/// 1 文字の違いや過不足があるプレースホルダも指定訳へ戻すこと
#[test]
fn restore_accepts_near_placeholder() {
    let mut glossary = Glossary::default();
    glossary
        .add("Rust", "ラスト", GlossaryScope::EnJa)
        .expect("add");
    let (_, restore) = glossary.protect("Rust is new.", TranslationDirection::EnJa);
    for broken in ["Zxqas", "Zxq", "Xxqa", "Zxqo"] {
        assert_eq!(
            restore.restore(&format!("The {broken} is new.")).as_deref(),
            Some("The ラスト is new."),
            "{broken}"
        );
    }
}

/// 戻しきれないプレースホルダがあるときは文を返さないこと
#[test]
fn restore_rejects_broken_placeholder() {
    let mut glossary = Glossary::default();
    for (source, target) in [("alpha", "アルファ"), ("beta", "ベータ")] {
        glossary
            .add(source, target, GlossaryScope::EnJa)
            .expect("add");
    }
    let (_, restore) = glossary.protect("alpha and beta", TranslationDirection::EnJa);
    for output in [
        // 大きく崩れた、消えた、どちらか区別できない、余分に残った
        "Zxqabc と Zxqb",
        "Zxqa だけ",
        "Zxqx と Zxqy",
        "Zxqa と Zxqb と Zxqas",
    ] {
        assert_eq!(restore.restore(output), None, "{output}");
    }
}

/// すでに指定訳になっている箇所は置き換えないこと
///
/// 指定訳が原語を含むときに二重に置き換えない
#[test]
fn apply_keeps_text_already_translated() {
    let mut glossary = Glossary::default();
    glossary
        .add("OpenAI", "OpenAI社", GlossaryScope::EnJa)
        .expect("add");
    let (_, restore) = glossary.protect("OpenAI is new.", TranslationDirection::EnJa);
    // 訳し直した文
    assert_eq!(
        restore.apply_unprotected("OpenAI社とOpenAIは新しい。"),
        ("OpenAI社とOpenAI社は新しい。".to_owned(), true)
    );
    // プレースホルダが消えた訳
    assert_eq!(
        restore.restore("OpenAI社は新しい。").as_deref(),
        Some("OpenAI社は新しい。")
    );
}

/// 指定訳の大文字小文字が訳文と違っても二重に置き換えないこと
///
/// 大文字小文字を直すだけの用語は指定訳の綴りにする
#[test]
fn apply_compares_translated_text_ignoring_case() {
    let mut glossary = Glossary::default();
    for (source, target) in [("iPhone", "Apple iPhone"), ("github", "GitHub")] {
        glossary
            .add(source, target, GlossaryScope::EnJa)
            .expect("add");
    }
    let (_, restore) = glossary.protect("iPhone and github", TranslationDirection::EnJa);
    assert_eq!(
        restore.apply_unprotected("apple iPhone と github"),
        ("apple iPhone と GitHub".to_owned(), true)
    );
}
