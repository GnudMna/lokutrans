//! 公開 API の入力耐性テスト
//!
//! 任意の入力ファイル・段落を翻訳経路に流しても panic せず、
//! 失敗する場合は型付きエラーで断り、成功すれば記法のプレースホルダが訳文に漏れないことを確かめる

use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use lokutrans::htmlfile::translate_html_file;
use lokutrans::output::{OutputDestination, OutputSpec};
use lokutrans::source::SourceFile;
use lokutrans::textfile::{TextSummary, translate_text_file};
use lokutrans::wordfile::translate_word_file;
use lokutrans::{
    DirectionMode, Error, FileLayout, Glossary, TextFileError, TranslationDirection,
    TranslatorService,
};
use proptest::prelude::*;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

// ======================================================================
// 定数
// ======================================================================

/// 1 つの性質あたりの試行数 (ファイルを介するため単体テストより少ない)
const CASES: u32 = 48;
/// 退避した記法のプレースホルダの接頭辞
const PLACEHOLDER_PREFIX: &str = "Zxq";
/// 応答を待つ上限
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Markdown や HTML の記法に当たりやすい断片
const FRAGMENTS: [&str; 36] = [
    "# ",
    "```\ncode\n```\n",
    "`x`",
    "[link](http://a.b/c)",
    "![img](a.png)",
    "<b>",
    "</b>",
    "<p>",
    "</p>",
    "<code>",
    "</code>",
    "<script>1</script>",
    "<a href=\"x\">",
    "</a>",
    "- ",
    "> ",
    "\n",
    "\n\n",
    "\r\n",
    " ",
    "Hello world. ",
    "Second sentence. ",
    "日本語の文です。",
    "http://example.com/path",
    "&amp;",
    "<!-- c -->",
    "| a | b |\n|---|---|\n",
    "---\n",
    "<br>",
    "<div>",
    "</div>",
    "<img alt=\"A cat\" src=\"a.png\">",
    "[ref]: http://r.example\n",
    "<title>T</title>",
    "word",
    "、",
];

/// 全テストで共有する、方向タグを付けるだけの翻訳器
static ENGINE: LazyLock<TranslatorService> = LazyLock::new(|| {
    TranslatorService::with_stub_translator(|direction, sentence| match direction {
        TranslationDirection::EnJa => format!("日:{sentence}"),
        TranslationDirection::JaEn => format!("En:{sentence}"),
        TranslationDirection::Other(_) => format!("{}:{sentence}", direction.target_code()),
    })
    .expect("start stub")
});

// ======================================================================
// 補助
// ======================================================================

/// 試行ごとに一意な一時ディレクトリ (Drop で片付ける)
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "lokutrans-robust-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }

    fn spec(&self, layout: FileLayout) -> OutputSpec {
        OutputSpec {
            destination: OutputDestination::Directory(self.root.clone()),
            layout,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn run_text(input: &std::path::Path, spec: &OutputSpec) -> Result<TextSummary, Error> {
    translate_text_file(
        &SourceFile::read(input)?,
        spec,
        &ENGINE,
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::default(),
        |_| {},
    )
}

fn run_html(input: &std::path::Path, spec: &OutputSpec) -> Result<TextSummary, Error> {
    translate_html_file(
        &SourceFile::read(input)?,
        spec,
        &ENGINE,
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::default(),
        |_| {},
    )
}

fn run_word(input: &std::path::Path, spec: &OutputSpec) -> Result<TextSummary, Error> {
    translate_word_file(
        &SourceFile::read(input)?,
        spec,
        &ENGINE,
        DirectionMode::Auto,
        Glossary::default(),
        &Arc::default(),
        |_| {},
    )
}

/// 文字を XML の文字として書ける綴りにする (書けない制御文字は除く)
fn escape_xml(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            matches!(ch, '\t' | '\n' | '\r')
                || !(ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}'))
        })
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 行ごとの段落にし、奇数番目の語を太字にした本文の `.docx` を組み立てる
fn docx_from_text(source: &str) -> Vec<u8> {
    let mut body = String::new();
    for line in source.split('\n') {
        body.push_str("<w:p>");
        for (index, word) in line.split(' ').enumerate() {
            body.push_str("<w:r>");
            if index % 2 == 1 {
                body.push_str("<w:rPr><w:b/></w:rPr>");
            }
            body.push_str("<w:t xml:space=\"preserve\">");
            body.push_str(&escape_xml(word));
            body.push_str(" </w:t></w:r>");
        }
        body.push_str("</w:p>");
    }
    let document = format!(
        "<?xml version=\"1.0\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}</w:body></w:document>"
    );
    let types = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in [
        ("[Content_Types].xml", types),
        ("word/document.xml", &document),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .expect("start entry");
        writer.write_all(text.as_bytes()).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// 記法の断片を並べた文字列
fn fragments() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(FRAGMENTS.to_vec()), 0..30)
        .prop_map(|parts| parts.concat())
}

/// 任意の文字列か、断片を並べた文字列
fn any_text() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), fragments()]
}

fn any_mode() -> impl Strategy<Value = DirectionMode> {
    prop_oneof![
        Just(DirectionMode::Auto),
        Just(DirectionMode::EnJa),
        Just(DirectionMode::JaEn),
    ]
}

fn any_layout() -> impl Strategy<Value = FileLayout> {
    prop_oneof![
        Just(FileLayout::Translated),
        Just(FileLayout::SideBySide),
        Just(FileLayout::Both),
    ]
}

