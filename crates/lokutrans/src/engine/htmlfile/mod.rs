//! HTML・XHTML・MHTML ファイルを翻訳する
//!
//! 文字コードを判定して文書の木に読み込み、段落と一部の属性を `TranslatorService` でまとめて訳し、
//! タグを戻した文書を UTF-8 で保存する。MHTML はルートの HTML 部分だけを訳し、画像などの部分はそのまま残す
//! 出力形式が並べる形式を含むときは、原文と訳文を左右の枠に並べたページも保存する

mod charset;
mod dom;
mod frames;
mod mhtml;
#[cfg(test)]
mod property_tests;
mod segment;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::config::FileLayout;
use crate::detect::{DirectionMode, TranslationDirection};
use crate::engine::pipeline::{self, FileHandler, LoadLimits, LoadedFile, Outcome, Rendering};
use crate::error::{Error, TextFileError};
use crate::glossary::Glossary;
use crate::output::{self, OutputPaths, OutputSpec};
use crate::source::SourceFile;
use crate::textfile::{self, TextProgress, TextSummary};
use crate::translator::TranslatorService;
use dom::{Page, Syntax};
use frames::{FrameSource, side_by_side_page};
use mhtml::{Archive, ORIGINAL_FRAME_ID, TRANSLATED_FRAME_ID};
use segment::Unit;

// ======================================================================
// 定数
// ======================================================================

/// HTML の拡張子
const HTML_EXTENSIONS: [&str; 2] = ["html", "htm"];
/// XHTML の拡張子
const XHTML_EXTENSIONS: [&str; 2] = ["xhtml", "xht"];
/// MHTML の拡張子
const MHTML_EXTENSIONS: [&str; 2] = ["mhtml", "mht"];
/// 原文と訳文を並べたファイルの名前に足す印
const SIDE_BY_SIDE_TAG: &str = "side-by-side";
/// 拡張子が無いときに使う拡張子
const FALLBACK_EXTENSION: &str = "html";

// ======================================================================
// 型
// ======================================================================

/// 翻訳できる HTML ファイルの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlFormat {
    /// HTML (`.html` `.htm`)
    Html,
    /// XHTML (`.xhtml` `.xht`)。XML として読み書きする
    Xhtml,
    /// MHTML (`.mhtml` `.mht`)。ルートの HTML 部分を訳す
    Mhtml,
}

impl HtmlFormat {
    /// 拡張子からファイルの種類を決める
    ///
    /// # Arguments
    /// * `path` - ファイルのパス
    ///
    /// # Returns
    /// * `Option<HtmlFormat>` - 大文字小文字を問わず対応する拡張子なら種類。それ以外は `None`
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        let matches = |names: &[&str]| {
            names
                .iter()
                .any(|name| extension.eq_ignore_ascii_case(name))
        };
        if matches(&HTML_EXTENSIONS) {
            Some(Self::Html)
        } else if matches(&XHTML_EXTENSIONS) {
            Some(Self::Xhtml)
        } else if matches(&MHTML_EXTENSIONS) {
            Some(Self::Mhtml)
        } else {
            None
        }
    }
}

/// 読み込んだ原文
struct Source<'a> {
    /// MHTML のときの全体
    archive: Option<Archive<'a>>,
    /// HTML の本文
    text: String,
    /// 元のページの URL (MHTML の `Content-Location`)
    location: Option<String>,
    /// 読み書きの書式
    syntax: Syntax,
}

/// HTML・XHTML・MHTML の読み込みと保存先
struct Html;

/// 読み込んだ HTML ファイル
struct HtmlFile<'a> {
    /// 読み込んだ原文
    source: Source<'a>,
    /// 訳文を書き戻す文書の木
    page: Page,
    /// 訳す単位
    units: Vec<Unit>,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// HTML・XHTML・MHTML ファイルを翻訳して保存する
///
/// 読み込み・翻訳・保存の順に進め、`on_progress` へ進み具合を渡す
/// `cancel` が立つと、翻訳のバッチの合間で止める
///
/// # Arguments
/// * `input` - 翻訳するファイル (読み込み済み。`.html` `.htm` `.xhtml` `.xht` `.mhtml` `.mht`)
/// * `output` - 保存先と出力形式
/// * `engine` - 翻訳エンジン
/// * `mode` - 方向モード
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `on_progress` - 進み具合を受け取る関数
///
/// # Returns
/// * `Result<TextSummary, Error>` - 保存したパスと件数
///
/// # Errors
/// 文字コードを判別できない、MHTML の形式が読めない、訳す文字が無い、
/// 翻訳に失敗した、保存できない、または取り消した場合
pub fn translate_html_file(
    input: &SourceFile,
    output: &OutputSpec,
    engine: &TranslatorService,
    mode: DirectionMode,
    glossary: Glossary,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(TextProgress),
) -> Result<TextSummary, Error> {
    pipeline::run::<Html>(input, output, engine, mode, glossary, cancel, on_progress)
}

