//! ファイル翻訳の結合テスト
//!
//! 実モデルの代わりに固定の訳し方で応じる `TranslatorService` を使い、
//! テキスト・Markdown・字幕・HTML・MHTML・Word を読み込みから保存まで公開 API で通す
//! 判定・分割・用語集・記法の退避と復元・文字コード・出力形式が本番と同じ経路で繋がることを確認する

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lokutrans::htmlfile::translate_html_file;
use lokutrans::models::ModelFamily;
use lokutrans::output::{OutputDestination, OutputSpec};
use lokutrans::source::SourceFile;
use lokutrans::textfile::{TextProgress, TextSummary, translate_text_file};
use lokutrans::wordfile::translate_word_file;
use lokutrans::{
    DirectionMode, Error, FileLayout, Glossary, GlossaryScope, TextFileError, TranslateError,
    TranslationDirection, TranslatorService,
};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

// ======================================================================
// 補助
// ======================================================================

/// テストごとに一意な一時ディレクトリ (Drop で片付ける)
struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "lokutrans-it-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, bytes).expect("write");
        path
    }
}

/// ファイルを UTF-8 の文字列として読む
fn read_utf8(path: &Path) -> String {
    String::from_utf8(std::fs::read(path).expect("read")).expect("utf-8")
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 方向タグを前に付けるだけの翻訳器
fn tagging_engine() -> TranslatorService {
    TranslatorService::with_stub_translator(|direction, sentence| match direction {
        TranslationDirection::EnJa => format!("日:{sentence}"),
        TranslationDirection::JaEn => format!("En:{sentence}"),
        TranslationDirection::Other(_) => format!("{}:{sentence}", direction.target_code()),
    })
    .expect("start stub")
}

/// `path` と同じフォルダへ既定の名前で保存する指定 (`path` は保存される名前を指す)
fn spec(path: &Path, layout: FileLayout) -> OutputSpec {
    OutputSpec {
        destination: OutputDestination::Directory(path.parent().expect("parent").to_path_buf()),
        layout,
    }
}

fn run_text(
    engine: &TranslatorService,
    input: &Path,
    output: &OutputSpec,
    mode: DirectionMode,
    glossary: Glossary,
) -> Result<TextSummary, Error> {
    translate_text_file(
        &SourceFile::read(input)?,
        output,
        engine,
        mode,
        glossary,
        &Arc::new(AtomicBool::new(false)),
        |_| {},
    )
}

fn run_html(
    engine: &TranslatorService,
    input: &Path,
    output: &OutputSpec,
) -> Result<TextSummary, Error> {
    translate_html_file(
        &SourceFile::read(input)?,
        output,
        engine,
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::new(AtomicBool::new(false)),
        |_| {},
    )
}

// ======================================================================
// テキスト
// ======================================================================

/// 段落の区切りと改行コードを保ったまま、段落ごとに訳して保存すること
#[test]
fn text_file_keeps_paragraphs_and_line_endings() {
    let sandbox = Sandbox::new("text-basic");
    let input = sandbox.write(
        "notes.txt",
        b"Hello world. Nice to meet you.\r\n\r\nSecond paragraph here.\r\n",
    );
    let output = sandbox.path("notes.ja.txt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::EnJa);
    assert_eq!(summary.translated_blocks, 2);
    assert_eq!(summary.kept_original_blocks, 0);
    assert_eq!(summary.outputs, vec![output.clone()]);
    // 文ごとに訳して空文字で結合し、段落の空行と CRLF は原文のまま残る
    assert_eq!(
        read_utf8(&output),
        "日:Hello world.日:Nice to meet you.\r\n\r\n日:Second paragraph here.\r\n"
    );
}

/// 日本語の入力は日英で訳し、英訳を空白で結合すること
#[test]
fn text_file_follows_japanese_direction() {
    let sandbox = Sandbox::new("text-ja");
    let input = sandbox.write("memo.txt", "今日は晴れです。明日も晴れです。\n".as_bytes());
    let output = sandbox.path("memo.en.txt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::JaEn);
    assert_eq!(
        read_utf8(&output),
        "En:今日は晴れです。 En:明日も晴れです。\n"
    );
}

/// 手動で固定した方向は内容に関わらず守ること
#[test]
fn text_file_respects_manual_direction() {
    let sandbox = Sandbox::new("text-manual");
    let input = sandbox.write("a.txt", "今日は晴れです。\n".as_bytes());
    let output = sandbox.path("a.ja.txt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::EnJa);
    assert_eq!(read_utf8(&output), "日:今日は晴れです。\n");
}

/// 用語集の語は退避され、訳文に指定した訳が入ること
#[test]
fn text_file_applies_glossary() {
    let sandbox = Sandbox::new("text-glossary");
    let input = sandbox.write("a.txt", b"Use OpenAI today.\n");
    let output = sandbox.path("a.ja.txt");
    let mut glossary = Glossary::default();
    glossary
        .add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
        .expect("add");

    // 翻訳器へは退避後の文が渡るため、原語が見えないことも確かめる
    let engine = TranslatorService::with_stub_translator(|_, sentence| {
        assert!(!sentence.contains("OpenAI"), "退避されていない: {sentence}");
        format!("日:{sentence}")
    })
    .expect("start stub");
    run_text(
        &engine,
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        glossary,
    )
    .expect("translate");

    let text = read_utf8(&output);
    assert!(text.contains("オープンエーアイ"), "{text}");
    assert!(!text.contains("OpenAI"), "{text}");
}

/// 出力形式を両方にすると、訳文と対訳の 2 ファイルを保存すること
#[test]
fn text_file_both_layout_writes_bilingual_file() {
    let sandbox = Sandbox::new("text-both");
    let input = sandbox.write("a.txt", b"First paragraph.\n\nSecond paragraph.\n");
    let output = sandbox.path("a.ja.txt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Both),
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.outputs.len(), 2);
    assert_eq!(summary.outputs[0], output);
    let bilingual = read_utf8(&summary.outputs[1]);
    // 原文の段落と訳文の段落が交互に並ぶ
    let first = bilingual.find("First paragraph.").expect("original 1");
    let translated_first = bilingual.find("日:First paragraph.").expect("translated 1");
    let second = bilingual.find("Second paragraph.").expect("original 2");
    assert!(first < second);
    assert!(translated_first < second);
}

/// Markdown のコード・インラインコード・リンク先は訳さずに残すこと
#[test]
fn markdown_keeps_code_and_link_targets() {
    let sandbox = Sandbox::new("markdown");
    let input = sandbox.write(
        "README.md",
        b"# Title here\n\nRun `cargo build` and read [the guide](https://example.com/guide).\n\n```sh\ncargo test --all\n```\n",
    );
    let output = sandbox.path("README.ja.md");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    assert!(summary.translated_blocks >= 2);
    let text = read_utf8(&output);
    assert!(text.contains("`cargo build`"), "{text}");
    assert!(text.contains("(https://example.com/guide)"), "{text}");
    // フェンスの中身は一切変えない
    assert!(text.contains("```sh\ncargo test --all\n```"), "{text}");
    assert!(text.starts_with("# 日:Title here"), "{text}");
}

/// `Shift_JIS` のファイルは読み込み、UTF-8 (BOM なし) で保存すること
#[test]
fn text_file_decodes_shift_jis_and_saves_utf8() {
    let sandbox = Sandbox::new("text-sjis");
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(
        "今日は晴れです。
",
    );
    let input = sandbox.write("sjis.txt", &bytes);
    let output = sandbox.path("sjis.ja.txt");

    run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    let saved = std::fs::read(&output).expect("read");
    assert!(!saved.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(
        String::from_utf8(saved).expect("utf-8"),
        "日:今日は晴れです。
"
    );
}

/// BOM 付き UTF-16 は読み込み、UTF-8 (BOM なし) で保存すること
#[test]
fn text_file_decodes_utf16_and_saves_utf8() {
    let sandbox = Sandbox::new("text-utf16");
    let mut bytes = vec![0xFF, 0xFE];
    for unit in "Hello there.
"
    .encode_utf16()
    {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let input = sandbox.write("utf16.txt", &bytes);
    let output = sandbox.path("utf16.ja.txt");

    run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(
        read_utf8(&output),
        "日:Hello there.
"
    );
}

/// BOM 付き UTF-8 は BOM 付きで保存すること
#[test]
fn text_file_keeps_utf8_bom() {
    let sandbox = Sandbox::new("text-bom");
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(
        b"Hello there.
",
    );
    let input = sandbox.write("bom.txt", &bytes);
    let output = sandbox.path("bom.ja.txt");

    run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("translate");

    let saved = std::fs::read(&output).expect("read");
    assert!(saved.starts_with(&[0xEF, 0xBB, 0xBF]));
}

/// 進捗は読み込み → 翻訳 → 保存の順で、翻訳中の件数が増えること
#[test]
fn text_file_reports_ordered_progress() {
    let sandbox = Sandbox::new("text-progress");
    let input = sandbox.write("a.txt", b"One.\n\nTwo.\n\nThree.\n");
    let output = sandbox.path("a.ja.txt");
    let mut events = Vec::new();

    translate_text_file(
        &SourceFile::read(&input).expect("read input"),
        &spec(&output, FileLayout::Translated),
        &tagging_engine(),
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::new(AtomicBool::new(false)),
        |progress| events.push(progress),
    )
    .expect("translate");

    assert_eq!(events.first(), Some(&TextProgress::Reading));
    assert_eq!(events.last(), Some(&TextProgress::Writing));
    let mut last_done = 0;
    for event in &events {
        if let TextProgress::Translating { done, total } = event {
            assert!(*done >= last_done);
            assert!(done <= total);
            last_done = *done;
        }
    }
    let percents: Vec<u8> = events.iter().map(|event| event.percent()).collect();
    assert!(percents.windows(2).all(|pair| pair[0] <= pair[1]));
}

/// 取り消し印が立っていれば何も保存せず `Cancelled` で止まること
#[test]
fn text_file_cancel_stops_before_saving() {
    let sandbox = Sandbox::new("text-cancel");
    let input = sandbox.write("a.txt", b"Hello world.\n");
    let output = sandbox.path("a.ja.txt");
    let cancel = Arc::new(AtomicBool::new(true));

    let result = translate_text_file(
        &SourceFile::read(&input).expect("read input"),
        &spec(&output, FileLayout::Translated),
        &tagging_engine(),
        DirectionMode::Auto,
        Glossary::default(),
        &cancel,
        |_| {},
    );

    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!output.exists());
}

/// 訳す文字が無いファイルは `NoText` で断り、何も保存しないこと
#[test]
fn text_file_without_translatable_text_is_rejected() {
    let sandbox = Sandbox::new("text-empty");
    let input = sandbox.write("blank.txt", b"\n\n   \n");
    let output = sandbox.path("blank.ja.txt");

    let result = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::NoText))
    ));
    assert!(!output.exists());
}

/// 存在しない入力は読み込みエラーにすること
#[test]
fn text_file_missing_input_is_read_error() {
    let sandbox = Sandbox::new("text-missing");
    let result = run_text(
        &tagging_engine(),
        &sandbox.path("none.txt"),
        &spec(&sandbox.path("out.txt"), FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::Read { .. }))
    ));
}

