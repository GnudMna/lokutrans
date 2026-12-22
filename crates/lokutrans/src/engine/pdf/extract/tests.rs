//! `extract` のテスト

use super::*;

fn run(text: &str, left: f32, bottom: f32, right: f32, size: f32, object: usize) -> TextRun {
    TextRun {
        text: text.to_owned(),
        rect: Rect {
            left,
            bottom,
            right,
            top: bottom + size,
        },
        size,
        bold: false,
        color: Rgb::BLACK,
        object,
        orientation: Orientation::Deg0,
        glyphs: Vec::new(),
    }
}

/// 単語の途中で分かれた片を 1 行につなぎ、離れた片の間には空白を入れること
#[test]
fn build_lines_joins_split_runs() {
    let runs = [
        run("About the Generic Interrup", 95.0, 575.0, 247.0, 12.0, 0),
        run("t Controller", 247.2, 575.5, 320.0, 12.0, 1),
        run("architecture", 323.0, 575.0, 383.0, 12.0, 2),
    ];
    let lines = build_lines(&runs);
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].text,
        "About the Generic Interrupt Controller architecture"
    );
    assert_eq!(lines[0].objects, vec![0, 1, 2]);
}

/// ベースラインの変化と列の切れ目で行を分けること
#[test]
fn build_lines_breaks_on_baseline_and_column_gap() {
    let runs = [
        run("Bits", 59.0, 536.0, 75.0, 9.0, 0),
        run("Function", 143.0, 536.0, 180.0, 9.0, 1),
        run("next line", 59.0, 520.0, 100.0, 9.0, 2),
    ];
    let lines = build_lines(&runs);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, vec!["Bits", "Function", "next line"]);
}

/// 行頭記号だけの片は離れていても本文と同じ行にし、本文の開始位置を覚えること
#[test]
fn build_lines_keeps_bullet_with_body() {
    let runs = [
        run("•", 95.0, 541.0, 98.0, 9.0, 0),
        run(
            "the architectural requirements",
            119.0,
            538.0,
            300.0,
            9.0,
            1,
        ),
    ];
    let lines = build_lines(&runs);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "• the architectural requirements");
    assert!((lines[0].body_left - 119.0).abs() < f32::EPSILON);
}

/// 和文の片どうしは空白を入れずにつなぐこと
#[test]
fn build_lines_joins_cjk_without_space() {
    let runs = [
        run("割り込みの", 95.0, 500.0, 140.0, 9.0, 0),
        run("優先度", 142.0, 500.0, 170.0, 9.0, 1),
    ];
    assert_eq!(build_lines(&runs)[0].text, "割り込みの優先度");
}

/// 行送りと左端がそろう行を段落にまとめ、箇条書きは記号ごとに分けること
#[test]
fn build_blocks_groups_paragraphs_and_bullets() {
    let runs = [
        run(
            "The GIC is a centralized resource for",
            95.0,
            411.0,
            475.0,
            9.0,
            0,
        ),
        run(
            "supporting interrupts. It provides:",
            95.0,
            400.0,
            300.0,
            9.0,
            1,
        ),
        run("•", 95.0, 389.0, 98.0, 9.0, 2),
        run(
            "registers for managing interrupt",
            119.0,
            387.0,
            464.0,
            9.0,
            3,
        ),
        run("sources", 119.0, 376.0, 157.0, 9.0, 4),
        run("•", 95.0, 365.0, 98.0, 9.0, 5),
        run("support for:", 119.0, 363.0, 160.0, 9.0, 6),
    ];
    let blocks = build_blocks(&runs, 648.0);
    assert_eq!(blocks.len(), 3);
    assert_eq!(
        blocks[0].body,
        "The GIC is a centralized resource for supporting interrupts. It provides:"
    );
    assert_eq!(blocks[1].marker.as_deref(), Some("•"));
    assert_eq!(blocks[1].body, "registers for managing interrupt sources");
    assert!((blocks[1].body_left - 119.0).abs() < f32::EPSILON);
    assert_eq!(blocks[1].objects, BTreeSet::from([2, 3, 4]));
    assert_eq!(blocks[2].body, "support for:");
    assert!(blocks.iter().all(Block::translates));
}

