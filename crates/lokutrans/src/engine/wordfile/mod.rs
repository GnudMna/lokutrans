//! Word 文書 (`.docx`) を翻訳する
//!
//! ZIP の中の本文・ヘッダー・フッター・脚注・文末脚注の XML から段落を集めて `TranslatorService` でまとめて訳し、
//! 書式を戻した段落に差し替えた XML だけを書き換えて保存する。画像やスタイルなどほかの部分は元のまま残す
//! 出力形式が並べる形式を含むときは、段落ごとに原文と訳文を交互に置いた対訳も保存する

mod paragraph;
#[cfg(test)]
mod property_tests;
mod xml;

use std::borrow::Cow;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::FileLayout;
use crate::detect::{DirectionMode, TranslationDirection};
use crate::engine::pipeline::{self, FileHandler, LoadLimits, LoadedFile, Outcome, Rendering};
use crate::error::{Error, TextFileError};
use crate::glossary::Glossary;
use crate::output::{self, OutputPaths, OutputSpec};
use crate::source::SourceFile;
use crate::textfile::{TextProgress, TextSummary};
use crate::translator::TranslatorService;
use paragraph::{Names, Unit};
use xml::{Element, Part, Replacements};

// ======================================================================
// 定数
// ======================================================================

/// Word 文書の拡張子
const WORD_EXTENSIONS: [&str; 1] = ["docx"];
/// 原文と訳文を交互に置いたファイルの名前に足す印
const BILINGUAL_TAG: &str = "bilingual";
/// 拡張子が無いときに使う拡張子
const FALLBACK_EXTENSION: &str = "docx";
/// 部品の種類の一覧
const CONTENT_TYPES: &str = "[Content_Types].xml";
/// パッケージの関係
const PACKAGE_RELATIONSHIPS: &str = "_rels/.rels";
/// 本文を指す関係の種類の末尾 (Transitional と Strict で共通)
const OFFICE_DOCUMENT_RELATIONSHIP: &str = "/officeDocument";
/// 訳す部品の種類 (`application/vnd.openxmlformats-officedocument.wordprocessingml.` に続く部分)。この順に訳す
const TRANSLATED_PARTS: [&str; 5] = [
    "document.main+xml",
    "header+xml",
    "footer+xml",
    "footnotes+xml",
    "endnotes+xml",
];
/// 全部品の展開量の上限が、部品ごとの上限の何倍か
const TOTAL_LIMIT_FACTOR: u64 = 4;
/// Word の部品の種類の接頭辞
const WORD_TYPE_PREFIX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";

// ======================================================================
// 型
// ======================================================================

/// 読み込んだ訳す部品
struct Loaded {
    /// ZIP の中の名前
    name: String,
    /// XML の木
    part: Part,
    /// 本文の名前空間の接頭辞
    names: Names,
}

/// 部品を展開してよい量の残り
///
/// 部品ごとの上限に加え、全部品の合計にも上限 (部品ごとの上限の `TOTAL_LIMIT_FACTOR` 倍) を置く
/// ヘッダーなどを大量に持つ細工された文書でも、メモリを使い切らないようにする
struct ReadBudget {
    /// 部品 1 つを展開してよい上限 (バイト)
    per_part: u64,
    /// 全部品であと展開してよい量 (バイト)
    remaining: u64,
}

impl ReadBudget {
    /// 部品ごとの上限から作る
    fn new(per_part: u64) -> Self {
        Self {
            per_part,
            remaining: per_part.saturating_mul(TOTAL_LIMIT_FACTOR),
        }
    }

    /// 次の部品を展開してよい上限を返す
    fn limit(&self) -> u64 {
        self.per_part.min(self.remaining)
    }

    /// 展開した分を引く
    fn spend(&mut self, bytes: u64) {
        self.remaining = self.remaining.saturating_sub(bytes);
    }
}

/// Word 文書の読み込みと保存先
struct Word;

/// 読み込んだ Word 文書
struct WordFile<'a> {
    /// 元のファイルの内容 (訳さない部品を写す)
    bytes: &'a [u8],
    /// 訳す部品
    parts: Vec<Loaded>,
    /// 訳す段落
    units: Vec<Unit>,
    /// 訳文だけのファイルで差し替える段落
    translated_only: Replacements,
    /// 対訳のファイルで差し替える段落
    bilingual: Replacements,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// Word 文書を翻訳して保存する