/// 翻訳スレッドが無いときは `EngineStopped` を返し、保存しないこと
#[test]
fn text_file_with_stopped_engine_reports_engine_stopped() {
    let sandbox = Sandbox::new("text-stopped");
    let input = sandbox.write("a.txt", b"Hello world.\n");
    let output = sandbox.path("a.ja.txt");

    let result = run_text(
        &TranslatorService::disabled(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::Auto,
        Glossary::default(),
    );

    assert!(matches!(
        result,
        Err(Error::Translate(TranslateError::EngineStopped))
    ));
    assert!(!output.exists());
}

/// 保存先を指定しない形では、元のファイルの隣に方向付きの名前で保存すること
#[test]
fn text_file_beside_input_uses_direction_suffix() {
    let sandbox = Sandbox::new("text-beside");
    let input = sandbox.write("notes.txt", b"Hello world.\n");
    let output = OutputSpec {
        destination: OutputDestination::BesideInput,
        layout: FileLayout::Translated,
    };

    let first = run_text(
        &tagging_engine(),
        &input,
        &output,
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("first");
    let second = run_text(
        &tagging_engine(),
        &input,
        &output,
        DirectionMode::Auto,
        Glossary::default(),
    )
    .expect("second");

    assert_eq!(first.outputs, vec![sandbox.path("notes.ja.txt")]);
    // 2 回目は既存を上書きせず番号を付ける
    assert_eq!(second.outputs, vec![sandbox.path("notes.ja (2).txt")]);
}

// ======================================================================
// 字幕
// ======================================================================

const SAMPLE_SRT: &str = "1\n00:00:01,000 --> 00:00:03,000\nHello world.\n\n2\n00:00:04,000 --> 00:00:06,000\n<i>See you tomorrow.</i>\n\n3\n00:00:07,000 --> 00:00:08,000\n♪\n";

/// SRT は番号とタイムコードを残し、本文だけを訳して両端のタグを保つこと
#[test]
fn srt_keeps_timing_and_edge_tags() {
    let sandbox = Sandbox::new("srt");
    let input = sandbox.write("movie.srt", SAMPLE_SRT.as_bytes());
    let output = sandbox.path("movie.ja.srt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.translated_blocks, 2);
    assert_eq!(summary.kept_original_blocks, 0);
    assert_eq!(
        read_utf8(&output),
        "1\n00:00:01,000 --> 00:00:03,000\n日:Hello world.\n\n2\n00:00:04,000 --> 00:00:06,000\n<i>日:See you tomorrow.</i>\n\n3\n00:00:07,000 --> 00:00:08,000\n♪\n"
    );
}

/// 字幕の対訳は、空行を挟まずキューの中に原文と訳文を 2 行で置くこと
#[test]
fn srt_bilingual_puts_both_lines_in_one_cue() {
    let sandbox = Sandbox::new("srt-bilingual");
    let input = sandbox.write("movie.srt", SAMPLE_SRT.as_bytes());
    let output = sandbox.path("movie.ja.bilingual.srt");

    run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::SideBySide),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(
        read_utf8(&output),
        "1\n00:00:01,000 --> 00:00:03,000\nHello world.\n日:Hello world.\n\n2\n00:00:04,000 --> 00:00:06,000\n<i>See you tomorrow.</i>\n<i>日:See you tomorrow.</i>\n\n3\n00:00:07,000 --> 00:00:08,000\n♪\n"
    );
}

/// `WebVTT` は見出し・`NOTE`・識別子・設定を残し、本文中のタグや文字参照も保つこと
#[test]
fn vtt_keeps_header_notes_settings_and_inline_markup() {
    let sandbox = Sandbox::new("vtt");
    let input = sandbox.write(
        "talk.vtt",
        b"WEBVTT - sample\r\n\r\nNOTE a comment\r\nover two lines\r\n\r\nintro\r\n00:00.000 --> 00:02.000 align:start\r\n<v Bob>Tom &amp; Jerry <b>are</b> here.</v>\r\n",
    );
    let output = sandbox.path("talk.ja.vtt");

    let summary = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    )
    .expect("translate");

    assert_eq!(summary.translated_blocks, 1);
    assert_eq!(summary.kept_original_blocks, 0);
    assert_eq!(
        read_utf8(&output),
        "WEBVTT - sample\r\n\r\nNOTE a comment\r\nover two lines\r\n\r\nintro\r\n00:00.000 --> 00:02.000 align:start\r\n<v Bob>日:Tom &amp; Jerry <b>are</b> here.</v>\r\n"
    );
}

/// 本文に訳す文字が無い字幕は `NoText` で断り、何も保存しないこと
#[test]
fn subtitle_without_text_is_rejected() {
    let sandbox = Sandbox::new("srt-empty");
    let input = sandbox.write("a.srt", b"1\n00:00:01,000 --> 00:00:02,000\n\n");
    let output = sandbox.path("a.ja.srt");

    let result = run_text(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        Glossary::default(),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::NoText))
    ));
    assert!(!output.exists());
}