/// HTML・XHTML・MHTML のファイルか (拡張子で見分ける)
///
/// # Arguments
/// * `path` - ファイルのパス
///
/// # Returns
/// * `bool` - 拡張子が `html` `htm` `xhtml` `xht` `mhtml` `mht` (大文字小文字を問わない) なら `true`
#[must_use]
pub fn is_html_file(path: &Path) -> bool {
    HtmlFormat::from_path(path).is_some()
}

/// 元のファイルと同じフォルダの既定の保存先を返す
///
/// `page.html` を英→日で訳すと `page.ja.html`、日→英なら `page.en.html`
///
/// # Arguments
/// * `input` - 元のファイル
/// * `direction` - 翻訳方向
///
/// # Returns
/// * `PathBuf` - 保存先 (存在の有無は見ない)
#[must_use]
pub fn default_output_path(input: &Path, direction: TranslationDirection) -> PathBuf {
    textfile::default_output_path(input, direction)
}

/// 原文と訳文を並べたファイルの保存先を返す
///
/// `page.ja.html` なら `page.ja.side-by-side.html`
///
/// # Arguments
/// * `translated` - 訳文だけのファイルの保存先
///
/// # Returns
/// * `PathBuf` - 並べたファイルの保存先 (存在の有無は見ない)
#[must_use]
pub fn side_by_side_path(translated: &Path) -> PathBuf {
    output::tagged_path(translated, SIDE_BY_SIDE_TAG, FALLBACK_EXTENSION)
}

/// 出力形式に応じて、保存先の候補の先頭に使うファイル名を返す
///
/// 並べたファイルだけを保存するときは `名前.ja.side-by-side.html`、それ以外は `名前.ja.html`
///
/// # Arguments
/// * `input` - 元のファイル
/// * `direction` - 翻訳方向
/// * `layout` - 出力形式
///
/// # Returns
/// * `PathBuf` - 保存先の候補 (存在の有無は見ない)
#[must_use]
pub fn suggested_output_path(
    input: &Path,
    direction: TranslationDirection,
    layout: FileLayout,
) -> PathBuf {
    let translated = default_output_path(input, direction);
    if layout == FileLayout::SideBySide {
        side_by_side_path(&translated)
    } else {
        translated
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

impl<'a> Source<'a> {
    /// ファイルの内容から HTML の本文を取り出す
    ///
    /// MHTML はルートの HTML 部分を、その `charset` で読む
    fn load(bytes: &'a [u8], format: HtmlFormat) -> Result<Self, TextFileError> {
        match format {
            HtmlFormat::Mhtml => {
                let archive = Archive::parse(bytes)?;
                let root = archive.root_html();
                let text = charset::decode(&root.bytes, root.charset.as_deref(), false)?;
                Ok(Self {
                    archive: Some(archive),
                    text,
                    location: root.location,
                    syntax: Syntax::Html,
                })
            }
            HtmlFormat::Html | HtmlFormat::Xhtml => {
                let xml = format == HtmlFormat::Xhtml;
                Ok(Self {
                    archive: None,
                    text: charset::decode(bytes, None, xml)?,
                    location: None,
                    syntax: if xml { Syntax::Xml } else { Syntax::Html },
                })
            }
        }
    }

    /// 訳文だけのファイルの内容を返す
    fn translated_bytes(&self, page: &Page) -> Vec<u8> {
        let html = page.serialize();
        match &self.archive {
            Some(archive) => archive.with_root(&html),
            None => html.into_bytes(),
        }
    }

    /// 原文と訳文を左右に並べたファイルの内容を返す
    ///
    /// MHTML では枠の中の相対パスを元のページの URL で引けるよう、両方に `<base>` を置く
    fn side_by_side_bytes(&self, page: &Page) -> Vec<u8> {
        let title = page.title();
        let Some(archive) = &self.archive else {
            return side_by_side_page(
                title.as_deref(),
                FrameSource::Inline(&self.text),
                FrameSource::Inline(&page.serialize()),
            )
            .into_bytes();
        };
        let original = Page::parse(&self.text, Syntax::Html);
        original.declare_utf8();
        if let Some(location) = &self.location {
            original.insert_base(location);
            page.insert_base(location);
        }
        let wrapper = side_by_side_page(
            title.as_deref(),
            FrameSource::Url(&format!("cid:{ORIGINAL_FRAME_ID}")),
            FrameSource::Url(&format!("cid:{TRANSLATED_FRAME_ID}")),
        );
        archive.with_frames(&wrapper, &original.serialize(), &page.serialize())
    }
}

impl FileHandler for Html {
    type File<'a> = HtmlFile<'a>;

    fn load<'a>(input: &Path, bytes: &'a [u8], _limits: LoadLimits) -> Result<HtmlFile<'a>, Error> {
        let format = HtmlFormat::from_path(input).unwrap_or(HtmlFormat::Html);
        let source = Source::load(bytes, format)?;
        let page = Page::parse(&source.text, source.syntax);
        let units = segment::collect(page.document());
        Ok(HtmlFile {
            source,
            page,
            units,
        })
    }

    fn output_paths(
        input: &Path,
        output: &OutputSpec,
        direction: TranslationDirection,
    ) -> OutputPaths {
        output::resolve_outputs(
            &output.destination,
            output.layout,
            &default_output_path(input, direction),
            side_by_side_path,
        )
    }
}

