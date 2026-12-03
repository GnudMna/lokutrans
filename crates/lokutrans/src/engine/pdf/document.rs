//! `pdfium.dll` を使った PDF の読み取りと書き換え
//!
//! テキストオブジェクトを `TextRun` として取り出し、訳したブロックのオブジェクトを消して訳文を置く
//! 塗り・線の色は書き換え前に明示し直す (ICC などの色空間がページ再生成で黒になるのを防ぐ)

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pdfium_render::prelude::{
    PdfBookmark, PdfColor, PdfDocument, PdfFontToken, PdfFontWeight, PdfPage,
    PdfPageContentRegenerationStrategy, PdfPageObjectCommon, PdfPageObjectsCommon,
    PdfPagePaperSize, PdfPoints, Pdfium, PdfiumError, PdfiumInternalError,
};

use super::compose::{Measures, Placement};
use super::extract::{Glyph, Rect, Rgb, TextRun, split_glyphs};
use super::font::Metrics;
use super::outline::{self, OutlineItem};
use super::typeset::Measure;
use crate::error::PdfError;

// ======================================================================
// 定数
// ======================================================================

/// 同梱する `PDFium` のファイル名
pub const PDFIUM_DLL: &str = "pdfium.dll";
/// 開発時に `pdfium.dll` の場所を上書きする環境変数 (デバッグビルドのみ)
#[cfg(debug_assertions)]
const PDFIUM_ENV: &str = "LOKUTRANS_PDFIUM";

/// 並べたページの区切り線の濃さ (0 から 255 の灰色)
const DIVIDER_GRAY: u8 = 128;
/// 並べたページの区切り線の太さ (pt)
const DIVIDER_WIDTH: f32 = 0.75;

/// しおりを読む階層の深さの上限 (壊れた PDF の循環で止まらなくする)
const OUTLINE_MAX_DEPTH: usize = 16;
/// しおりを読む項目数の上限
const OUTLINE_MAX_ITEMS: usize = 100_000;

/// 左右に並べるとき 1 回に処理するページ数
const SIDE_BY_SIDE_CHUNK: i32 = 50;

/// 一度だけ結び付ける `PDFium`
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();

// ======================================================================
// ライブラリ
// ======================================================================

/// 使う `pdfium.dll` の場所を返す
///
/// 実行ファイルと同じフォルダを見る。デバッグビルドでは環境変数 `LOKUTRANS_PDFIUM` で上書きできる
///
/// # Returns
/// * `PathBuf` - `pdfium.dll` のパス
#[must_use]
pub fn library_path() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os(PDFIUM_ENV) {
        return PathBuf::from(path);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default()
        .join(PDFIUM_DLL)
}

/// `PDFium` へ結び付ける (初回のみ読み込む)
///
/// # Returns
/// * `Result<&'static Pdfium, PdfError>` - 結び付けた `PDFium`
///
/// # Errors
/// `pdfium.dll` が無い、または読み込めない場合
pub(crate) fn pdfium() -> Result<&'static Pdfium, PdfError> {
    if let Some(pdfium) = PDFIUM.get() {
        return Ok(pdfium);
    }
    let path = library_path();
    if !path.is_file() {
        return Err(PdfError::LibraryMissing { path });
    }
    let bindings =
        Pdfium::bind_to_library(&path).map_err(|error| PdfError::LibraryLoad(error.to_string()))?;
    Ok(PDFIUM.get_or_init(|| Pdfium::new(bindings)))
}

/// バイト列から PDF を読み込む
///
/// バイト列は文書より長く生きている必要がある (借用するので複製しない)
///
/// # Arguments
/// * `pdfium` - 結び付けた `PDFium`
/// * `bytes` - PDF の内容
///
/// # Returns
/// * `Result<PdfDocument<'a>, PdfError>` - 読み込んだ文書
///
/// # Errors
/// 壊れている、またはパスワード付きの場合
pub(crate) fn load<'a>(pdfium: &'a Pdfium, bytes: &'a [u8]) -> Result<PdfDocument<'a>, PdfError> {
    pdfium
        .load_pdf_from_byte_slice(bytes, None)
        .map_err(|error| match error {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                PdfError::Encrypted
            }
            other => PdfError::Open(other.to_string()),
        })
}

// ======================================================================
// 読み取り
// ======================================================================