// ======================================================================
// HTML
// ======================================================================

const SAMPLE_HTML: &str = "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Sample page</title>\n<script>var keep = \"Do not translate this.\";</script></head>\n<body><h1>Main heading</h1>\n<p>Hello <b>big</b> world. See <code>cargo build</code> output.</p>\n<img src=\"a.png\" alt=\"A small cat\"></body></html>\n";

/// 本文は訳し、スクリプトとコードは残し、言語属性を訳先に変えること
#[test]
fn html_file_translates_text_and_keeps_scripts() {
    let sandbox = Sandbox::new("html-basic");
    let input = sandbox.write("page.html", SAMPLE_HTML.as_bytes());
    let output = sandbox.path("page.ja.html");

    let summary = run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::EnJa);
    assert!(summary.translated_blocks >= 2);
    let html = read_utf8(&output);
    assert!(html.contains("日:Main heading"), "{html}");
    assert!(html.contains("lang=\"ja\""), "{html}");
    assert!(html.to_lowercase().contains("charset=\"utf-8\""), "{html}");
    // スクリプトの中身とコードは訳さない
    assert!(
        html.contains("var keep = \"Do not translate this.\";"),
        "{html}"
    );
    assert!(!html.contains("日:Do not translate"), "{html}");
    assert!(html.contains("<code>cargo build</code>"), "{html}");
}