/// サイズや太さが変わる行は別の段落にすること
#[test]
fn build_blocks_splits_heading_from_body() {
    let mut heading = run("2.2 The Distributor", 53.0, 577.0, 181.0, 12.0, 0);
    heading.bold = true;
    let runs = [
        heading,
        run(
            "The Distributor centralizes all interrupt",
            95.0,
            557.0,
            476.0,
            9.0,
            1,
        ),
    ];
    let blocks = build_blocks(&runs, 648.0);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].marker.as_deref(), Some("2.2"));
    assert_eq!(blocks[0].body, "The Distributor");
    assert!(blocks[0].bold);
}

/// 帯内のブロックは候補にとどめ、語の無いブロックは訳さないこと
#[test]
fn build_blocks_flags_margin_band_and_symbols() {
    let runs = [
        run("Copyright 2008 ARM Limited", 175.0, 35.0, 355.0, 7.0, 0),
        run("ICDISER", 300.0, 300.0, 340.0, 9.0, 1),
        run("Interrupt handling describes:", 95.0, 200.0, 198.0, 9.0, 2),
    ];
    let blocks = build_blocks(&runs, 648.0);
    assert!(blocks[0].in_margin_band);
    assert_eq!(blocks[0].keep, None);
    assert_eq!(blocks[1].keep, Some(KeepReason::NoWords));
    assert_eq!(blocks[2].keep, None);
}

/// 複数ページで繰り返される帯内のブロックだけをヘッダ・フッタとして訳さないこと
///
/// ページ番号など数字の違いは同じ文字列とみなし、1 回しか現れない帯内の見出しは訳す
#[test]
fn mark_repeated_margins_skips_only_repeated_blocks() {
    let page = |footer: &str, heading: &str| {
        build_blocks(
            &[
                run(heading, 95.0, 620.0, 300.0, 9.0, 0),
                run(footer, 175.0, 20.0, 355.0, 7.0, 1),
            ],
            648.0,
        )
    };
    let mut pages = vec![
        page("Confidential draft 1", "Opening remarks"),
        page("Confidential draft 2", "Second heading"),
    ];
    mark_repeated_margins(&mut pages);
    // 上端の見出しは文字列が違うので訳す。下端のフッタは繰り返しなので残す
    assert_eq!(pages[0][0].keep, None);
    assert_eq!(pages[0][1].keep, Some(KeepReason::Margin));
    assert_eq!(pages[1][1].keep, Some(KeepReason::Margin));

    // 1 ページだけなら繰り返しの根拠が無く、訳す
    let mut single = vec![page("Confidential draft 1", "Opening remarks")];
    mark_repeated_margins(&mut single);
    assert!(single[0].iter().all(Block::translates));
}

/// 行末のハイフンを取り除き、和文は空白なしでつなぐこと
#[test]
fn join_lines_handles_hyphen_and_cjk() {
    assert_eq!(join_lines(&["inter-", "rupt sources"]), "interrupt sources");
    assert_eq!(join_lines(&["ID0-", "ID15 are used"]), "ID0- ID15 are used");
    // 複合語のハイフンは残し、空白は入れない
    assert_eq!(
        join_lines(&["a well-", "known method"]),
        "a well-known method"
    );
    assert_eq!(
        join_lines(&["a state-of-the-", "art model"]),
        "a state-of-the-art model"
    );
    assert_eq!(join_lines(&["a 10-", "year plan"]), "a 10-year plan");
    assert_eq!(
        join_lines(&["割り込みは", "優先される"]),
        "割り込みは優先される"
    );
    assert_eq!(
        join_lines(&["first line", "second line"]),
        "first line second line"
    );
}

/// タイ語などと BMP の外の漢字は、空白を入れずにつなぐこと
#[test]
fn join_lines_omits_space_in_unspaced_scripts() {
    assert_eq!(join_lines(&["ภาษา", "ไทย"]), "ภาษาไทย");
    assert_eq!(join_lines(&["ພາສາ", "ລາວ"]), "ພາສາລາວ");
    assert_eq!(join_lines(&["名字は𠮷", "𠮷です"]), "名字は𠮷𠮷です");
}

