//! PDF を見た目を保ったまま翻訳する
//!
//! テキストを段落ブロックにまとめて `TranslatorService` で訳し、訳したブロックの文字だけを消して同じ位置へ訳文を置く
//! 図・罫線・画像はそのまま残す。訳文の書体は使う文字だけに絞って埋め込む

mod compose;
mod content;
mod document;
mod extract;
mod font;
mod forms;
mod orient;
mod outline;
mod rtl;
mod typeset;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pdfium_render::prelude::{PdfDocument, PdfPageObjectsCommon};

use crate::config::FileLayout;
use crate::detect::{DirectionMode, TranslationDirection};
use crate::error::{Error, PdfError};
use crate::glossary::Glossary;
use crate::output::{self, OutputDestination, OutputPaths, OutputSpec};
use crate::persist;
use crate::source::SourceFile;
use crate::translator::TranslatorService;
use compose::{Measures, PageEdit, compose_page};
use extract::{Block, build_page_blocks, mark_repeated_margins};
use font::{FontStack, Metrics, Weight};
use forms::{FormDocument, FormText};
use orient::PageBox;

pub use document::{PDFIUM_DLL, library_path};
pub(crate) use extract::{is_japanese_or_chinese, is_unspaced, joins_without_space};

// ======================================================================
// 定数
// ======================================================================

/// PDF の拡張子
const PDF_EXTENSION: &str = "pdf";
/// 原文と訳文を並べた PDF のファイル名に足す印
const SIDE_BY_SIDE_TAG: &str = "side-by-side";

// ======================================================================
// 型
// ======================================================================

/// PDF 翻訳の段階と進み具合
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfProgress {
    /// ページの文字を読み取っている
    Reading {
        /// 読み終えたページ数
        page: usize,
        /// 全ページ数
        pages: usize,
    },
    /// 翻訳している
    Translating {
        /// 推論に回した文の数
        done: usize,
        /// 全文数
        total: usize,
    },
    /// 訳文を書き込んでいる
    Writing {
        /// 書き終えたページ数
        page: usize,
        /// 全ページ数
        pages: usize,
    },
    /// 原文と訳文を並べている
    Combining {
        /// 並べ終えたページ数
        page: usize,
        /// 全ページ数
        pages: usize,
    },
}

impl PdfProgress {
    /// 全体を 100 としたおおよその進み具合を返す
    ///
    /// 読み取り 10%・翻訳 70%・書き込み 10%・並べ替え 10% で配分する
    /// 並べ替えは左右並べの出力だけで、それ以外は書き込みの終わりが 90% になる
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `u8` - 0 から 100
    #[must_use]
    pub fn percent(self) -> u8 {
        let (base, span, done, total) = match self {
            Self::Reading { page, pages } => (0, 10, page, pages),
            Self::Translating { done, total } => (10, 70, done, total),
            Self::Writing { page, pages } => (80, 10, page, pages),
            Self::Combining { page, pages } => (90, 10, page, pages),
        };
        let ratio = (done.min(total) * span).checked_div(total).unwrap_or(0);
        u8::try_from(base + ratio).unwrap_or(100)
    }

    /// ステータス表示の文言を返す
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `String` - `ページを読み取り中 3/10` など
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Reading { page, pages } => format!("ページを読み取り中 {page}/{pages}"),
            Self::Translating { done, total } => format!("翻訳中 {done}/{total} 文"),
            Self::Writing { page, pages } => format!("訳文を書き込み中 {page}/{pages}"),
            Self::Combining { page, pages } => format!("原文と並べて保存中 {page}/{pages}"),
        }
    }
}

/// PDF 翻訳の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfSummary {
    /// 保存したパス (訳したページ・並べた PDF の順)
    pub outputs: Vec<PathBuf>,
    /// 全ページ数
    pub pages: usize,
    /// 訳した段落の数
    pub translated_blocks: usize,
    /// 訳さずに残した段落の数 (ヘッダ・フッタと、訳す語の無い段落)
    pub kept_blocks: usize,
    /// 主に使った方向
    pub direction: TranslationDirection,
    /// 縮小の下限でも枠に収まらなかった段落の数
    pub overflow_blocks: usize,
    /// 入力または出力の上限で切れた疑いがある文の数
    pub truncated_sentences: usize,
    /// 用語集の指定訳を適用できなかった文の数
    pub glossary_missed_sentences: usize,
    /// URL やメールアドレスが原文のまま残らなかった文の数
    pub changed_literal_sentences: usize,
}

