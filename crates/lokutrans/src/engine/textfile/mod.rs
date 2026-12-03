//! テキスト・Markdown・字幕 (SRT・WebVTT) ファイルを翻訳する
//!
//! 文字コードを判定して読み込み、空行で区切った段落を `TranslatorService` でまとめて訳し、
//! 元の行構成・改行コードのまま UTF-8 で保存する
//! Markdown ではコードブロック・フロントマター・HTML ブロック・インラインコード・リンク先などを訳さずに残す
//! 字幕では番号・タイムコード・設定行を訳さずに残し、キューの本文だけを訳す。装飾のタグも残す
//! 出力形式が並べる形式を含むときは、段落ごとに原文と訳文を交互に置いた対訳も保存する
//! (字幕ではキューの中に原文と訳文を 2 行で置く)

mod document;
pub(crate) mod encoding;
pub(crate) mod inline;
#[cfg(test)]
mod property_tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::config::FileLayout;
use crate::detect::{DirectionMode, TranslationDirection};
use crate::engine::pipeline::{self, FileHandler, LoadLimits, LoadedFile, Outcome, Rendering};
use crate::error::{Error, TextFileError};
use crate::glossary::Glossary;
use crate::output::{self, OutputDestination, OutputPaths, OutputSpec};
use crate::persist;
use crate::source::SourceFile;
use crate::translator::TranslatorService;
use document::{Document, RenderStyle};
use inline::Protected;

// ======================================================================
// 定数
// ======================================================================

/// プレーンテキストの拡張子
const TEXT_EXTENSIONS: [&str; 1] = ["txt"];
/// Markdown の拡張子
const MARKDOWN_EXTENSIONS: [&str; 2] = ["md", "markdown"];
/// 字幕 (SRT・WebVTT) の拡張子
const SUBTITLE_EXTENSIONS: [&str; 2] = ["srt", "vtt"];
/// 拡張子が無いときに使う拡張子
const FALLBACK_EXTENSION: &str = "txt";
/// 原文と訳文を交互に置いたファイルの名前に足す印
const BILINGUAL_TAG: &str = "bilingual";

// ======================================================================
// 型
// ======================================================================

/// 翻訳できるテキストファイルの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFormat {
    /// プレーンテキスト (`.txt`)
    Plain,
    /// Markdown (`.md` `.markdown`)
    Markdown,
    /// 字幕 (`.srt` `.vtt`)。キューの本文だけを訳す
    Subtitle,
}

impl TextFormat {
    /// 拡張子からファイルの種類を決める
    ///
    /// # Arguments
    /// * `path` - ファイルのパス
    ///
    /// # Returns
    /// * `Option<TextFormat>` - 大文字小文字を問わず `txt` / `md` / `markdown` / `srt` / `vtt` なら種類。それ以外は `None`
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        let matches = |names: &[&str]| {
            names
                .iter()
                .any(|name| extension.eq_ignore_ascii_case(name))
        };
        if matches(&TEXT_EXTENSIONS) {
            Some(Self::Plain)
        } else if matches(&MARKDOWN_EXTENSIONS) {
            Some(Self::Markdown)
        } else if matches(&SUBTITLE_EXTENSIONS) {
            Some(Self::Subtitle)
        } else {
            None
        }
    }
}

/// テキストファイル翻訳の段階と進み具合 (字幕・HTML・Word も同じ段階で進める)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextProgress {
    /// ファイルを読み込んで段落に分けている
    Reading,
    /// 翻訳している
    Translating {
        /// 推論に回した文の数
        done: usize,
        /// 全文数
        total: usize,
    },
    /// 訳文を保存している
    Writing,
}

impl TextProgress {
    /// 全体を 100 としたおおよその進み具合を返す
    ///
    /// 読み込み 5%・翻訳 90%・保存 5% で配分する
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `u8` - 0 から 100
    #[must_use]
    pub fn percent(self) -> u8 {
        match self {
            Self::Reading => 0,
            Self::Translating { done, total } => {
                let ratio = (done.min(total) * 90).checked_div(total).unwrap_or(0);
                u8::try_from(5 + ratio).unwrap_or(95)
            }
            Self::Writing => 95,
        }
    }

    /// ステータス表示の文言を返す
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `String` - `翻訳中 3/10 文` など
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Reading => "ファイルを読み込み中".to_owned(),
            Self::Translating { done, total } => format!("翻訳中 {done}/{total} 文"),
            Self::Writing => "訳文を保存中".to_owned(),
        }
    }
}

