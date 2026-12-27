//! `file` のテスト

use lokutrans::output::OutputPaths;
use lokutrans::{DirectionMode, FileLayout, Language};

use super::inputs::{merge_supported, plan_direction, plan_outputs};
use super::job::{FILE_PANIC_MESSAGE, guard_panic, summarize};
use super::*;
use crate::desktop::status::StatusTone;

fn summary(overflow_blocks: usize) -> FileSummary {
    FileSummary::Pdf(PdfSummary {
        outputs: vec![PathBuf::from(r"C:\docs\a.ja.pdf")],
        pages: 1,
        translated_blocks: 1,
        kept_blocks: 0,
        direction: TranslationDirection::EnJa,
        overflow_blocks,
        truncated_sentences: 0,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
    })
}

fn text_summary(kept_original_blocks: usize) -> FileSummary {
    FileSummary::Text(TextSummary {
        outputs: vec![PathBuf::from(r"C:\docs\a.ja.md")],
        translated_blocks: 3,
        direction: TranslationDirection::EnJa,
        truncated_sentences: 0,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
        kept_original_blocks,
        simplified_blocks: 0,
    })
}

/// PDF で訳さず残した段落があるときだけ、保存完了の表示にその数を添えること
#[test]
fn saved_label_reports_kept_pdf_blocks_only_when_present() {
    let direction = summary(0).direction().label();
    // 残した段落が無ければ従来の文言のまま
    assert_eq!(
        saved_label(&summary(0)),
        format!("保存しました (1 ページ・1 段落・{direction})")
    );

    // 残した段落があれば件数を添える
    let FileSummary::Pdf(mut pdf) = summary(0) else {
        unreachable!("summary は PDF の結果を返す");
    };
    pdf.kept_blocks = 4;
    assert_eq!(
        saved_label(&FileSummary::Pdf(pdf)),
        format!(
            "保存しました (1 ページ・1 段落・{direction}・ヘッダーや記号など 4 段落は訳さず残しました)"
        )
    );
}

/// 対応していない形式と重複を除き、既に選んだファイルの後ろへ選んだ順に足すこと
#[test]
fn merge_supported_appends_supported_files_without_duplicates() {
    let current = vec![PathBuf::from(r"C:\a.pdf")];
    let paths = vec![
        PathBuf::from(r"C:\a.pdf"),
        PathBuf::from(r"C:\b.txt"),
        PathBuf::from(r"C:\c.PDF"),
        PathBuf::from(r"C:\c.PDF"),
        PathBuf::from(r"C:\d.docx"),
        PathBuf::from(r"C:\e.MD"),
        PathBuf::from(r"C:\f.markdown"),
        PathBuf::from(r"C:\g.HTML"),
        PathBuf::from(r"C:\h.mhtml"),
        PathBuf::from(r"C:\i.css"),
    ];
    assert_eq!(
        merge_supported(&current, paths),
        vec![
            PathBuf::from(r"C:\a.pdf"),
            PathBuf::from(r"C:\b.txt"),
            PathBuf::from(r"C:\c.PDF"),
            PathBuf::from(r"C:\d.docx"),
            PathBuf::from(r"C:\e.MD"),
            PathBuf::from(r"C:\f.markdown"),
            PathBuf::from(r"C:\g.HTML"),
            PathBuf::from(r"C:\h.mhtml"),
        ]
    );
}

/// 大文字小文字や区切り文字だけが違う同じファイルは重複として足さないこと
#[test]
fn merge_supported_ignores_case_and_separator_differences() {
    let current = vec![PathBuf::from(r"C:\Docs\A.pdf")];
    let paths = vec![
        PathBuf::from(r"c:\docs\a.PDF"),
        PathBuf::from("C:/Docs/A.pdf"),
        PathBuf::from(r"C:\Docs\B.txt"),
        PathBuf::from(r"C:\DOCS\b.TXT"),
    ];
    assert_eq!(
        merge_supported(&current, paths),
        vec![
            PathBuf::from(r"C:\Docs\A.pdf"),
            PathBuf::from(r"C:\Docs\B.txt"),
        ]
    );
}