/// 読み取ったページ
struct PageText {
    area: PageBox,
    blocks: Vec<Block>,
    /// ページ直下のオブジェクト数
    page_objects: usize,
    /// フォームの中の文字の場所
    form_texts: Vec<FormText>,
}

// ======================================================================
// 関数
// ======================================================================

/// PDF を翻訳して保存する
///
/// 読み取り・翻訳・書き込みの順に進め、`on_progress` へ進み具合を渡す
/// `cancel` が立つと、翻訳のバッチの合間かページの区切りで止める
///
/// # Arguments
/// * `input` - 翻訳する PDF (読み込み済み)
/// * `output` - 保存先と出力形式
/// * `engine` - 翻訳エンジン
/// * `mode` - 方向モード
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `on_progress` - 進み具合を受け取る関数
///
/// # Returns
/// * `Result<PdfSummary, Error>` - 保存したパスと件数
///
/// # Errors
/// 訳し先がタイ語・ヒンディー語・アラビア語・ヘブライ語、`pdfium.dll` が無い、PDF を開けない、訳す文字が無い、フォントが無い、翻訳に失敗した、保存できない、または取り消した場合
pub fn translate_pdf(
    input: &SourceFile,
    output: &OutputSpec,
    engine: &TranslatorService,
    mode: DirectionMode,
    glossary: Glossary,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(PdfProgress),
) -> Result<PdfSummary, Error> {
    reject_unsupported_target(mode)?;
    let pdfium = document::pdfium()?;
    let bytes = input.bytes();
    let reader = document::load(pdfium, bytes)?;
    // 並べる原文は同じバイト列を借りて読み、メモリを二重に持たない
    let original = if output.layout.writes_side_by_side() {
        Some(document::load(pdfium, bytes)?)
    } else {
        None
    };
    let (pages, forms) = read_pages(&reader, cancel, &mut on_progress)?;
    drop(reader);

    let segments: Vec<String> = pages
        .iter()
        .flat_map(|page| page.blocks.iter())
        .filter(|block| block.translates())
        .map(|block| block.body.clone())
        .collect();
    if segments.is_empty() {
        return Err(PdfError::NoText.into());
    }
    let translated =
        engine.translate_segments_wait(segments, mode, glossary, cancel, |progress| {
            on_progress(PdfProgress::Translating {
                done: progress.done,
                total: progress.total,
            });
        })?;
    let direction = translated.direction.ok_or(PdfError::NoText)?;
    let mut texts = translated.texts.into_iter();
    let page_translations: Vec<Vec<Option<String>>> = pages
        .iter()
        .map(|page| {
            page.blocks
                .iter()
                .map(|block| {
                    if block.translates() {
                        // 原文のまま残ったブロックは、書き直さずに元の見た目を保つ
                        texts.next().filter(|text| *text != block.body)
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect();

    let kept_blocks = pages
        .iter()
        .flat_map(|page| page.blocks.iter())
        .filter(|block| !block.translates())
        .count();
    let plan = plan_pages(&pages, &page_translations)?;
    // フォームの中の文字は、訳文を書き込む前に消しておく
    let stripped = hide_form_texts(&pages, &plan.edits, forms)?;
    let mut doc = document::load(pdfium, stripped.as_deref().unwrap_or(bytes))?;
    write_pages(&mut doc, &plan, cancel, &mut on_progress)?;
    let overflow_blocks = plan.edits.iter().map(|edit| edit.overflow).sum();
    let translated_blocks = page_translations
        .iter()
        .flatten()
        .filter(|text| text.is_some())
        .count();

    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let paths = resolve_outputs(&output.destination, output.layout, input.path(), direction);
    // 書き出しの前に全形式を生成し、結合の失敗で訳文だけ残る状態を避ける
    let mut rendered = Vec::new();
    if let Some(path) = paths.translated {
        let bytes = document::save_bytes(&doc).map_err(|detail| PdfError::Save {
            path: path.clone(),
            detail,
        })?;
        rendered.push((path, bytes));
    }
    if let (Some(path), Some(original)) = (paths.side_by_side, &original) {
        let bytes = document::side_by_side_bytes(pdfium, original, &doc, |page, pages| {
            on_progress(PdfProgress::Combining { page, pages });
        })?;
        rendered.push((path, bytes));
    }
    let mut written = Vec::new();
    for (path, bytes) in &rendered {
        if let Err(error) = store(path, bytes) {
            // 失敗した実行の結果に載らない新規ファイルを残さない
            for created in &written {
                crate::persist::remove_file_best_effort(created);
            }
            return Err(error.into());
        }
        written.push(path);
    }
    let outputs: Vec<PathBuf> = rendered.into_iter().map(|(path, _)| path).collect();

    Ok(PdfSummary {
        outputs,
        pages: pages.len(),
        translated_blocks,
        kept_blocks,
        direction,
        overflow_blocks,
        truncated_sentences: translated.truncated_sentences,
        glossary_missed_sentences: translated.glossary_missed.iter().sum(),
        changed_literal_sentences: translated.changed_literals.iter().sum(),
    })
}

/// 訳し先が PDF に正しく描けない言語なら、翻訳の前に断る
///
/// # Arguments
/// * `mode` - 方向モード
///
/// # Errors
/// 訳し先がタイ語・ヒンディー語・アラビア語・ヘブライ語の場合は `PdfError::UnsupportedScript`
fn reject_unsupported_target(mode: DirectionMode) -> Result<(), PdfError> {
    match mode.target_choice() {
        Some(target) if target.is_unsupported_in_pdf() => Err(PdfError::UnsupportedScript(target)),
        _ => Ok(()),
    }
}

/// バイト列を原子的に書き出す
///
/// 既存のファイルは置き換えずに失敗する
fn store(path: &Path, bytes: &[u8]) -> Result<(), PdfError> {
    persist::write_new_atomic(path, bytes).map_err(|error| PdfError::Save {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

/// 全ページの文字を読み取り、段落ブロックへまとめる
///
/// # Returns
/// * ページの文字と、フォームを書き換える文書 (フォームが無い、または扱えなければ `None`)
fn read_pages(
    doc: &PdfDocument<'_>,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(PdfProgress),
) -> Result<(Vec<PageText>, Option<FormDocument>), Error> {
    let count = usize::try_from(doc.pages().len()).unwrap_or(0);
    let mut pages = Vec::with_capacity(count);
    // フォームがあるページに当たるまで読み込まない
    let mut forms: Option<Option<FormDocument>> = None;
    for index in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let page = doc
            .pages()
            .get(page_index(index)?)
            .map_err(|error| PdfError::Open(error.to_string()))?;
        let area = document::page_box(&page)?;
        let usages = if document::has_forms(&page) {
            forms
                .get_or_insert_with(|| {
                    document::save_bytes(doc)
                        .ok()
                        .and_then(|bytes| FormDocument::open(&bytes))
                })
                .as_ref()
                .map_or_else(Vec::new, |forms| forms.scan(index))
        } else {
            Vec::new()
        };
        let read = document::text_runs(&page, &usages)?;
        pages.push(PageText {
            area,
            blocks: build_page_blocks(&read.runs, area),
            page_objects: read.page_objects,
            form_texts: read.form_texts,
        });
        on_progress(PdfProgress::Reading {
            page: index + 1,
            pages: count,
        });
    }
    // ヘッダ・フッタは全ページを読んでから、繰り返しで見分ける
    let mut blocks: Vec<Vec<Block>> = pages
        .iter_mut()
        .map(|page| std::mem::take(&mut page.blocks))
        .collect();
    mark_repeated_margins(&mut blocks);
    for (page, page_blocks) in pages.iter_mut().zip(blocks) {
        page.blocks = page_blocks;
    }
    Ok((pages, forms.flatten()))
}

/// 全ページの書き換え内容と、訳文の書体
struct Plan {
    regular: Metrics,
    bold: Metrics,
    edits: Vec<PageEdit>,
}

/// 訳文の書体を選び、各ページの書き換え内容を決める
fn plan_pages(
    pages: &[PageText],
    page_translations: &[Vec<Option<String>>],
) -> Result<Plan, Error> {
    let fonts = FontStack::system();
    let chars = || {
        page_translations
            .iter()
            .flatten()
            .flatten()
            .flat_map(|text| text.chars())
            .chain(pages.iter().flat_map(|page| {
                page.blocks.iter().flat_map(|block| {
                    block
                        .lines
                        .iter()
                        .flat_map(|line| line.text.chars())
                        .chain(block.marker.iter().flat_map(|marker| marker.chars()))
                })
            }))
    };
    let regular = fonts.metrics(Weight::Regular, chars())?;
    let bold = fonts.metrics(Weight::Bold, chars())?;
    let measures = Measures {
        regular: &regular,
        bold: &bold,
    };
    let edits = pages
        .iter()
        .zip(page_translations)
        .map(|(page, translations)| compose_page(&page.blocks, translations, page.area, &measures))
        .collect();
    Ok(Plan {
        regular,
        bold,
        edits,
    })
}

/// フォームの中の訳す文字を消した文書を作る
///
/// # Returns
/// * `Result<Option<Vec<u8>>, Error>` - 書き換えた PDF。消す文字が無ければ `None`
fn hide_form_texts(
    pages: &[PageText],
    edits: &[PageEdit],
    forms: Option<FormDocument>,
) -> Result<Option<Vec<u8>>, Error> {
    let Some(mut forms) = forms else {
        return Ok(None);
    };
    let mut changed = false;
    for (index, (page, edit)) in pages.iter().zip(edits).enumerate() {
        let (_, targets) = split_removals(&edit.remove, page.page_objects, &page.form_texts);
        if targets.is_empty() {
            continue;
        }
        forms.hide(index, &targets).map_err(PdfError::Edit)?;
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    Ok(Some(forms.save().map_err(PdfError::Edit)?))
}

/// 消すオブジェクト番号を、ページ直下とフォームの中に分ける
///
/// # Arguments
/// * `remove` - 消すオブジェクト番号 (`TextRun::object`)
/// * `page_objects` - ページ直下のオブジェクト数
/// * `form_texts` - フォームの中の文字の場所
///
/// # Returns
/// * ページ直下の番号と、フォームの中の文字の場所
fn split_removals(
    remove: &[usize],
    page_objects: usize,
    form_texts: &[FormText],
) -> (Vec<usize>, Vec<FormText>) {
    let page = remove
        .iter()
        .copied()
        .filter(|&object| object < page_objects)
        .collect();
    let forms = remove
        .iter()
        .filter_map(|object| object.checked_sub(page_objects))
        .filter_map(|index| form_texts.get(index).cloned())
        .collect();
    (page, forms)
}

/// 訳文の書体を埋め込み、各ページへ訳文を書き込む
fn write_pages(
    doc: &mut PdfDocument<'_>,
    plan: &Plan,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(PdfProgress),
) -> Result<(), Error> {
    let embedded = document::embed_fonts(doc, &plan.regular.subsets()?, &plan.bold.subsets()?)?;
    let measures = Measures {
        regular: &plan.regular,
        bold: &plan.bold,
    };

    let page_count = plan.edits.len();
    for (index, edit) in plan.edits.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if !edit.placements.is_empty() || !edit.remove.is_empty() {
            let mut pdf_page = doc
                .pages()
                .get(page_index(index)?)
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            // フォームの中の文字は消し終えている
            let (remove, _) = split_removals(&edit.remove, pdf_page.objects().len(), &[]);
            document::rewrite_page(
                &mut pdf_page,
                &remove,
                &edit.placements,
                &embedded,
                &measures,
            )?;
        }
        on_progress(PdfProgress::Writing {
            page: index + 1,
            pages: page_count,
        });
    }
    Ok(())
}

fn page_index(index: usize) -> Result<i32, PdfError> {
    i32::try_from(index).map_err(|error| PdfError::Open(error.to_string()))
}

/// 元のファイルと同じフォルダの既定の保存先を返す
///
/// `report.pdf` を英→日で訳すと `report.ja.pdf`、日→英なら `report.en.pdf`
///
/// # Arguments
/// * `input` - 元の PDF
/// * `direction` - 翻訳方向
///
/// # Returns
/// * `PathBuf` - 保存先 (存在の有無は見ない)
#[must_use]
pub fn default_output_path(input: &Path, direction: TranslationDirection) -> PathBuf {
    let stem = output::stem_or_default(input);
    let suffix = direction.target_code();
    input.with_file_name(format!("{stem}.{suffix}.{PDF_EXTENSION}"))
}

/// 原文と訳文を並べた PDF の保存先を返す
///
/// `report.ja.pdf` なら `report.ja.side-by-side.pdf`
///
/// # Arguments
/// * `translated` - 訳したページだけの PDF の保存先
///
/// # Returns
/// * `PathBuf` - 並べた PDF の保存先 (存在の有無は見ない)
#[must_use]
pub fn side_by_side_path(translated: &Path) -> PathBuf {
    let stem = output::stem_or_default(translated);
    translated.with_file_name(format!("{stem}.{SIDE_BY_SIDE_TAG}.{PDF_EXTENSION}"))
}

/// 出力形式に応じて、保存先の候補の先頭に使うファイル名を返す
///
/// 並べた PDF だけを保存するときは `名前.ja.side-by-side.pdf`、それ以外は `名前.ja.pdf`
///
/// # Arguments
/// * `input` - 元の PDF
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
        side_by_side_path,
    )
}

/// PDF のファイルか (拡張子で見分ける)
///
/// # Arguments
/// * `path` - ファイルのパス
///
/// # Returns
/// * `bool` - 拡張子が `pdf` (大文字小文字を問わない) なら `true`
#[must_use]
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(PDF_EXTENSION))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::detect::Language;
    use crate::test_support::TempDir;

    /// ページ直下の数を境に、消す番号をページとフォームへ分けること
    #[test]
    fn split_removals_separates_form_texts() {
        let form_text = |text| FormText {
            path: vec![0],
            text,
        };
        let form_texts = [form_text(0), form_text(1)];
        let (page, forms) = split_removals(&[0, 2, 3, 4], 3, &form_texts);
        assert_eq!(page, [0, 2]);
        assert_eq!(forms, form_texts);
    }

    /// 訳し先が 4 言語のモードは翻訳の前に断ること
    ///
    /// 訳し先だけの指定と、原文を固定した組のどちらも対象にする
    #[test]
    fn unsupported_target_is_rejected() {
        let into = DirectionMode::Into(Language::Th);
        assert!(matches!(
            reject_unsupported_target(into),
            Err(PdfError::UnsupportedScript(Language::Th))
        ));
        let pair = DirectionMode::from_choices(Some(Language::En), Some(Language::Ar));
        assert!(matches!(
            reject_unsupported_target(pair),
            Err(PdfError::UnsupportedScript(Language::Ar))
        ));
        // 原文を同じ言語に固定しても訳し先が 4 言語なら断る
        let same = DirectionMode::from_choices(None, Some(Language::He));
        assert!(reject_unsupported_target(same).is_err());
    }

    /// 自動・英日・日英・描ける言語への訳し先は断らないこと
    #[test]
    fn supported_target_is_accepted() {
        for mode in [
            DirectionMode::Auto,
            DirectionMode::EnJa,
            DirectionMode::JaEn,
            DirectionMode::Into(Language::Fr),
            DirectionMode::from_choices(Some(Language::En), Some(Language::Ko)),
        ] {
            assert!(reject_unsupported_target(mode).is_ok());
        }
    }

    /// 既定の保存先は方向に応じた言語コードを付けること
    #[test]
    fn default_output_path_appends_language() {
        let input = Path::new(r"C:\docs\spec.pdf");
        assert_eq!(
            default_output_path(input, TranslationDirection::EnJa),
            PathBuf::from(r"C:\docs\spec.ja.pdf")
        );
        assert_eq!(
            default_output_path(input, TranslationDirection::JaEn),
            PathBuf::from(r"C:\docs\spec.en.pdf")
        );
    }

    /// 並べた PDF の名前は訳したページの名前に印を足すこと
    #[test]
    fn side_by_side_path_adds_tag() {
        assert_eq!(
            side_by_side_path(Path::new(r"C:\docs\spec.ja.pdf")),
            PathBuf::from(r"C:\docs\spec.ja.side-by-side.pdf")
        );
        let input = Path::new(r"C:\docs\spec.pdf");
        assert_eq!(
            suggested_output_path(input, TranslationDirection::EnJa, FileLayout::Both),
            PathBuf::from(r"C:\docs\spec.ja.pdf")
        );
        assert_eq!(
            suggested_output_path(input, TranslationDirection::JaEn, FileLayout::SideBySide),
            PathBuf::from(r"C:\docs\spec.en.side-by-side.pdf")
        );
    }

    /// 元のファイルの隣では出力形式ごとのファイルだけを作り、番号をそろえること
    #[test]
    fn resolve_outputs_beside_input_keeps_numbers_aligned() {
        let guard = TempDir::new("pdf-resolve");
        let input = guard.path().join("spec.pdf");
        let beside = OutputDestination::BesideInput;
        let direction = TranslationDirection::EnJa;

        let paths = resolve_outputs(&beside, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("spec.ja.pdf")));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("spec.ja.side-by-side.pdf"))
        );

        // 並べた PDF だけが既にあれば、訳したページも同じ番号へ送る
        fs::write(guard.path().join("spec.ja.side-by-side.pdf"), b"x").expect("write");
        let paths = resolve_outputs(&beside, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("spec.ja (2).pdf")));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("spec.ja (2).side-by-side.pdf"))
        );

        // 訳したページだけの形式は、並べた PDF の有無を見ない
        let paths = resolve_outputs(&beside, FileLayout::Translated, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("spec.ja.pdf")));
        assert_eq!(paths.side_by_side, None);

        let paths = resolve_outputs(&beside, FileLayout::SideBySide, &input, direction);
        assert_eq!(paths.translated, None);
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("spec.ja (2).side-by-side.pdf"))
        );
    }

    /// フォルダ指定では既定のファイル名をそのフォルダへ置き、同名があれば番号をそろえること
    #[test]
    fn resolve_outputs_into_directory() {
        let guard = TempDir::new("pdf-resolve-dir");
        let source = TempDir::new("pdf-resolve-dir-src");
        let input = source.path().join("spec.pdf");
        let destination = OutputDestination::Directory(guard.path().to_path_buf());
        let direction = TranslationDirection::EnJa;

        // 入力のフォルダではなく、指定したフォルダへ置く
        let paths = resolve_outputs(&destination, FileLayout::Both, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("spec.ja.pdf")));
        assert_eq!(
            paths.side_by_side,
            Some(guard.path().join("spec.ja.side-by-side.pdf"))
        );

        // 同名があれば番号を上げて、上書きしない
        fs::write(guard.path().join("spec.ja.pdf"), b"x").expect("write");
        let paths = resolve_outputs(&destination, FileLayout::Translated, &input, direction);
        assert_eq!(paths.translated, Some(guard.path().join("spec.ja (2).pdf")));
        assert_eq!(paths.side_by_side, None);
    }

    /// 拡張子で PDF を見分けること
    #[test]
    fn is_pdf_checks_extension() {
        assert!(is_pdf(Path::new("a.pdf")));
        assert!(is_pdf(Path::new("a.PDF")));
        assert!(!is_pdf(Path::new("a.txt")));
        assert!(!is_pdf(Path::new("pdf")));
    }

    /// 進み具合を段階ごとの配分で百分率にすること
    #[test]
    fn progress_percent_spans_stages() {
        assert_eq!(PdfProgress::Reading { page: 0, pages: 4 }.percent(), 0);
        assert_eq!(PdfProgress::Reading { page: 4, pages: 4 }.percent(), 10);
        assert_eq!(
            PdfProgress::Translating {
                done: 50,
                total: 100
            }
            .percent(),
            45
        );
        assert_eq!(PdfProgress::Writing { page: 2, pages: 2 }.percent(), 90);
        assert_eq!(PdfProgress::Combining { page: 1, pages: 2 }.percent(), 95);
        assert_eq!(PdfProgress::Combining { page: 2, pages: 2 }.percent(), 100);
        assert_eq!(PdfProgress::Translating { done: 0, total: 0 }.percent(), 10);
    }
}