/// 訳した本文に元のタグを戻すこと
#[test]
fn html_file_restores_inline_tags() {
    let sandbox = Sandbox::new("html-inline");
    let input = sandbox.write("page.html", SAMPLE_HTML.as_bytes());
    let output = sandbox.path("page.ja.html");

    run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    )
    .expect("translate");

    let html = read_utf8(&output);
    assert!(html.contains("<b>big</b>"), "{html}");
}

/// `Shift_JIS` の HTML を読み、UTF-8 で保存すること
#[test]
fn html_file_decodes_declared_charset_and_saves_utf8() {
    let sandbox = Sandbox::new("html-sjis");
    let source = "<html><head><meta charset=\"Shift_JIS\"></head><body><p>今日は晴れです。</p></body></html>";
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(source);
    let input = sandbox.write("sjis.html", &bytes);
    let output = sandbox.path("sjis.en.html");

    let summary = run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::JaEn);
    let html = read_utf8(&output);
    assert!(html.contains("En:今日は晴れです。"), "{html}");
    assert!(html.contains("lang=\"en\""), "{html}");
}

/// 文字コードの指定が中身と違う HTML・XHTML・MHTML は、出力せずに断ること
#[test]
fn html_file_with_wrong_charset_is_rejected() {
    let sandbox = Sandbox::new("html-charset");
    // 中身はどれも Shift_JIS で、指定だけが UTF-8 (XHTML は XML 宣言、MHTML は `Content-Type`)
    let cases = [
        (
            "meta.html",
            "<html><head><meta charset=\"utf-8\"></head><body><p>今日は晴れです。</p></body></html>",
        ),
        (
            "xml.xhtml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><html><body><p>今日は晴れです。</p></body></html>",
        ),
        (
            "part.mhtml",
            "Content-Type: multipart/related; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>今日は晴れです。</p>\r\n--b--\r\n",
        ),
    ];
    for (name, source) in cases {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(source);
        let input = sandbox.write(name, &bytes);
        let output = sandbox.path(&format!("out-{name}"));

        let result = run_html(
            &tagging_engine(),
            &input,
            &spec(&output, FileLayout::Translated),
        );

        assert!(
            matches!(result, Err(Error::TextFile(TextFileError::CharsetMismatch))),
            "{name}"
        );
        assert!(!output.exists(), "{name}");
    }
}