///
/// 読み込み・翻訳・保存の順に進め、`on_progress` へ進み具合を渡す
/// `cancel` が立つと、翻訳のバッチの合間で止める
///
/// # Arguments
/// * `input` - 翻訳するファイル (読み込み済み。`.docx`)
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
/// Word 文書として読めない (`input` の `max_part_bytes` を超えて展開される部品を含む場合も含む)、訳す文字が無い、翻訳に失敗した、保存できない、または取り消した場合
pub fn translate_word_file(
    input: &SourceFile,
    output: &OutputSpec,
    engine: &TranslatorService,
    mode: DirectionMode,
    glossary: Glossary,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(TextProgress),
) -> Result<TextSummary, Error> {
    pipeline::run::<Word>(input, output, engine, mode, glossary, cancel, on_progress)
}

/// Word 文書か (拡張子で見分ける)
///
/// # Arguments
/// * `path` - ファイルのパス
///
/// # Returns
/// * `bool` - 拡張子が `docx` (大文字小文字を問わない) なら `true`
#[must_use]
pub fn is_word_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            WORD_EXTENSIONS
                .iter()
                .any(|name| extension.eq_ignore_ascii_case(name))
        })
}

/// 元のファイルと同じフォルダの既定の保存先を返す
///
/// `report.docx` を英→日で訳すと `report.ja.docx`、日→英なら `report.en.docx`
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
/// `report.ja.docx` なら `report.ja.bilingual.docx`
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
/// 対訳だけを保存するときは `名前.ja.bilingual.docx`、それ以外は `名前.ja.docx`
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

/// 部品の種類の一覧から訳す部品を探し、XML の木に読み込む
///
/// 本文・ヘッダー・フッター・脚注・文末脚注の順に並べる。本文が無ければ Word 文書として扱わない
/// 部品の種類は `Override` を優先し、無ければ拡張子ごとの `Default` で決める
/// パッケージの関係 (`_rels/.rels`) が本文を指していれば、本文の種類の部品はそれだけを本文とする
fn load_parts(bytes: &[u8], max_part_bytes: u64) -> Result<Vec<Loaded>, TextFileError> {
    let mut budget = ReadBudget::new(max_part_bytes);
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|_| TextFileError::InvalidWord)?;
    let types = read_entry(&mut archive, CONTENT_TYPES, &mut budget)
        .and_then(|text| Part::parse(&text))
        .ok_or(TextFileError::InvalidWord)?;
    let main = main_part_name(&mut archive, &mut budget);
    let entries: Vec<String> = archive
        .file_names()
        .filter_map(|name| name.ok().map(Cow::into_owned))
        .collect();
    let mut names: Vec<(usize, String)> = entries
        .into_iter()
        .filter_map(|name| {
            let content_type = content_type(&types.root, &name)?;
            let kind = content_type.strip_prefix(WORD_TYPE_PREFIX)?;
            let order = TRANSLATED_PARTS.iter().position(|part| *part == kind)?;
            let is_other_main = order == 0
                && main
                    .as_deref()
                    .is_some_and(|main| !main.eq_ignore_ascii_case(&name));
            (!is_other_main).then_some((order, name))
        })
        .collect();
    names.sort();
    if names.first().is_none_or(|(order, _)| *order != 0) {
        return Err(TextFileError::InvalidWord);
    }
    let mut parts = Vec::with_capacity(names.len());
    for (order, name) in names {
        let part = read_entry(&mut archive, &name, &mut budget).and_then(|text| Part::parse(&text));
        match part {
            Some(part) => parts.push(Loaded {
                names: Names::of(&part.root),
                name,
                part,
            }),
            // 本文が読めなければ断り、ヘッダーなどが読めなければその部品だけ訳さない
            None if order == 0 => return Err(TextFileError::InvalidWord),
            None => {}
        }
    }
    Ok(parts)
}