impl LoadedFile for HtmlFile<'_> {
    fn segments(&self) -> Vec<String> {
        self.units
            .iter()
            .map(|unit| unit.text().to_owned())
            .collect()
    }

    fn apply(&mut self, texts: &[String]) -> Vec<Outcome> {
        self.units
            .iter()
            .zip(texts)
            .map(|(unit, text)| unit.apply(text))
            .collect()
    }

    fn retry_segments(&self, index: usize) -> Vec<String> {
        self.units[index].retry_texts()
    }

    fn apply_retry(&mut self, index: usize, texts: &[String]) -> Outcome {
        self.units[index].apply_retry(texts)
    }

    fn finish(&mut self, direction: TranslationDirection) {
        self.page.declare_utf8();
        self.page.set_language(direction.target_code());
    }

    fn render(&self, rendering: Rendering, _path: &Path) -> Result<Vec<u8>, TextFileError> {
        Ok(match rendering {
            Rendering::Translated => self.source.translated_bytes(&self.page),
            Rendering::SideBySide => self.source.side_by_side_bytes(&self.page),
        })
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::output::OutputDestination;
    use crate::test_support::TempDir;

    /// 拡張子で種類を見分け、大文字小文字を問わないこと
    #[test]
    fn format_follows_extension() {
        assert_eq!(
            HtmlFormat::from_path(Path::new("a.HTML")),
            Some(HtmlFormat::Html)
        );
        assert_eq!(
            HtmlFormat::from_path(Path::new("a.htm")),
            Some(HtmlFormat::Html)
        );
        assert_eq!(
            HtmlFormat::from_path(Path::new("a.xhtml")),
            Some(HtmlFormat::Xhtml)
        );
        assert_eq!(
            HtmlFormat::from_path(Path::new("a.mht")),
            Some(HtmlFormat::Mhtml)
        );
        assert_eq!(HtmlFormat::from_path(Path::new("a.md")), None);
        assert!(is_html_file(Path::new(r"C:\web\index.mhtml")));
        assert!(!is_html_file(Path::new(r"C:\web\style.css")));
    }

    /// 保存先は元の拡張子を保ち、並べたファイルには `.side-by-side` を足すこと
    #[test]
    fn output_paths_keep_extension() {
        let input = Path::new(r"C:\web\page.mhtml");
        assert_eq!(
            default_output_path(input, TranslationDirection::EnJa),
            PathBuf::from(r"C:\web\page.ja.mhtml")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::JaEn, FileLayout::SideBySide),
            PathBuf::from(r"C:\web\page.en.side-by-side.mhtml")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::EnJa, FileLayout::Both),
            PathBuf::from(r"C:\web\page.ja.mhtml")
        );
    }

    /// 元のファイルの隣では、訳文と並べたファイルの番号をそろえること
    #[test]
    fn outputs_beside_input_share_numbers() {
        let guard = TempDir::new("html-resolve");
        let input = guard.path().join("page.html");
        fs::write(guard.path().join("page.ja.side-by-side.html"), b"x").expect("write");
        let paths = output::resolve_outputs(
            &OutputDestination::BesideInput,
            FileLayout::Both,
            &default_output_path(&input, TranslationDirection::EnJa),
            side_by_side_path,
        );
        assert_eq!(
            paths.translated,
            Some(guard.path().join("page.ja (2).html"))
        );
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("page.ja (2).side-by-side.html"))
        );
    }
}