/// 出力形式を両方にすると、並べたページも保存すること
#[test]
fn html_file_both_layout_writes_side_by_side_page() {
    let sandbox = Sandbox::new("html-both");
    let input = sandbox.write("page.html", SAMPLE_HTML.as_bytes());
    let output = sandbox.path("page.ja.html");

    let summary =
        run_html(&tagging_engine(), &input, &spec(&output, FileLayout::Both)).expect("translate");

    assert_eq!(summary.outputs.len(), 2);
    assert_ne!(summary.outputs[0], summary.outputs[1]);
    for path in &summary.outputs {
        assert!(path.exists(), "{}", path.display());
    }
}

/// 訳す文字が無い HTML は `NoText` で断ること
#[test]
fn html_file_without_text_is_rejected() {
    let sandbox = Sandbox::new("html-empty");
    let input = sandbox.write(
        "empty.html",
        b"<html><head><script>var a = 1;</script></head><body></body></html>",
    );
    let output = sandbox.path("empty.ja.html");

    let result = run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::NoText))
    ));
    assert!(!output.exists());
}

// ======================================================================
// MHTML
// ======================================================================

fn sample_mhtml() -> String {
    [
        "From: <Saved by Test>",
        "Subject: Sample",
        "MIME-Version: 1.0",
        "Content-Type: multipart/related; type=\"text/html\"; boundary=\"----BOUNDARY\"",
        "",
        "------BOUNDARY",
        "Content-Type: text/html; charset=\"utf-8\"",
        "Content-Transfer-Encoding: quoted-printable",
        "Content-Location: https://example.com/index.html",
        "",
        "<html><head><title>Sample</title></head><body><p>Hello world.</p></body></html>",
        "------BOUNDARY",
        "Content-Type: text/css",
        "Content-Transfer-Encoding: 7bit",
        "Content-Location: https://example.com/a.css",
        "",
        "p { color: red; }",
        "------BOUNDARY--",
        "",
    ]
    .join("\r\n")
}