/// ページの見えるテキストオブジェクトを `TextRun` として取り出す
///
/// フォーム `XObject` の中の文字と、描画されない文字 (OCR の透明テキストなど) は対象外
///
/// # Arguments
/// * `page` - ページ
///
/// # Returns
/// * `Result<Vec<TextRun>, PdfError>` - コンテンツ順のテキスト片
///
/// # Errors
/// テキストの取得に失敗した場合
pub(crate) fn text_runs(page: &PdfPage<'_>) -> Result<Vec<TextRun>, PdfError> {
    let text_page = page
        .text()
        .map_err(|error| PdfError::Open(error.to_string()))?;
    let mut runs = Vec::new();
    for (object_index, object) in page.objects().iter().enumerate() {
        let Some(text_object) = object.as_text_object() else {
            continue;
        };
        if !text_object.is_visible() {
            continue;
        }
        let size = text_object.scaled_font_size().value;
        let font = text_object.font();
        let bold = font.weight().is_ok_and(weight_is_bold)
            || font.is_bold_reenforced()
            || font.name().contains("Bold");
        let glyphs: Vec<Glyph> = text_page
            .chars_for_object(text_object)
            .map_or_default(|chars| {
                chars
                    .iter()
                    .filter_map(|ch| {
                        let bounds = ch.loose_bounds().ok()?;
                        Some(Glyph {
                            ch: ch.unicode_char()?,
                            rect: Rect {
                                left: bounds.left().value,
                                bottom: bounds.bottom().value,
                                right: bounds.right().value,
                                top: bounds.top().value,
                            },
                        })
                    })
                    .collect()
            });
        let color = text_object.fill_color().map_or(Rgb::BLACK, |color| Rgb {
            r: color.red(),
            g: color.green(),
            b: color.blue(),
        });
        for (text, rect) in split_glyphs(&glyphs, size) {
            runs.push(TextRun {
                text,
                rect,
                size,
                bold,
                color,
                object: object_index,
            });
        }
    }
    Ok(runs)
}

fn weight_is_bold(weight: PdfFontWeight) -> bool {
    match weight {
        PdfFontWeight::Weight700Bold | PdfFontWeight::Weight800 | PdfFontWeight::Weight900 => true,
        PdfFontWeight::Custom(value) => value >= 700,
        _ => false,
    }
}

// ======================================================================
// 書き換え
// ======================================================================

/// 文書に埋め込んだ訳文の書体
#[derive(Debug, Clone)]
pub(crate) struct EmbeddedFonts {
    /// 標準の書体 (`Metrics::runs` の書体の番号で引く)
    pub regular: Vec<PdfFontToken>,
    /// 太字の書体 (`Metrics::runs` の書体の番号で引く)
    pub bold: Vec<PdfFontToken>,
}