/// テキストファイル翻訳の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSummary {
    /// 保存したパス (訳文・対訳の順)
    pub outputs: Vec<PathBuf>,
    /// 訳した段落の数
    pub translated_blocks: usize,
    /// 主に使った方向
    pub direction: TranslationDirection,
    /// 入力または出力の上限で切れた疑いがある文の数
    pub truncated_sentences: usize,
    /// 記法を保てなかったため、原文のまま残した段落の数
    pub kept_original_blocks: usize,
    /// リンクや書式を保てず、書式を外して訳した段落の数 (HTML・Word のみ)
    pub simplified_blocks: usize,
}

/// テキスト・Markdown・字幕の読み込みと保存先
struct Text;

/// 読み込んだテキストファイル
struct TextFile {
    /// 空行で分けた段落
    document: Document,
    /// 訳す段落の退避結果 (`document` のセグメントと同じ順)
    protected: Vec<Protected>,
    /// 実際に訳すセグメントの番号 (`protected` のうち訳す文字があるもの)
    indices: Vec<usize>,
    /// セグメントと同じ順の訳。訳さなかった・戻せなかったものは `None`
    translations: Vec<Option<String>>,
    /// 保存で BOM を付けるか
    bom: bool,
}

/// 段落ごとの訳を元の記法へ戻した結果
#[derive(Debug, Clone, PartialEq, Eq)]
struct Restored {
    /// セグメントと同じ順の訳。訳さなかった・戻せなかったものは `None`
    translations: Vec<Option<String>>,
    /// 訳したセグメントごとの結果 (記法を戻せず原文のまま残したものは `Kept`)
    outcomes: Vec<Outcome>,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// テキストファイルを翻訳して保存する
///
/// 読み込み・翻訳・保存の順に進め、`on_progress` へ進み具合を渡す
/// `cancel` が立つと、翻訳のバッチの合間で止める
///
/// # Arguments
/// * `input` - 翻訳するファイル (読み込み済み。`.txt` `.md` `.markdown` `.srt` `.vtt`)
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
/// 文字コードを判別できない、訳す文字が無い、翻訳に失敗した、
/// 保存できない、または取り消した場合
pub fn translate_text_file(
    input: &SourceFile,
    output: &OutputSpec,
    engine: &TranslatorService,
    mode: DirectionMode,
    glossary: Glossary,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(TextProgress),
) -> Result<TextSummary, Error> {
    pipeline::run::<Text>(input, output, engine, mode, glossary, cancel, on_progress)
}

/// テキストファイルか (拡張子で見分ける)
///
/// # Arguments
/// * `path` - ファイルのパス
///
/// # Returns
/// * `bool` - 拡張子が `txt` `md` `markdown` `srt` `vtt` (大文字小文字を問わない) なら `true`
#[must_use]
pub fn is_text_file(path: &Path) -> bool {
    TextFormat::from_path(path).is_some()
}

/// 元のファイルと同じフォルダの既定の保存先を返す
///
/// `notes.md` を英→日で訳すと `notes.ja.md`、日→英なら `notes.en.md`
///
/// # Arguments
/// * `input` - 元のファイル
/// * `direction` - 翻訳方向
///
/// # Returns
/// * `PathBuf` - 保存先 (存在の有無は見ない)
#[must_use]
pub fn default_output_path(input: &Path, direction: TranslationDirection) -> PathBuf {
    output::tagged_path(input, direction.target_code(), FALLBACK_EXTENSION)
}

/// 原文と訳文を交互に置いた対訳ファイルの保存先を返す
///
/// `notes.ja.md` なら `notes.ja.bilingual.md`
///
/// # Arguments
/// * `translated` - 訳文だけのファイルの保存先
///
/// # Returns
/// * `PathBuf` - 対訳ファイルの保存先 (存在の有無は見ない)
#[must_use]
pub fn bilingual_path(translated: &Path) -> PathBuf {
    output::tagged_path(translated, BILINGUAL_TAG, FALLBACK_EXTENSION)
}

/// 出力形式に応じて、保存先の候補の先頭に使うファイル名を返す
///
/// 対訳だけを保存するときは `名前.ja.bilingual.md`、それ以外は `名前.ja.md`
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
        bilingual_path(&translated)
    } else {
        translated
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// バイト列を原子的に書き出す
///
/// # Arguments
/// * `path` - 保存先
/// * `bytes` - 書き出す内容
/// * `replace` - 既存のファイルを置き換えてよいか。偽なら既存のファイルがあると失敗する
///
/// # Returns
/// * `Result<(), TextFileError>` - 書き出しの結果
///
/// # Errors
/// 書き出せない場合
pub(crate) fn store(path: &Path, bytes: &[u8], replace: bool) -> Result<(), TextFileError> {
    let result = if replace {
        persist::write_atomic(path, bytes)
    } else {
        persist::write_new_atomic(path, bytes)
    };
    result.map_err(|error| TextFileError::Save {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

/// エンジンの訳を、退避した記法を戻してセグメントの位置へ並べる
///
/// 記法を戻せなかった段落は `None` にして、原文のまま残す
///
/// # Arguments
/// * `protected` - 全セグメントの退避結果
/// * `indices` - 実際に訳したセグメントの番号 (`texts` と同じ順)
/// * `texts` - エンジンの訳
///
/// # Returns
/// * `Restored` - セグメントと同じ順の訳と、原文のまま残した段落の数
fn restore_translations(protected: &[Protected], indices: &[usize], texts: &[String]) -> Restored {
    let mut translations = vec![None; protected.len()];
    let mut outcomes = Vec::with_capacity(indices.len());
    for (&index, text) in indices.iter().zip(texts) {
        match protected[index].restore(text) {
            Some(restored) => {
                translations[index] = Some(restored);
                outcomes.push(Outcome::Translated);
            }
            None => outcomes.push(Outcome::Kept),
        }
    }
    Restored {
        translations,
        outcomes,
    }
}

impl FileHandler for Text {
    type File<'a> = TextFile;

    fn load(input: &Path, bytes: &[u8], _limits: LoadLimits) -> Result<TextFile, Error> {
        let format = TextFormat::from_path(input).unwrap_or(TextFormat::Plain);
        let decoded = encoding::decode(bytes)?;
        let document = Document::parse(&decoded.text, format);
        let protected: Vec<Protected> = document
            .segments()
            .iter()
            .map(|segment| inline::protect(segment, format, document.labels()))
            .collect();
        let indices = protected
            .iter()
            .enumerate()
            .filter(|(_, protected)| protected.has_text())
            .map(|(index, _)| index)
            .collect();
        Ok(TextFile {
            document,
            protected,
            indices,
            translations: Vec::new(),
            bom: decoded.encoding.writes_bom(),
        })
    }

    fn output_paths(
        input: &Path,
        output: &OutputSpec,
        direction: TranslationDirection,
    ) -> OutputPaths {
        resolve_outputs(&output.destination, output.layout, input, direction)
    }
}

impl LoadedFile for TextFile {
    fn segments(&self) -> Vec<String> {
        self.indices
            .iter()
            .map(|&index| self.protected[index].text().to_owned())
            .collect()
    }

    fn apply(&mut self, texts: &[String]) -> Vec<Outcome> {
        let restored = restore_translations(&self.protected, &self.indices, texts);
        self.translations = restored.translations;
        restored.outcomes
    }

    fn render(&self, rendering: Rendering, _path: &Path) -> Result<Vec<u8>, TextFileError> {
        let style = match rendering {
            Rendering::Translated => RenderStyle::Translated,
            Rendering::SideBySide => RenderStyle::Bilingual,
        };
        let text = self.document.render(&self.translations, style);
        Ok(encoding::encode(&text, self.bom))
    }
}

/// 出力形式と保存先から、保存するファイルのパスを決める
///
/// 元のファイルの隣やフォルダへ保存するときは、どのファイルも重ならない番号をそろえて付ける
fn resolve_outputs(
    destination: &OutputDestination,
    layout: FileLayout,
    input: &Path,
    direction: TranslationDirection,
) -> OutputPaths {
    output::resolve_outputs(
        destination,
        layout,
        &default_output_path(input, direction),
        bilingual_path,
    )
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;

    use super::*;
    use crate::test_support::TempDir;

    /// 拡張子で種類を見分け、大文字小文字を問わないこと
    #[test]
    fn format_follows_extension() {
        assert_eq!(
            TextFormat::from_path(Path::new("a.txt")),
            Some(TextFormat::Plain)
        );
        assert_eq!(
            TextFormat::from_path(Path::new("a.TXT")),
            Some(TextFormat::Plain)
        );
        assert_eq!(
            TextFormat::from_path(Path::new("a.md")),
            Some(TextFormat::Markdown)
        );
        assert_eq!(
            TextFormat::from_path(Path::new("a.Markdown")),
            Some(TextFormat::Markdown)
        );
        assert_eq!(
            TextFormat::from_path(Path::new("a.srt")),
            Some(TextFormat::Subtitle)
        );
        assert_eq!(
            TextFormat::from_path(Path::new("a.VTT")),
            Some(TextFormat::Subtitle)
        );
        assert_eq!(TextFormat::from_path(Path::new("a.pdf")), None);
        assert_eq!(TextFormat::from_path(Path::new("txt")), None);
        assert!(is_text_file(Path::new(r"C:\docs\README.md")));
        assert!(!is_text_file(Path::new(r"C:\docs\a.docx")));
    }

    /// 既定の保存先は方向の言語コードを拡張子の前に付け、元の拡張子を保つこと
    #[test]
    fn default_output_path_keeps_extension() {
        assert_eq!(
            default_output_path(Path::new(r"C:\docs\notes.md"), TranslationDirection::EnJa),
            PathBuf::from(r"C:\docs\notes.ja.md")
        );
        assert_eq!(
            default_output_path(Path::new(r"C:\docs\log.TXT"), TranslationDirection::JaEn),
            PathBuf::from(r"C:\docs\log.en.TXT")
        );
        assert_eq!(
            bilingual_path(Path::new(r"C:\docs\notes.ja.md")),
            PathBuf::from(r"C:\docs\notes.ja.bilingual.md")
        );
        let input = Path::new(r"C:\docs\notes.markdown");
        assert_eq!(
            suggested_output_path(input, TranslationDirection::EnJa, FileLayout::Both),
            PathBuf::from(r"C:\docs\notes.ja.markdown")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::EnJa, FileLayout::SideBySide),
            PathBuf::from(r"C:\docs\notes.ja.bilingual.markdown")
        );
    }

    /// 進み具合を段階ごとの配分で百分率にすること
    #[test]
    fn progress_percent_spans_stages() {
        assert_eq!(TextProgress::Reading.percent(), 0);
        assert_eq!(
            TextProgress::Translating { done: 0, total: 10 }.percent(),
            5
        );
        assert_eq!(
            TextProgress::Translating { done: 5, total: 10 }.percent(),
            50
        );
        assert_eq!(TextProgress::Translating { done: 0, total: 0 }.percent(), 5);
        assert_eq!(TextProgress::Writing.percent(), 95);
    }

    /// 元のファイルの隣では出力形式ごとのファイルだけを作り、番号をそろえること
    #[test]
    fn resolve_outputs_beside_input_keeps_numbers_aligned() {
        let guard = TempDir::new("text-resolve");
        let input = guard.path().join("notes.md");
        let beside = OutputDestination::BesideInput;
        let direction = TranslationDirection::EnJa;

        let paths = resolve_outputs(&beside, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("notes.ja.md")));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("notes.ja.bilingual.md"))
        );

        // 対訳だけが既にあれば、訳文も同じ番号へ送る
        fs::write(guard.path().join("notes.ja.bilingual.md"), b"x").expect("write");
        let paths = resolve_outputs(&beside, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("notes.ja (2).md")));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("notes.ja (2).bilingual.md"))
        );

        // 訳文だけの形式は、対訳の有無を見ない
        let paths = resolve_outputs(&beside, FileLayout::Translated, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("notes.ja.md")));
        assert_eq!(paths.side_by_side, None);
    }

    /// 指定した保存先は訳文に使い、両方保存するときだけ隣に対訳を足して上書きしないこと
    #[test]
    fn resolve_outputs_for_chosen_path() {
        let guard = TempDir::new("text-resolve-path");
        let chosen = guard.path().join("out.md");
        let destination = OutputDestination::Path(chosen.clone());
        let input = guard.path().join("notes.md");
        let direction = TranslationDirection::EnJa;

        let paths = resolve_outputs(&destination, FileLayout::SideBySide, &input, direction);
        assert_eq!(paths.translated, None);
        assert_eq!(paths.side_by_side, Some(chosen.clone()));

        fs::write(guard.path().join("out.bilingual.md"), b"x").expect("write");
        let paths = resolve_outputs(&destination, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(chosen));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("out.bilingual (2).md"))
        );
    }

    /// 記法を戻せない段落は原文のまま残し、件数に数えること
    #[test]
    fn restore_translations_keeps_original_when_markup_is_lost() {
        let labels = HashSet::new();
        let protected: Vec<Protected> = ["Use `a` now.", "Plain text.", "Run `b` too."]
            .iter()
            .map(|segment| inline::protect(segment, TextFormat::Markdown, &labels))
            .collect();
        let indices = [0, 2];
        let texts = ["Zxqa を使う。".to_owned(), "もう実行する。".to_owned()];
        let restored = restore_translations(&protected, &indices, &texts);
        assert_eq!(
            restored.translations,
            vec![Some("`a` を使う。".to_owned()), None, None]
        );
        assert_eq!(restored.outcomes, [Outcome::Translated, Outcome::Kept]);
    }
}