/// MHTML は HTML の部分だけを訳し、ほかの部品を残して保存すること
#[test]
fn mhtml_file_translates_root_and_keeps_other_parts() {
    let sandbox = Sandbox::new("mhtml");
    let input = sandbox.write("page.mhtml", sample_mhtml().as_bytes());
    let output = sandbox.path("page.ja.mhtml");

    let summary = run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::EnJa);
    let saved = read_utf8(&output);
    assert!(saved.contains("------BOUNDARY--"), "{saved}");
    assert!(saved.contains("p { color: red; }"), "{saved}");
    assert!(
        saved.contains("Content-Location: https://example.com/a.css"),
        "{saved}"
    );
    // 本文は quoted-printable のまま、訳文 (日:) に差し替わる
    assert!(saved.contains("=E6=97=A5:Hello world."), "{saved}");
    assert!(saved.contains("lang=3D\"ja\""), "{saved}");
}

/// HTML の部分が無い MHTML は `InvalidMhtml` で断ること
#[test]
fn mhtml_without_html_part_is_rejected() {
    let sandbox = Sandbox::new("mhtml-invalid");
    let input = sandbox.write("broken.mhtml", b"not a multipart message at all");
    let output = sandbox.path("broken.ja.mhtml");

    let result = run_html(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::InvalidMhtml))
    ));
    assert!(!output.exists());
}

// ======================================================================
// Word
// ======================================================================

/// 画像の部品の代わりに置くバイト列
const SAMPLE_IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x01\x02binary";
const SAMPLE_BODY: &str = "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Project overview</w:t></w:r></w:p><w:p><w:r><w:t xml:space=\"preserve\">Hello </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>big</w:t></w:r><w:r><w:t xml:space=\"preserve\"> world.</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell text</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId1\"/></w:sectPr>";
const SAMPLE_HEADER: &str = "<w:p><w:r><w:t>Confidential draft</w:t></w:r></w:p>";

/// 本文の名前空間を宣言した部品の XML
fn word_part(root: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w:{root} xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{body}</w:{root}>"
    )
}

/// 画像を含む、本文とヘッダーの `.docx` を組み立てる
fn sample_docx(body: &str, header: &str) -> Vec<u8> {
    let types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/></Types>";
    let entries: [(&str, Vec<u8>); 4] = [
        ("[Content_Types].xml", types.as_bytes().to_vec()),
        (
            "word/document.xml",
            word_part("document", &format!("<w:body>{body}</w:body>")).into_bytes(),
        ),
        ("word/header1.xml", word_part("hdr", header).into_bytes()),
        ("word/media/image1.png", SAMPLE_IMAGE.to_vec()),
    ];
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(name, SimpleFileOptions::default())
            .expect("start entry");
        writer.write_all(&bytes).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// 保存した `.docx` から部品を読む
fn docx_entry(path: &Path, name: &str) -> Vec<u8> {
    let file = std::fs::File::open(path).expect("open docx");
    let mut archive = ZipArchive::new(file).expect("zip");
    let mut entry = archive.by_name(name).expect("entry");
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).expect("read entry");
    bytes
}