/// 拡張子からファイルの種類を決め、HTML は書式ごとに見分け、Word は .docx だけを受け付けること
#[test]
fn file_kind_follows_extension() {
    assert_eq!(FileKind::of(Path::new("a.pdf")), Some(FileKind::Pdf));
    assert_eq!(FileKind::of(Path::new("a.md")), Some(FileKind::Text));
    assert_eq!(
        FileKind::of(Path::new("a.htm")),
        Some(FileKind::Html(HtmlFormat::Html))
    );
    assert_eq!(
        FileKind::of(Path::new("a.xhtml")),
        Some(FileKind::Html(HtmlFormat::Xhtml))
    );
    assert_eq!(FileKind::of(Path::new("a.DOCX")), Some(FileKind::Word));
    assert_eq!(FileKind::of(Path::new("a.doc")), None);
    // 並べたファイルの名前は種類ごとの付け方に従う
    assert_eq!(
        FileKind::Text.side_by_side_path(Path::new(r"C:\d\a.ja.md")),
        PathBuf::from(r"C:\d\a.ja.bilingual.md")
    );
    assert_eq!(
        FileKind::Pdf.side_by_side_path(Path::new(r"C:\d\a.ja.pdf")),
        PathBuf::from(r"C:\d\a.ja.side-by-side.pdf")
    );
}

/// 元のファイルの隣では、ファイルごとに既定の名前で見積もること
#[test]
fn plan_outputs_beside_each_input() {
    let inputs = [
        PathBuf::from(r"Z:\lokutrans-none\a\spec.pdf"),
        PathBuf::from(r"Z:\lokutrans-none\b\notes.md"),
    ];
    let planned = plan_outputs(&inputs, None, FileLayout::Both, TranslationDirection::EnJa);
    assert_eq!(
        planned,
        vec![
            OutputPaths {
                translated: Some(PathBuf::from(r"Z:\lokutrans-none\a\spec.ja.pdf")),
                side_by_side: Some(PathBuf::from(
                    r"Z:\lokutrans-none\a\spec.ja.side-by-side.pdf"
                )),
            },
            OutputPaths {
                translated: Some(PathBuf::from(r"Z:\lokutrans-none\b\notes.ja.md")),
                side_by_side: Some(PathBuf::from(r"Z:\lokutrans-none\b\notes.ja.bilingual.md")),
            },
        ]
    );
}

/// 同じフォルダへ同名で保存するファイルは、先のファイルの名前を避けて番号を付けること
#[test]
fn plan_outputs_numbers_names_taken_by_earlier_files() {
    let inputs = [
        PathBuf::from(r"Z:\lokutrans-none\a\spec.pdf"),
        PathBuf::from(r"Z:\lokutrans-none\b\SPEC.pdf"),
        PathBuf::from(r"Z:\lokutrans-none\c\memo.txt"),
    ];
    let out = Path::new(r"Z:\lokutrans-none\out");
    let planned = plan_outputs(
        &inputs,
        Some(out),
        FileLayout::Translated,
        TranslationDirection::JaEn,
    );
    let translated: Vec<_> = planned
        .into_iter()
        .map(|paths| paths.translated.expect("translated"))
        .collect();
    assert_eq!(
        translated,
        vec![
            out.join("spec.en.pdf"),
            // 大文字小文字だけが違う名前も同じとみなす
            out.join("SPEC.en (2).pdf"),
            out.join("memo.en.txt"),
        ]
    );
}