/// サブセット化したフォントを文書へ埋め込む
///
/// # Arguments
/// * `document` - 文書
/// * `regular` - 標準の書体ごとのフォント
/// * `bold` - 太字の書体ごとのフォント
///
/// # Returns
/// * `Result<EmbeddedFonts, PdfError>` - 文字列を置くときに使う書体
///
/// # Errors
/// `PDFium` がフォントを読めない場合
pub(crate) fn embed_fonts(
    document: &mut PdfDocument<'_>,
    regular: &[Vec<u8>],
    bold: &[Vec<u8>],
) -> Result<EmbeddedFonts, PdfError> {
    let fonts = document.fonts_mut();
    let mut load = |faces: &[Vec<u8>]| {
        faces
            .iter()
            .map(|data| {
                fonts
                    .load_true_type_from_bytes(data, true)
                    .map_err(|error| PdfError::Font(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(EmbeddedFonts {
        regular: load(regular)?,
        bold: load(bold)?,
    })
}

/// ページのオブジェクトを消して訳文を置き、コンテンツを作り直す
///
/// # Arguments
/// * `page` - ページ
/// * `remove` - 消すオブジェクト番号 (読み取り時の番号)
/// * `placements` - 置く文字列
/// * `fonts` - 埋め込んだ書体
/// * `measures` - 書体ごとの文字幅と、文字ごとの書体
///
/// # Errors
/// オブジェクトの削除・追加またはコンテンツの再生成に失敗した場合
/// 文字列の run に対応する埋め込み書体が無い場合は `PdfError::Font`
pub(crate) fn rewrite_page(
    page: &mut PdfPage<'_>,
    remove: &[usize],
    placements: &[Placement],
    fonts: &EmbeddedFonts,
    measures: &Measures<'_, Metrics>,
) -> Result<(), PdfError> {
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    pin_colors(page);

    let mut remove = remove.to_vec();
    remove.sort_unstable();
    remove.dedup();
    for index in remove.into_iter().rev() {
        page.objects_mut()
            .remove_object_at_index(index)
            .map_err(|error| PdfError::Edit(error.to_string()))?;
    }

    for placement in placements {
        let (tokens, metrics) = if placement.bold {
            (&fonts.bold, measures.bold)
        } else {
            (&fonts.regular, measures.regular)
        };
        // グリフを持つ書体ごとに文字列を分け、前の部分の幅だけずらして並べる
        let mut x = placement.x;
        for (face, text) in metrics.runs(&placement.text) {
            let font = font_for_run(tokens, face)?;
            let mut object = page
                .objects_mut()
                .create_text_object(
                    PdfPoints::new(x),
                    PdfPoints::new(placement.y),
                    text,
                    font,
                    PdfPoints::new(placement.size),
                )
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            object
                .set_fill_color(PdfColor::new(
                    placement.color.r,
                    placement.color.g,
                    placement.color.b,
                    255,
                ))
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            x += metrics.width(text, placement.size);
        }
    }

    page.regenerate_content()
        .map_err(|error| PdfError::Edit(error.to_string()))
}

/// 書体の番号に対応する埋め込み書体を返す
///
/// run を捨てると訳文の一部が黙って消えるため、見つからない場合はエラーにする
///
/// # Arguments
/// * `tokens` - 埋め込んだ書体
/// * `face` - 書体の番号
///
/// # Returns
/// * `Result<PdfFontToken, PdfError>` - 文字列を置くときに使う書体
///
/// # Errors
/// 番号に対応する書体が無い場合は `PdfError::Font`
fn font_for_run(tokens: &[PdfFontToken], face: usize) -> Result<PdfFontToken, PdfError> {
    tokens.get(face).copied().ok_or_else(|| {
        PdfError::Font(format!(
            "書体の番号 {face} に対応する埋め込み書体がありません"
        ))
    })
}

/// 全オブジェクトの塗り・線の色を RGB で明示し直す
///
/// `PDFium` はページを作り直すとき、ICC や特色などの色空間の色を落として黒にすることがある
/// 色を取得できないオブジェクト (画像など) はそのまま
fn pin_colors(page: &PdfPage<'_>) {
    for mut object in page.objects().iter() {
        if let Ok(color) = object.fill_color()
            && let Err(error) = object.set_fill_color(color)
        {
            log::warn!("塗り色を固定できません: {error}");
        }
        if let Ok(color) = object.stroke_color()
            && let Err(error) = object.set_stroke_color(color)
        {
            log::warn!("線の色を固定できません: {error}");
        }
    }
}

/// 原文と訳文のページを左右に並べた文書をバイト列として書き出す
///
/// ページを `SIDE_BY_SIDE_CHUNK` ページずつの塊に分け、塊ごとに次の順で並べて出力へ足す
/// 1. 原文・訳文のページを 1 回ずつまとめて取り込み、原文と訳文が交互に並ぶ文書を作る
/// 2. 訳文ページの左端へ区切り線を引き、2 ページを 1 枚へ並べ直す
///
/// 1 枚の大きさは 1 ページ目の幅の 2 倍と高さで、ページごとに縮小して収める
/// ページを 1 枚ずつ取り込むとフォントなどの共有資源がページ数だけ複製されて出力が膨らみ、
/// 全ページを 1 つの文書に入れるとページの再生成が文書の大きさに比例して遅くなるため、塊で処理する
///
/// # Arguments
/// * `pdfium` - 結び付けた `PDFium`
/// * `original` - 書き換える前の文書
/// * `translated` - 訳文を置いた文書
/// * `on_page` - 並べ終えたページ数と全ページ数を受け取る関数
///
/// # Returns
/// * `Result<Vec<u8>, PdfError>` - 並べた PDF のバイト列
///
/// # Errors
/// ページの複製・並べ直し・書き出しに失敗した場合
pub(crate) fn side_by_side_bytes(
    pdfium: &'static Pdfium,
    original: &PdfDocument<'_>,
    translated: &PdfDocument<'_>,
    mut on_page: impl FnMut(usize, usize),
) -> Result<Vec<u8>, PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let count = original.pages().len();
    let total = usize::try_from(count).unwrap_or(0);
    let first = original.pages().first().map_err(edit_error)?;
    let size = PdfPagePaperSize::Custom(PdfPoints::new(first.width().value * 2.0), first.height());

    let mut output = pdfium.create_new_pdf().map_err(edit_error)?;
    let mut start = 0;
    while start < count {
        let len = (count - start).min(SIDE_BY_SIDE_CHUNK);
        side_by_side_chunk(
            pdfium,
            original,
            translated,
            start..start + len,
            size,
            &mut output,
        )?;
        start += len;
        on_page(usize::try_from(start).unwrap_or(0), total);
    }
    let bytes = save_bytes(&output).map_err(PdfError::Edit)?;
    // しおりが付かなくても並べた PDF は使えるので、付け直しの失敗は翻訳の失敗にしない
    match outline::attach(&bytes, &read_outline(original)) {
        Ok(with_outline) => Ok(with_outline),
        Err(detail) => {
            log::warn!("並べた PDF へしおりを付け直せませんでした: {detail}");
            Ok(bytes)
        }
    }
}

/// 文書のしおりを読み取る
///
/// # Arguments
/// * `document` - 文書
///
/// # Returns
/// * `Vec<OutlineItem>` - 最上位の項目 (しおりが無ければ空)
fn read_outline(document: &PdfDocument<'_>) -> Vec<OutlineItem> {
    let mut budget = OUTLINE_MAX_ITEMS;
    read_outline_level(document.bookmarks().root(), 0, &mut budget)
}

/// 同じ階層のしおりを順にたどり、下の階層も読む
fn read_outline_level(
    first: Option<PdfBookmark<'_>>,
    depth: usize,
    budget: &mut usize,
) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut current = first;
    while let Some(bookmark) = current {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let children = if depth + 1 < OUTLINE_MAX_DEPTH {
            read_outline_level(bookmark.first_child(), depth + 1, budget)
        } else {
            Vec::new()
        };
        items.push(OutlineItem {
            title: bookmark.title().unwrap_or_default(),
            page: bookmark
                .destination()
                .and_then(|destination| destination.page_index().ok())
                .and_then(|index| usize::try_from(index).ok()),
            children,
        });
        current = bookmark.next_sibling();
    }
    items
}

/// 連続するページを左右に並べて、出力の文書の末尾へ足す
///
/// # Arguments
/// * `pdfium` - 結び付けた `PDFium`
/// * `original` - 書き換える前の文書
/// * `translated` - 訳文を置いた文書
/// * `pages` - 並べるページ (0 始まり)
/// * `size` - 並べた 1 枚の大きさ
/// * `output` - 並べたページを足す文書
///
/// # Errors
/// ページの複製・並べ直しに失敗した場合
fn side_by_side_chunk(
    pdfium: &'static Pdfium,
    original: &PdfDocument<'_>,
    translated: &PdfDocument<'_>,
    pages: Range<i32>,
    size: PdfPagePaperSize,
    output: &mut PdfDocument<'_>,
) -> Result<(), PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let len = pages.end - pages.start;
    // ページ番号は 1 始まり
    let range = format!("{}-{}", pages.start + 1, pages.end);

    // 原文のページの後ろへ訳文のページを続けた文書 (共有資源は 1 組にまとまる)
    let mut stacked = pdfium.create_new_pdf().map_err(edit_error)?;
    stacked
        .pages_mut()
        .copy_pages_from_document(original, &range, 0)
        .map_err(edit_error)?;
    stacked
        .pages_mut()
        .copy_pages_from_document(translated, &range, len)
        .map_err(edit_error)?;

    // 原文 1・訳文 1・原文 2・訳文 2 … の順に取り込み直す
    let order = (1..=len)
        .flat_map(|page| [page, len + page])
        .map(|page| page.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let mut pairs = pdfium.create_new_pdf().map_err(edit_error)?;
    pairs
        .pages_mut()
        .copy_pages_from_document(&stacked, &order, 0)
        .map_err(edit_error)?;

    for index in 0..len {
        draw_divider(&mut pairs.pages().get(index * 2 + 1).map_err(edit_error)?)?;
    }
    let sheets = pairs
        .pages()
        .tile_into_new_document(1, 2, size)
        .map_err(edit_error)?;
    output
        .pages_mut()
        .copy_pages_from_document(&sheets, &format!("1-{len}"), pages.start)
        .map_err(edit_error)
}

/// 訳文ページの左端に、原文と訳文を分ける縦線を引く
///
/// ページの外へはみ出す半分は並べたときに切れるため、線の太さは 2 倍で引く
fn draw_divider(page: &mut PdfPage<'_>) -> Result<(), PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let height = page.height();
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    page.objects_mut()
        .create_path_object_line(
            PdfPoints::ZERO,
            PdfPoints::ZERO,
            PdfPoints::ZERO,
            height,
            PdfColor::new(DIVIDER_GRAY, DIVIDER_GRAY, DIVIDER_GRAY, 255),
            PdfPoints::new(DIVIDER_WIDTH * 2.0),
        )
        .map_err(edit_error)?;
    page.regenerate_content().map_err(edit_error)
}

/// 文書をバイト列として書き出す
///
/// # Arguments
/// * `document` - 文書
///
/// # Returns
/// * `Result<Vec<u8>, String>` - PDF のバイト列
///
/// # Errors
/// 書き出しに失敗した場合は詳細
pub(crate) fn save_bytes(document: &PdfDocument<'_>) -> Result<Vec<u8>, String> {
    document.save_to_bytes().map_err(|error| error.to_string())
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 対応する書体が無い番号はエラーにし、文字を黙って捨てないこと
    #[test]
    fn font_for_run_rejects_missing_face() {
        let result = font_for_run(&[], 0);
        assert!(matches!(result, Err(PdfError::Font(_))));
    }
}