/// 保存した `.docx` の部品の名前を並びの順に返す
fn docx_names(path: &Path) -> Vec<String> {
    let file = std::fs::File::open(path).expect("open docx");
    let mut archive = ZipArchive::new(file).expect("zip");
    (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .expect("entry")
                .name()
                .expect("name")
                .into_owned()
        })
        .collect()
}

fn run_word(
    engine: &TranslatorService,
    input: &Path,
    output: &OutputSpec,
) -> Result<TextSummary, Error> {
    translate_word_file(
        &SourceFile::read(input)?,
        output,
        engine,
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::new(AtomicBool::new(false)),
        |_| {},
    )
}

/// 本文・表・ヘッダーを訳して書式を戻し、画像などほかの部品はそのまま残すこと
#[test]
fn word_file_translates_parts_and_keeps_others() {
    let sandbox = Sandbox::new("word-basic");
    let input = sandbox.write("report.docx", &sample_docx(SAMPLE_BODY, SAMPLE_HEADER));
    let output = sandbox.path("report.ja.docx");

    let summary = run_word(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    )
    .expect("translate");

    assert_eq!(summary.direction, TranslationDirection::EnJa);
    assert_eq!(summary.translated_blocks, 4);
    assert_eq!(summary.kept_original_blocks, 0);
    assert_eq!(summary.outputs, vec![output.clone()]);
    let document = String::from_utf8(docx_entry(&output, "word/document.xml")).expect("utf-8");
    assert!(
        document.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"),
        "{document}"
    );
    assert!(
        document.contains("<w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t xml:space=\"preserve\">日:Project overview</w:t>"),
        "{document}"
    );
    // 太字の書式を語へ戻す
    assert!(
        document.contains("<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">big</w:t></w:r>"),
        "{document}"
    );
    assert!(document.contains("日:Cell text"), "{document}");
    assert!(
        document.contains("<w:headerReference w:type=\"default\" r:id=\"rId1\"/>"),
        "{document}"
    );
    let header = String::from_utf8(docx_entry(&output, "word/header1.xml")).expect("utf-8");
    assert!(header.contains("日:Confidential draft"), "{header}");
    // ほかの部品は中身も並びも変えない
    assert_eq!(docx_entry(&output, "word/media/image1.png"), SAMPLE_IMAGE);
    assert_eq!(docx_names(&output), docx_names(&input));
}

/// 対訳は原文の段落のあとに訳した段落を置いた文書を保存すること
#[test]
fn word_file_both_layout_writes_bilingual_document() {
    let sandbox = Sandbox::new("word-both");
    let input = sandbox.write("report.docx", &sample_docx(SAMPLE_BODY, SAMPLE_HEADER));

    let summary = run_word(
        &tagging_engine(),
        &input,
        &OutputSpec {
            destination: OutputDestination::BesideInput,
            layout: FileLayout::Both,
        },
    )
    .expect("translate");

    assert_eq!(
        summary.outputs,
        vec![
            sandbox.path("report.ja.docx"),
            sandbox.path("report.ja.bilingual.docx"),
        ]
    );
    let bilingual =
        String::from_utf8(docx_entry(&summary.outputs[1], "word/document.xml")).expect("utf-8");
    let original = bilingual.find(">Cell text<").expect("original");
    let translated = bilingual.find(">日:Cell text<").expect("translated");
    assert!(original < translated, "{bilingual}");
}

/// Word 文書として読めないファイルは `InvalidWord` で断り、保存しないこと
#[test]
fn word_file_invalid_is_rejected() {
    let sandbox = Sandbox::new("word-invalid");
    let input = sandbox.write("old.docx", b"\xd0\xcf\x11\xe0 legacy binary");
    let output = sandbox.path("old.ja.docx");

    let result = run_word(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::InvalidWord))
    ));
    assert!(!output.exists());
}