/// 記号と番号を本文から分け、数字で始まる本文は分けないこと
#[test]
fn split_marker_recognizes_bullets_and_numbers() {
    assert_eq!(split_marker("• item"), Some(("•", "item")));
    assert_eq!(split_marker("・項目"), Some(("・", "項目")));
    assert_eq!(split_marker("— dash item"), Some(("—", "dash item")));
    assert_eq!(split_marker("1.1 About"), Some(("1.1", "About")));
    assert_eq!(
        split_marker("4.3.11 Interrupt"),
        Some(("4.3.11", "Interrupt"))
    );
    assert_eq!(split_marker("2. Second"), Some(("2.", "Second")));
    assert_eq!(split_marker("(3) third"), Some(("(3)", "third")));
    assert_eq!(split_marker("a) first"), Some(("a)", "first")));
    assert_eq!(split_marker("-1 is negative"), None);
    assert_eq!(split_marker("32 bits wide"), None);
    assert_eq!(split_marker("3.14 is pi"), Some(("3.14", "is pi")));
    assert_eq!(split_marker("•"), None);
}

/// 英単語 2 語以上か和文 2 文字以上を訳す語とみなすこと
///
/// 全部が大文字の語も数える
#[test]
fn has_words_requires_enough_letters() {
    assert!(has_words("support for:"));
    assert!(has_words("RELATED WORK"));
    assert!(has_words("概要"));
    assert!(!has_words("ICDISER"));
    assert!(!has_words("0x00-0x7F"));
    assert!(!has_words("32-1019"));
}

/// 全部が大文字ではない英単語は 1 語でも訳し、識別子は訳さないこと
#[test]
fn has_words_accepts_single_plain_word() {
    assert!(has_words("Introduction"));
    assert!(has_words("Abstract"));
    assert!(has_words("Conclusion."));
    assert!(has_words("description"));
    assert!(has_words("(Name)"));
    assert!(has_words("Pre-training"));
    assert!(has_words("Input/Output"));
    assert!(!has_words("a"));
    assert!(!has_words("ICDISER"));
    assert!(!has_words("GICD_CTLR"));
    assert!(!has_words("reg_name"));
    assert!(!has_words("Value1"));
    assert!(!has_words("getValue"));
    assert!(!has_words("x86"));
    assert!(!has_words("GICD_CTLR GICD_TYPER"));
}

/// 大文字・小文字の別が無い文字体系は 2 文字以上で訳すこと
#[test]
fn has_words_accepts_uncased_scripts() {
    for text in [
        "소개",
        "이 문서는 사용 방법을 설명합니다.",
        "مقدمة",
        "מבוא",
        "บทนำ",
        "परिचय",
    ] {
        assert!(has_words(text), "{text}");
    }
    // 1 文字だけの記号や項目名は残す
    assert!(!has_words("가"));
    assert!(!has_words("א = 1"));
}

/// ギリシャ文字・キリル文字・記号付きのラテン文字を英単語と同じ基準で訳すこと
#[test]
fn has_words_accepts_cased_scripts() {
    for text in [
        "Введение",
        "«Введение»",
        "Як користуватися",
        "Εισαγωγή",
        "Giới thiệu",
        "Đường",
        "Ergänzung",
        "¿Qué?",
        "Příloha",
        "Из-за",
        // 分解形 (NFD) の記号付き文字
        "Gio\u{0302}\u{0301}i",
        // 合字
        "de\u{FB01}nition",
    ] {
        assert!(has_words(text), "{text}");
    }
    // 全部が大文字の語は 2 語以上で訳す
    assert!(has_words("ОБЩИЕ ПОЛОЖЕНИЯ"));
    assert!(!has_words("ГОСТ"));
    assert!(!has_words("ГОСТ 2.105-95"));
}

/// 数式の記号と単位は訳さないこと
#[test]
fn has_words_ignores_math_symbols_and_units() {
    for text in [
        "Δx",
        "μm",
        "25 µs",
        "α β γ",
        "Ω",
        "30 °C",
        "𝑥𝑦 = 𝑧𝑤",
        "ℵ",
        "x² + y²",
        "≤ 10 Å",
    ] {
        assert!(!has_words(text), "{text}");
    }
}

// ----------------------------------------------------------------------
// 右から左の行
// ----------------------------------------------------------------------

