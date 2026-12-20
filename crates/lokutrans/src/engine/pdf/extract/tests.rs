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