/// 訳す文字が無い文書は `NoText` で断ること
#[test]
fn word_file_without_text_is_rejected() {
    let sandbox = Sandbox::new("word-empty");
    let input = sandbox.write("empty.docx", &sample_docx("<w:p/><w:sectPr/>", "<w:p/>"));
    let output = sandbox.path("empty.ja.docx");

    let result = run_word(
        &tagging_engine(),
        &input,
        &spec(&output, FileLayout::Translated),
    );

    assert!(matches!(
        result,
        Err(Error::TextFile(TextFileError::NoText))
    ));
    assert!(!output.exists());
}

// ======================================================================
// 途中経過
// ======================================================================

/// 取り消すまでに訳した文を途中経過に残し、再開では残りの文だけを訳して同じ結果を保存すること
#[test]
fn text_file_resumes_from_checkpoint() {
    use std::sync::atomic::AtomicUsize;

    use lokutrans::resume::{
        ResumeConditions, ResumePolicy, ResumeStart, ResumeStore, has_checkpoint,
    };

    let sandbox = Sandbox::new("text-resume");
    let body = (0..20)
        .map(|index| format!("Paragraph number {index}."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let input = sandbox.write("long.txt", body.as_bytes());
    let output = sandbox.path("long.ja.txt");
    let source = SourceFile::read(&input).expect("read input");
    let dir = sandbox.path("resume");
    let glossary = Glossary::default();
    let conditions = ResumeConditions {
        mode: DirectionMode::EnJa,
        glossary: &glossary,
        beam_size: 4,
        family: ModelFamily::FuguMt,
    };

    // 1 回目: 最初の文を訳したところで取り消す (取り消しはバッチの合間で効く)
    let cancel = Arc::new(AtomicBool::new(false));
    let stub_cancel = Arc::clone(&cancel);
    let engine = TranslatorService::with_stub_translator(move |_, sentence| {
        stub_cancel.store(true, Ordering::Relaxed);
        format!("日:{sentence}")
    })
    .expect("start stub");
    let (store, start) =
        ResumeStore::open(&dir, &source, conditions, ResumePolicy::Fresh).expect("open");
    assert_eq!(start, ResumeStart::Fresh);
    let result = translate_text_file(
        &source,
        &spec(&output, FileLayout::Translated),
        &engine.with_resume(store.clone()),
        DirectionMode::EnJa,
        glossary.clone(),
        &cancel,
        |_| {},
    );
    assert!(result.is_err_and(|error| error.is_cancelled()));
    assert!(!output.exists());
    let recorded = store.len();
    assert!(recorded > 0 && recorded < 20, "recorded {recorded}");
    store.save();
    assert!(has_checkpoint(&dir, &input));

    // 2 回目: 途中経過にない文だけを推論する
    let calls = Arc::new(AtomicUsize::new(0));
    let stub_calls = Arc::clone(&calls);
    let engine = TranslatorService::with_stub_translator(move |_, sentence| {
        stub_calls.fetch_add(1, Ordering::Relaxed);
        format!("日:{sentence}")
    })
    .expect("start stub");
    let (store, start) =
        ResumeStore::open(&dir, &source, conditions, ResumePolicy::Resume).expect("reopen");
    assert_eq!(start, ResumeStart::Resumed(recorded));
    run_text(
        &engine.with_resume(store),
        &input,
        &spec(&output, FileLayout::Translated),
        DirectionMode::EnJa,
        glossary.clone(),
    )
    .expect("resume");
    assert_eq!(calls.load(Ordering::Relaxed), 20 - recorded);

    // 途中経過を使わずに訳したときと同じ内容になる
    std::fs::create_dir_all(sandbox.path("fresh")).expect("mkdir");
    let fresh_output = sandbox.path("fresh/long.ja.txt");
    run_text(
        &tagging_engine(),
        &input,
        &spec(&fresh_output, FileLayout::Translated),
        DirectionMode::EnJa,
        glossary,
    )
    .expect("fresh");
    assert_eq!(read_utf8(&output), read_utf8(&fresh_output));
}