/// 既にあるファイルの名前は避けて番号を付けること
#[test]
fn plan_outputs_skips_existing_files() {
    let dir = std::env::temp_dir().join(format!("lokutrans-plan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("spec.ja.pdf"), b"x").expect("write");
    let planned = plan_outputs(
        &[PathBuf::from(r"Z:\lokutrans-none\spec.pdf")],
        Some(&dir),
        FileLayout::Both,
        TranslationDirection::EnJa,
    );
    let _ = std::fs::remove_dir_all(&dir);
    // 訳文と並べたファイルには同じ番号をそろえる
    assert_eq!(
        planned,
        vec![OutputPaths {
            translated: Some(dir.join("spec.ja (2).pdf")),
            side_by_side: Some(dir.join("spec.ja (2).side-by-side.pdf")),
        }]
    );
}

/// 自動判定の見積もりは英→日とみなすこと
#[test]
fn plan_direction_treats_auto_as_en_ja() {
    assert_eq!(
        plan_direction(DirectionMode::Auto, false),
        TranslationDirection::EnJa
    );
    assert_eq!(
        plan_direction(DirectionMode::JaEn, false),
        TranslationDirection::JaEn
    );
}

/// 訳し先だけを決めたモードの見積もりは、その言語へ訳すとみなすこと
///
/// 英語と日本語だけを訳す系統では、ほかの言語を含むモードを直してから見積もる
#[test]
fn plan_direction_uses_chosen_target_language() {
    let fr = plan_direction(DirectionMode::Into(Language::Fr), true);
    assert_eq!(fr.target_code(), "fr");
    assert_eq!(
        plan_direction(DirectionMode::Into(Language::En), true),
        TranslationDirection::JaEn
    );
    assert_eq!(
        plan_direction(DirectionMode::Into(Language::Fr), false),
        TranslationDirection::EnJa
    );
}

/// 全体の進み具合は終えたファイル数と進行中のファイルの進み具合から求めること
#[test]
fn percent_spans_all_files() {
    let mut session = FileSession {
        inputs: vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")],
        ..FileSession::default()
    };
    assert_eq!(session.percent(), 0);

    // 2 つ目の翻訳が半分 (全体の 10 + 35 = 45%) なら、全体は (100 + 45) / 2 = 72%
    session.current = 1;
    session.progress = Some(FileProgress::Pdf(PdfProgress::Translating {
        done: 5,
        total: 10,
    }));
    assert_eq!(session.percent(), 72);

    // 1 つだけなら、そのファイルの進み具合と一致する
    session.inputs.truncate(1);
    session.current = 0;
    assert_eq!(session.percent(), 45);
}

/// 複数のファイルでは何件目かとファイル名を文言へ添えること
#[test]
fn label_names_current_file_in_batch() {
    let mut session = FileSession {
        inputs: vec![PathBuf::from(r"C:\docs\a.pdf")],
        ..FileSession::default()
    };
    assert_eq!(session.label(), "ファイルを開いています…");

    session.inputs.push(PathBuf::from(r"C:\docs\b.pdf"));
    session.current = 1;
    session.progress = Some(FileProgress::Pdf(PdfProgress::Translating {
        done: 3,
        total: 10,
    }));
    assert_eq!(session.label(), "(2/2) b.pdf: 翻訳中 3/10 文");
}

/// 1 件だけなら保存したファイル名か失敗の理由を、状態の色とともに返すこと
#[test]
fn summarize_single_file() {
    let (message, tone) = summarize(&[FileStatus::Done(summary(0))]);
    assert_eq!(message, "翻訳しました: a.ja.pdf");
    assert_eq!(tone, StatusTone::Ok);

    // テキストでは原文のまま残した段落があれば注意を示す
    let (message, tone) = summarize(&[FileStatus::Done(text_summary(0))]);
    assert_eq!(message, "翻訳しました: a.ja.md");
    assert_eq!(tone, StatusTone::Ok);
    let (_, tone) = summarize(&[FileStatus::Done(text_summary(1))]);
    assert_eq!(tone, StatusTone::Warn);

    // 枠に収まらない段落があれば注意を示す
    let (_, tone) = summarize(&[FileStatus::Done(summary(2))]);
    assert_eq!(tone, StatusTone::Warn);

    let (message, tone) = summarize(&[FileStatus::Failed("開けません".into())]);
    assert_eq!(message, "開けません");
    assert_eq!(tone, StatusTone::Error);

    let (_, tone) = summarize(&[FileStatus::Cancelled]);
    assert_eq!(tone, StatusTone::Neutral);
}

/// 複数では成功・失敗・取り消しの件数を示し、失敗や取り消しがあれば注意にすること
#[test]
fn summarize_batch_counts_outcomes() {
    let all_done = [FileStatus::Done(summary(0)), FileStatus::Done(summary(0))];
    let (message, tone) = summarize(&all_done);
    assert_eq!(message, "2 件のファイルを翻訳しました");
    assert_eq!(tone, StatusTone::Ok);

    let partly_failed = [
        FileStatus::Done(summary(0)),
        FileStatus::Failed("壊れています".into()),
    ];
    let (message, tone) = summarize(&partly_failed);
    assert_eq!(message, "1 件のファイルを翻訳しました (失敗 1 件)");
    assert_eq!(tone, StatusTone::Warn);

    // 全件失敗はエラー
    let all_failed = [
        FileStatus::Failed("x".into()),
        FileStatus::Failed("y".into()),
    ];
    assert_eq!(summarize(&all_failed).1, StatusTone::Error);

    // 取り消しは保存済みの件数を残して知らせる
    let cancelled = [FileStatus::Done(summary(0)), FileStatus::Cancelled];
    let (message, tone) = summarize(&cancelled);
    assert_eq!(
        message,
        "ファイル翻訳を取り消しました (保存 1 件・失敗 0 件・取り消し 1 件)"
    );
    assert_eq!(tone, StatusTone::Warn);

    // 何も保存せずに取り消したときは通知しない
    let nothing = [FileStatus::Cancelled, FileStatus::Cancelled];
    assert_eq!(summarize(&nothing).1, StatusTone::Neutral);
}

/// 途中経過が残るファイルを選んでいるときだけ、主ボタンを続きから再開にすること
///
/// 途中経過の無いファイルや、選んでいないファイルの途中経過では最初から訳す
#[test]
fn main_policy_resumes_only_when_selected_file_has_checkpoint() {
    let mut session = FileSession::default();
    // 何も選んでいなければ最初から
    assert_eq!(session.main_policy(), ResumePolicy::Fresh);

    session.inputs = vec![PathBuf::from(r"C:\docs\a.pdf")];
    // 選んだファイルに途中経過が無ければ最初から
    session
        .resumable
        .insert(PathBuf::from(r"C:\docs\other.pdf"));
    assert_eq!(session.main_policy(), ResumePolicy::Fresh);

    // 選んだファイルに途中経過があれば続きから
    session.resumable.insert(PathBuf::from(r"C:\docs\a.pdf"));
    assert_eq!(session.main_policy(), ResumePolicy::Resume);
}

/// 1 つのファイルの panic はそのファイルの失敗になり、続くファイルを訳せること
#[test]
fn guard_panic_turns_file_panic_into_failure_and_keeps_going() {
    let failed = guard_panic(|| panic!("boom"));
    let Err(error) = failed else {
        panic!("expected Err");
    };
    assert!(!error.is_cancelled());
    assert!(error.to_string().contains(FILE_PANIC_MESSAGE), "{error}");

    // 直後のファイルは通常どおり結果を返す
    let ok = guard_panic(|| Ok(summary(0)));
    assert!(ok.is_ok());
}

/// 方向モードごとに矢印付きの表示名を返すこと
#[test]
fn direction_label_names_each_mode() {
    assert_eq!(direction_label(DirectionMode::Auto), "自動");
    assert_eq!(direction_label(DirectionMode::EnJa), "英語 → 日本語");
    assert_eq!(direction_label(DirectionMode::JaEn), "日本語 → 英語");
}

/// ファイル名だけを取り出し、無ければパス全体を返すこと
#[test]
fn file_name_prefers_last_component() {
    assert_eq!(file_name(Path::new(r"C:\docs\spec.pdf")), "spec.pdf");
    assert_eq!(file_name(Path::new(r"C:\")), r"C:\");
}

/// 途中経過の使い方と残り具合に応じて一言を選ぶこと
#[test]
fn resume_note_follows_status_and_start() {
    use lokutrans::resume::ResumeStart;

    let done = FileStatus::Done(FileSummary::Pdf(PdfSummary {
        outputs: vec![PathBuf::from(r"C:\docs\a.ja.pdf")],
        pages: 1,
        translated_blocks: 1,
        kept_blocks: 0,
        direction: TranslationDirection::EnJa,
        overflow_blocks: 0,
        truncated_sentences: 0,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
    }));
    // 続きから訳し終えた
    assert!(
        resume_note(&done, Some(ResumeStart::Resumed(3)), false, false)
            .is_some_and(|text| text.contains("続けて"))
    );
    // 最初から訳したときは何も言わない
    assert_eq!(
        resume_note(&done, Some(ResumeStart::Fresh), false, false),
        None
    );
    // 条件が違って最初から訳した
    assert!(
        resume_note(&done, Some(ResumeStart::Restarted), false, false)
            .is_some_and(|text| text.contains("最初から"))
    );
    // 取り消し・失敗で途中経過が残った
    assert!(
        resume_note(
            &FileStatus::Cancelled,
            Some(ResumeStart::Fresh),
            true,
            false
        )
        .is_some_and(|text| text.contains("続きから再開"))
    );
    assert!(
        resume_note(
            &FileStatus::Failed("x".to_owned()),
            Some(ResumeStart::Restarted),
            true,
            false
        )
        .is_some_and(|text| text.contains("続きから再開"))
    );
    // 残っていなければ案内しない
    assert_eq!(
        resume_note(
            &FileStatus::Cancelled,
            Some(ResumeStart::Fresh),
            false,
            false
        ),
        None
    );
    // 条件が違って前回の途中経過をそのまま残したときは、条件を戻すと再開できると伝える
    assert!(
        resume_note(
            &FileStatus::Cancelled,
            Some(ResumeStart::Restarted),
            true,
            true
        )
        .is_some_and(|text| text.contains("条件を戻す"))
    );
}

/// 消した途中経過だけを一覧から外し、すべて消したら空にすること
#[test]
fn forgotten_checkpoints_leave_the_list() {
    let info = |name: &str| CheckpointInfo {
        path: PathBuf::from(name),
        input: None,
        sentences: 0,
        saved_unix_secs: 0,
    };
    let mut session = FileSession {
        checkpoints: vec![info("a.dat"), info("b.dat"), info("c.dat")],
        ..FileSession::default()
    };

    // 指定した 1 件だけが外れ、残りの順は変わらない
    session.forget_checkpoint(Path::new("b.dat"));
    assert_eq!(session.checkpoints, [info("a.dat"), info("c.dat")]);

    session.forget_all_checkpoints();
    assert_eq!(session.checkpoints, []);
}

/// 用語を適用できなかった文があれば、ファイルの結果に注意を出すこと
#[test]
fn glossary_missed_sentences_warn_on_file_summary() {
    let mut pdf = summary(0);
    let mut text = text_summary(0);
    if let FileSummary::Pdf(pdf) = &mut pdf {
        pdf.glossary_missed_sentences = 3;
    }
    if let FileSummary::Text(text) = &mut text {
        text.glossary_missed_sentences = 3;
    }
    for summary in [pdf, text] {
        assert!(summary.has_warning());
        assert_eq!(
            summary_warnings(&summary),
            ["3 文は用語集の指定訳を適用できませんでした"]
        );
    }
}

/// URL が変わった可能性のある文があれば、ファイルの結果に注意を出すこと
#[test]
fn changed_literal_sentences_warn_on_file_summary() {
    let mut pdf = summary(0);
    let mut text = text_summary(0);
    if let FileSummary::Pdf(pdf) = &mut pdf {
        pdf.changed_literal_sentences = 2;
    }
    if let FileSummary::Text(text) = &mut text {
        text.changed_literal_sentences = 2;
    }
    for summary in [pdf, text] {
        assert!(summary.has_warning());
        assert_eq!(
            summary_warnings(&summary),
            ["2 文は URL やメールアドレスが変わった可能性があります"]
        );
    }
}