/// 翻訳結果が成功か、訳す文字が無いための断りのどちらかであること
fn check_outcome(result: Result<TextSummary, Error>, source: &str) -> Result<(), TestCaseError> {
    match result {
        Ok(summary) => {
            for path in &summary.outputs {
                let saved = std::fs::read(path).expect("saved file");
                let text = String::from_utf8(saved).expect("出力は UTF-8");
                // 元の文書に無い接頭辞のプレースホルダが、訳文に残らないこと
                prop_assert!(
                    source.contains(PLACEHOLDER_PREFIX) || !text.contains(PLACEHOLDER_PREFIX),
                    "プレースホルダが漏れた: {text}"
                );
            }
            Ok(())
        }
        Err(Error::TextFile(TextFileError::NoText)) => Ok(()),
        Err(error) => Err(TestCaseError::fail(format!("想定外のエラー: {error}"))),
    }
}

/// Word の翻訳結果が成功か、訳す文字が無いための断りのどちらかであること
///
/// 成功したら、保存した文書の本文が UTF-8 で、プレースホルダが漏れていないことも確かめる
fn check_word_outcome(
    result: Result<TextSummary, Error>,
    source: &str,
) -> Result<(), TestCaseError> {
    match result {
        Ok(summary) => {
            for path in &summary.outputs {
                let file = std::fs::File::open(path).expect("saved file");
                let mut archive = ZipArchive::new(file).expect("出力は ZIP");
                let mut entry = archive.by_name("word/document.xml").expect("本文");
                let mut text = String::new();
                entry.read_to_string(&mut text).expect("本文は UTF-8");
                prop_assert!(
                    source.contains(PLACEHOLDER_PREFIX) || !text.contains(PLACEHOLDER_PREFIX),
                    "プレースホルダが漏れた: {text}"
                );
            }
            Ok(())
        }
        Err(Error::TextFile(TextFileError::NoText)) => Ok(()),
        Err(error) => Err(TestCaseError::fail(format!("想定外のエラー: {error}"))),
    }
}

// ======================================================================
// テスト
// ======================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// 任意の内容の `.txt` と `.md` を翻訳しても、成功か型付きの断りで終わること
    #[test]
    fn text_files_end_in_success_or_typed_refusal(
        source in any_text(),
        markdown in any::<bool>(),
        layout in any_layout(),
    ) {
        let scratch = Scratch::new();
        let input = scratch.root.join(if markdown { "in.md" } else { "in.txt" });
        std::fs::write(&input, source.as_bytes()).expect("write");

        let result = run_text(&input, &scratch.spec(layout));

        check_outcome(result, &source)?;
    }

    /// 任意の内容の `.html` を翻訳しても、成功か型付きの断りで終わること
    #[test]
    fn html_files_end_in_success_or_typed_refusal(source in any_text(), layout in any_layout()) {
        let scratch = Scratch::new();
        let input = scratch.root.join("in.html");
        std::fs::write(&input, source.as_bytes()).expect("write");

        let result = run_html(&input, &scratch.spec(layout));

        check_outcome(result, &source)?;
    }

    /// 任意の文を段落と太字に分けた `.docx` を翻訳しても、成功か型付きの断りで終わること
    #[test]
    fn word_files_end_in_success_or_typed_refusal(source in any_text(), layout in any_layout()) {
        let scratch = Scratch::new();
        let input = scratch.root.join("in.docx");
        std::fs::write(&input, docx_from_text(&source)).expect("write");

        let result = run_word(&input, &scratch.spec(layout));

        check_word_outcome(result, &source)?;
    }

    /// 任意のバイト列のファイルを翻訳しても panic せず、成功か型付きのエラーで終わること
    #[test]
    fn binary_files_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        let scratch = Scratch::new();
        let spec = scratch.spec(FileLayout::Translated);
        for name in ["bin.txt", "bin.md", "bin.html", "bin.xhtml", "bin.mhtml", "bin.docx"] {
            let input = scratch.root.join(name);
            std::fs::write(&input, &bytes).expect("write");
            let _ = if name.ends_with("txt") || name.ends_with("md") {
                run_text(&input, &spec)
            } else if name.ends_with("docx") {
                run_word(&input, &spec)
            } else {
                run_html(&input, &spec)
            };
        }
    }

    /// 段落の並びを訳すと、入力と同じ数の訳が返ること
    #[test]
    fn segments_keep_count(
        segments in prop::collection::vec(any_text(), 0..12),
        mode in any_mode(),
    ) {
        let job = ENGINE.translate_segments(
            segments.clone(),
            mode,
            Glossary::default(),
            Arc::default(),
        );
        let result = job
            .recv_timeout(REPLY_TIMEOUT)
            .map_err(|error| TestCaseError::fail(format!("応答なし: {error}")))?;
        let output = result.map_err(|error| TestCaseError::fail(format!("失敗: {error}")))?;
        prop_assert_eq!(output.texts.len(), segments.len());
    }

    /// 任意の入力を直接翻訳しても、応答が返ること
    #[test]
    fn plain_translation_always_replies(text in any_text(), mode in any_mode()) {
        let job = ENGINE.translate(text, mode);
        let mut waited = 0;
        loop {
            match job.try_recv() {
                Ok(_) => break,
                Err(std::sync::mpsc::TryRecvError::Empty) if waited < 500 => {
                    waited += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => {
                    return Err(TestCaseError::fail(format!("応答なし: {error}")));
                }
            }
        }
    }
}