/// 左から順の文字列 `visual` を `left` から幅 5pt ずつ並べた片
fn visual_run(visual: &str, left: f32, bottom: f32, object: usize) -> TextRun {
    let mut right = left;
    let glyphs: Vec<Glyph> = visual
        .chars()
        .map(|ch| {
            let rect = Rect {
                left: right,
                bottom,
                right: right + 5.0,
                top: bottom + 9.0,
            };
            right += 5.0;
            Glyph { ch, rect }
        })
        .collect();
    TextRun {
        glyphs,
        ..run(visual, left, bottom, right, 9.0, object)
    }
}

/// 右から左の行は、片の順によらず位置から読む順に並べること
#[test]
fn build_lines_orders_rtl_by_position() {
    // `גרסה 2.0 של Windows` を左から順の片で描いた行
    let runs = [
        visual_run("Windows", 100.0, 500.0, 0),
        visual_run(" לש ", 135.0, 500.0, 1),
        visual_run("2.0", 155.0, 500.0, 2),
        visual_run(" הסרג", 170.0, 500.0, 3),
    ];
    let lines = build_lines(&runs);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "גרסה 2.0 של Windows");
    assert!(lines[0].rtl);
    assert_eq!(lines[0].objects, vec![3, 2, 1, 0]);
}

/// 左右の列に分かれた対訳は、列ごとに読む向きを決めること
#[test]
fn build_lines_separates_bilingual_columns() {
    let runs = [
        visual_run("Hello world", 50.0, 500.0, 0),
        visual_run("םלוע םולש", 300.0, 500.0, 1),
    ];
    let lines = build_lines(&runs);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, vec!["Hello world", "שלום עולם"]);
    assert_eq!([lines[0].rtl, lines[1].rtl], [false, true]);
}

/// 並びだけでは向きが決まらない行は、周りの行に合わせること
#[test]
fn build_lines_resolves_ambiguous_direction_from_context() {
    let text_of = |runs: &[TextRun]| -> Vec<String> {
        let lines = build_lines(runs);
        lines.into_iter().map(|line| line.text).collect()
    };
    let ambiguous = || visual_run("Windows הסרג", 50.0, 500.0, 1);
    // 単独の対訳は、左から右のままにする
    let pair = visual_run("Peace = םולש", 50.0, 500.0, 0);
    assert_eq!(text_of(&[pair]), ["Peace = שלום"]);
    // 前後の近い行に合わせる
    let hebrew = visual_run("םלוע םולש", 50.0, 512.0, 0);
    assert_eq!(text_of(&[hebrew, ambiguous()])[1], "גרסה Windows");
    let english = visual_run("Release notes", 50.0, 512.0, 0);
    let lines = build_lines(&[english, ambiguous()]);
    assert!(!lines[1].rtl);
    // 近くに行が無ければ、ページ全体で多い向きに合わせる
    let far = visual_run("בוט רקוב םלוע םולש", 50.0, 100.0, 0);
    assert_eq!(text_of(&[ambiguous(), far])[0], "גרסה Windows");
}

/// 右から左の段落は右端のそろいで行をまとめ、右側の行頭記号を分けること
#[test]
fn build_blocks_groups_rtl_paragraph_and_bullet() {
    let runs = [
        // 右端 (200pt) がそろい、最後の行だけ短い段落
        visual_run("םירבד הברה שי", 135.0, 500.0, 0),
        visual_run("ןאכ", 185.0, 489.0, 1),
        // 右端の記号と、字下げした 2 行の本文
        visual_run("•", 195.0, 460.0, 2),
        visual_run("ןושאר טירפ", 130.0, 460.0, 3),
        visual_run("ךשמה", 160.0, 449.0, 4),
    ];
    let blocks = build_blocks(&runs, 648.0);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].body, "יש הרבה דברים כאן");
    assert!((blocks[0].body_left - 135.0).abs() < f32::EPSILON);
    assert_eq!(blocks[1].marker.as_deref(), Some("•"));
    assert_eq!(blocks[1].body, "פריט ראשון המשך");
    // 訳文は左から右へ書くので、記号と本文の間隔だけを左端に写す
    assert!((blocks[1].rect.left - 130.0).abs() < f32::EPSILON);
    assert!((blocks[1].body_left - 150.0).abs() < f32::EPSILON);
}