/// 部品の種類を返す
///
/// 部品ごとの `Override` を優先し、無ければ拡張子ごとの `Default` を使う。部品名と拡張子は大文字小文字を問わない
fn content_type(types: &Element, name: &str) -> Option<String> {
    let entries = types.child_elements();
    let local = |element: &Element| element.name.rsplit(':').next().map(str::to_owned);
    let overridden = entries.iter().find_map(|element| {
        let part = element.attr("PartName")?;
        (local(element).as_deref() == Some("Override")
            && part.trim_start_matches('/').eq_ignore_ascii_case(name))
        .then(|| element.attr("ContentType"))?
    });
    if overridden.is_some() {
        return overridden;
    }
    let extension = Path::new(name).extension()?.to_str()?;
    entries.iter().find_map(|element| {
        let declared = element.attr("Extension")?;
        (local(element).as_deref() == Some("Default") && declared.eq_ignore_ascii_case(extension))
            .then(|| element.attr("ContentType"))?
    })
}

/// パッケージの関係 (`_rels/.rels`) が指す本文の部品名を返す
///
/// 関係が無い・読めない・本文を指していなければ `None` を返す
fn main_part_name(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    budget: &mut ReadBudget,
) -> Option<String> {
    let rels =
        read_entry(archive, PACKAGE_RELATIONSHIPS, budget).and_then(|text| Part::parse(&text))?;
    rels.root.child_elements().iter().find_map(|element| {
        let is_main = element
            .attr("Type")
            .is_some_and(|kind| kind.ends_with(OFFICE_DOCUMENT_RELATIONSHIP))
            && element.attr("TargetMode").as_deref() != Some("External");
        is_main
            .then(|| element.attr("Target"))?
            .map(|target| target.trim_start_matches('/').to_owned())
    })
}

/// ZIP の中の部品を UTF-8 の文字列として読む
///
/// 無い・読めない・UTF-8 でなければ `None` を返す。先頭の BOM は除く
/// 展開後のサイズが部品ごとの上限か、全部品の合計の残りを超える部品は、宣言の大きさにかかわらず読まず `None` を返す
/// 読んだ分は `budget` から引く
fn read_entry(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    budget: &mut ReadBudget,
) -> Option<String> {
    let limit = budget.limit();
    let entry = archive.by_name(name).ok()?;
    if entry.size() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    // 宣言の大きさを偽る部品に備え、実際に読む量も上限で切る
    entry.take(limit + 1).read_to_end(&mut bytes).ok()?;
    let read = bytes.len() as u64;
    if read > limit {
        return None;
    }
    budget.spend(read);
    let text = String::from_utf8(bytes).ok()?;
    Some(
        text.strip_prefix('\u{feff}')
            .map(str::to_owned)
            .unwrap_or(text),
    )
}

/// 訳した部品を差し替えた ZIP を組み立てる
///
/// 訳す部品は差し替えを当てて書き直し、それ以外の部品は圧縮されたまま写す
fn package(
    bytes: &[u8],
    parts: &[Loaded],
    replacements: &Replacements,
    path: &Path,
) -> Result<Vec<u8>, TextFileError> {
    let save_error = |detail: String| TextFileError::Save {
        path: path.to_path_buf(),
        detail,
    };
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|error| save_error(error.to_string()))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len())));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .map_err(|error| save_error(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|error| save_error(error.to_string()))?
            .into_owned();
        let result = match parts.iter().find(|loaded| loaded.name == name) {
            Some(loaded) => {
                drop(entry);
                writer.start_file(name, options).and_then(|()| {
                    writer
                        .write_all(loaded.part.serialize(replacements).as_bytes())
                        .map_err(Into::into)
                })
            }
            None => writer.raw_copy_file(entry),
        };
        result.map_err(|error| save_error(error.to_string()))?;
    }
    let cursor = writer
        .finish()
        .map_err(|error| save_error(error.to_string()))?;
    Ok(cursor.into_inner())
}

impl FileHandler for Word {
    type File<'a> = WordFile<'a>;

    fn load<'a>(_input: &Path, bytes: &'a [u8], limits: LoadLimits) -> Result<WordFile<'a>, Error> {
        let parts = load_parts(bytes, limits.max_part_bytes)?;
        let units = parts
            .iter()
            .flat_map(|loaded| paragraph::collect(&loaded.part.root, &loaded.names))
            .collect();
        Ok(WordFile {
            bytes,
            parts,
            units,
            translated_only: Replacements::new(),
            bilingual: Replacements::new(),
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
            bilingual_path,
        )
    }
}

impl LoadedFile for WordFile<'_> {
    fn segments(&self) -> Vec<String> {
        self.units
            .iter()
            .flat_map(Unit::texts)
            .map(str::to_owned)
            .collect()
    }

    fn apply(&mut self, texts: &[String]) -> Vec<Outcome> {
        let mut outcomes = Vec::with_capacity(texts.len());
        let mut rest = texts;
        for unit in &self.units {
            let (mine, others) = rest.split_at(unit.texts().count().min(rest.len()));
            rest = others;
            let (unit_outcomes, rewrite) = unit.apply(mine);
            outcomes.extend(unit_outcomes);
            if let Some(rewrite) = rewrite {
                let key = Rc::as_ptr(&rewrite.paragraph);
                self.translated_only.insert(key, rewrite.translated);
                self.bilingual.insert(key, rewrite.bilingual);
            }
        }
        outcomes
    }

    fn render(&self, rendering: Rendering, path: &Path) -> Result<Vec<u8>, TextFileError> {
        let replacements = match rendering {
            Rendering::Translated => &self.translated_only,
            Rendering::SideBySide => &self.bilingual,
        };
        package(self.bytes, &self.parts, replacements, path)
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    /// テストで使う展開後の上限 (バイト)
    const TEST_LIMIT: u64 = 4 * 1024 * 1024;

    /// 拡張子で見分け、大文字小文字を問わないこと
    #[test]
    fn word_file_follows_extension() {
        assert!(is_word_file(Path::new(r"C:\docs\report.docx")));
        assert!(is_word_file(Path::new("a.DOCX")));
        assert!(!is_word_file(Path::new("a.doc")));
        assert!(!is_word_file(Path::new("a.docm")));
        assert!(!is_word_file(Path::new("docx")));
    }

    /// 保存先は元の拡張子を保ち、対訳には `.bilingual` を足すこと
    #[test]
    fn output_paths_keep_extension() {
        let input = Path::new(r"C:\docs\report.docx");
        assert_eq!(
            default_output_path(input, TranslationDirection::EnJa),
            PathBuf::from(r"C:\docs\report.ja.docx")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::JaEn, FileLayout::SideBySide),
            PathBuf::from(r"C:\docs\report.en.bilingual.docx")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::EnJa, FileLayout::Both),
            PathBuf::from(r"C:\docs\report.ja.docx")
        );
    }

    /// 部品の種類を拡張子ごとの既定で宣言した文書も、関係が指す本文を読むこと
    ///
    /// 本文と同じ種類になるほかの部品 (コメントなど) は本文として扱わない
    #[test]
    fn reads_parts_declared_by_default_type() {
        let paragraph = "<w:document xmlns:w=\"urn:w\"><w:body><w:p><w:r><w:t>Hi</w:t></w:r></w:p></w:body></w:document>";
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            (
                CONTENT_TYPES,
                "<Types xmlns=\"urn:t\"><Default Extension=\"XML\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/Header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/></Types>",
            ),
            (
                PACKAGE_RELATIONSHIPS,
                "<Relationships xmlns=\"urn:r\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"/word/document.xml\"/></Relationships>",
            ),
            ("word/comments.xml", paragraph),
            ("word/document.xml", paragraph),
            ("word/header1.xml", paragraph),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .expect("start");
            writer.write_all(content.as_bytes()).expect("write");
        }
        let bytes = writer.finish().expect("finish").into_inner();

        // 本文・ヘッダーの順に並び、部品名の大文字小文字の違いは問わない
        let names: Vec<String> = load_parts(&bytes, TEST_LIMIT)
            .expect("load")
            .into_iter()
            .map(|loaded| loaded.name)
            .collect();
        assert_eq!(names, ["word/document.xml", "word/header1.xml"]);
    }

    /// ZIP でないファイルと本文の無い ZIP は Word 文書として扱わないこと
    #[test]
    fn rejects_non_word_packages() {
        assert!(matches!(
            load_parts(b"not a zip", TEST_LIMIT),
            Err(TextFileError::InvalidWord)
        ));
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(CONTENT_TYPES, SimpleFileOptions::default())
            .expect("start");
        writer
            .write_all(b"<Types xmlns=\"urn:t\"><Default Extension=\"xml\" ContentType=\"application/xml\"/></Types>")
            .expect("write");
        let bytes = writer.finish().expect("finish").into_inner();
        assert!(matches!(
            load_parts(&bytes, TEST_LIMIT),
            Err(TextFileError::InvalidWord)
        ));
    }

    /// 展開後に上限を超える部品は読まず、Word 文書として扱わないこと
    ///
    /// 圧縮後は小さくても、展開するとメモリを使い切る文書を想定する
    #[test]
    fn rejects_oversized_entry() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file(CONTENT_TYPES, deflated).expect("start");
        writer
            .write_all(b"<Types xmlns=\"urn:t\"><Default Extension=\"xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>")
            .expect("write");
        writer
            .start_file("word/document.xml", deflated)
            .expect("start");
        // 上限を 1 バイト超える空白で埋めた本文
        let chunk = vec![b' '; 1024 * 1024];
        let chunks = usize::try_from(TEST_LIMIT / 1024 / 1024).expect("chunks");
        for _ in 0..chunks {
            writer.write_all(&chunk).expect("write");
        }
        writer.write_all(b" ").expect("write");
        let bytes = writer.finish().expect("finish").into_inner();

        // 圧縮後は小さいこと
        assert!(bytes.len() < 1024 * 1024);
        assert!(matches!(
            load_parts(&bytes, TEST_LIMIT),
            Err(TextFileError::InvalidWord)
        ));
    }

    /// 部品ごとの上限に収まっていても、合計が上限を超えたら残りの部品は読まないこと
    ///
    /// 本文は読み、合計を使い切ったあとのヘッダーは訳さない
    #[test]
    fn stops_reading_parts_after_total_budget() {
        let paragraph = "<w:document xmlns:w=\"urn:w\"><w:body><w:p><w:r><w:t>Hi</w:t></w:r></w:p></w:body></w:document>";
        let body = format!("{paragraph}{}", " ".repeat(2000));
        let headers: Vec<String> = (1..=8)
            .map(|index| format!("word/header{index}.xml"))
            .collect();
        let mut types = String::from(
            "<Types xmlns=\"urn:t\"><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>",
        );
        for header in &headers {
            write!(
                types,
                "<Override PartName=\"/{header}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/>"
            )
            .expect("write");
        }
        types.push_str("</Types>");
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file(CONTENT_TYPES, deflated).expect("start");
        writer.write_all(types.as_bytes()).expect("write");
        for name in std::iter::once(&"word/document.xml".to_owned()).chain(&headers) {
            writer.start_file(name, deflated).expect("start");
            writer.write_all(body.as_bytes()).expect("write");
        }
        let bytes = writer.finish().expect("finish").into_inner();

        // どの部品も 1 つの上限には収まるが、合計 (上限の 4 倍) には全部は収まらない
        let per_part = u64::try_from(body.len())
            .expect("len")
            .max(types.len() as u64);
        let loaded = load_parts(&bytes, per_part).expect("load");
        assert_eq!(loaded[0].name, "word/document.xml");
        assert!(
            loaded.len() < headers.len() + 1,
            "読んだ部品: {}",
            loaded.len()
        );
        // 上限を広げれば全部読める
        assert_eq!(
            load_parts(&bytes, per_part * 16).expect("load").len(),
            headers.len() + 1
        );
    }

    /// 合計の残りが部品ごとの上限より少なければ、残りを上限にすること
    #[test]
    fn budget_limit_shrinks_with_spending() {
        let mut budget = ReadBudget::new(100);
        assert_eq!(budget.limit(), 100);
        budget.spend(100 * (TOTAL_LIMIT_FACTOR - 1) + 10);
        assert_eq!(budget.limit(), 90);
        budget.spend(1000);
        assert_eq!(budget.limit(), 0);
    }
}
