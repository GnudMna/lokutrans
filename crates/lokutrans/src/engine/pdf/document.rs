//! `pdfium.dll` を使った PDF の読み取りと書き換え
//!
//! テキストオブジェクトを `TextRun` として取り出し、訳したブロックのオブジェクトを消して訳文を置く
//! 塗り・線の色は書き換え前に明示し直す (ICC などの色空間がページ再生成で黒になるのを防ぐ)

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pdfium_render::prelude::{
    PdfBookmark, PdfColor, PdfDocument, PdfFontToken, PdfFontWeight, PdfMatrix, PdfPage,
    PdfPageContentRegenerationStrategy, PdfPageObjectCommon, PdfPageObjectsCommon,
    PdfPagePaperSize, PdfPageRenderRotation, PdfPageText, PdfPageTextObject,
    PdfPageXObjectFormObject, PdfPoints, PdfRect, Pdfium, PdfiumError, PdfiumInternalError,
};

use super::compose::{Measures, Placement};
use super::extract::{Glyph, Rect, Rgb, TextRun, split_glyphs};
use super::font::Metrics;
use super::forms::{FormText, FormUse, Matrix, concat};
use super::orient::{Orientation, PageBox, height_scale};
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

/// `PDFium` が行をまたぐハイフンの代わりに返す制御文字
const LINE_END_HYPHEN: char = '\u{2}';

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

/// ページの表示範囲をページ座標で返す
///
/// `width` と `height` は `/Rotate` を反映した値のため、座標の計算には使わない
///
/// # Errors
/// 範囲を取得できない場合
pub(crate) fn page_box(page: &PdfPage<'_>) -> Result<PageBox, PdfError> {
    let bounds = page
        .boundaries()
        .bounding()
        .map_err(|error| PdfError::Open(error.to_string()))?
        .bounds;
    Ok(PageBox(Rect {
        left: bounds.left().value,
        bottom: bounds.bottom().value,
        right: bounds.right().value,
        top: bounds.top().value,
    }))
}

/// ページから読み取った文字
pub(crate) struct PageRuns {
    /// コンテンツ順のテキスト片
    pub runs: Vec<TextRun>,
    /// ページ直下のオブジェクト数。`TextRun::object` がこれ以上ならフォームの中の文字
    pub page_objects: usize,
    /// フォームの中の文字の場所 (`TextRun::object - page_objects` で引く)
    pub form_texts: Vec<FormText>,
}

/// ページにフォーム `XObject` があるか
pub(crate) fn has_forms(page: &PdfPage<'_>) -> bool {
    page.objects()
        .iter()
        .any(|object| object.as_x_object_form_object().is_some())
}

/// ページの見えるテキストオブジェクトを `TextRun` として取り出す
///
/// 描画されない文字 (OCR の透明テキストなど)、斜めや裏返しの文字は対象外
/// フォーム `XObject` の中の文字は、`forms` と子オブジェクトの数が一致するフォームだけを対象にする
/// 矩形は文字の向きが正立する座標系で返す
///
/// # Arguments
/// * `page` - ページ
/// * `forms` - ページから呼ぶフォーム (`FormDocument::scan`)
///
/// # Returns
/// * `Result<PageRuns, PdfError>` - 読み取った文字
///
/// # Errors
/// テキストの取得に失敗した場合
pub(crate) fn text_runs(page: &PdfPage<'_>, forms: &[FormUse]) -> Result<PageRuns, PdfError> {
    let text_page = page
        .text()
        .map_err(|error| PdfError::Open(error.to_string()))?;
    let page_objects = page.objects().len();
    let mut reader = Reader {
        text_page: &text_page,
        page_box: page_box(page)?,
        out: PageRuns {
            runs: Vec::new(),
            page_objects,
            form_texts: Vec::new(),
        },
    };
    let form_count = page
        .objects()
        .iter()
        .filter(|object| object.as_x_object_form_object().is_some())
        .count();
    let mut next_form = 0;
    for (object_index, object) in page.objects().iter().enumerate() {
        if let Some(form) = object.as_x_object_form_object() {
            if form_count == forms.len() {
                reader.read_form(form, &forms[next_form], IDENTITY, &mut vec![next_form])?;
            }
            next_form += 1;
        } else if let Some(text_object) = object.as_text_object() {
            reader.read_text(text_object, IDENTITY, None, object_index);
        }
    }
    Ok(reader.out)
}

fn to_matrix(matrix: PdfMatrix) -> Matrix {
    [
        matrix.a(),
        matrix.b(),
        matrix.c(),
        matrix.d(),
        matrix.e(),
        matrix.f(),
    ]
}

/// 単位行列
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// 読み取りの途中の状態
struct Reader<'a, 'b> {
    text_page: &'b PdfPageText<'a>,
    page_box: PageBox,
    out: PageRuns,
}

impl Reader<'_, '_> {
    /// フォームの中の文字を読み取る
    ///
    /// # Arguments
    /// * `form` - フォーム
    /// * `usage` - 内容を解析した結果
    /// * `parent` - フォームを置く座標系からページ座標への行列
    /// * `path` - ページからこのフォームまでの呼び出しの番号
    fn read_form(
        &mut self,
        form: &PdfPageXObjectFormObject<'_>,
        usage: &FormUse,
        parent: Matrix,
        path: &mut Vec<usize>,
    ) -> Result<(), PdfError> {
        let open_error = |error: PdfiumError| PdfError::Open(error.to_string());
        let children = (0..form.len())
            .map(|index| form.get(index))
            .collect::<Result<Vec<_>, _>>()
            .map_err(open_error)?;
        let texts = children
            .iter()
            .filter(|child| child.as_text_object().is_some())
            .count();
        let forms = children
            .iter()
            .filter(|child| child.as_x_object_form_object().is_some())
            .count();
        if !usage.matches(texts, forms) {
            log::warn!("フォームの内容を対応付けられないため訳しません");
            return Ok(());
        }
        let matrix = form.matrix().map_err(open_error)?;
        let matrix = concat(to_matrix(matrix), parent);
        let (mut next_text, mut next_form) = (0, 0);
        for child in &children {
            if let Some(inner) = child.as_x_object_form_object() {
                path.push(next_form);
                self.read_form(inner, &usage.forms[next_form], matrix, path)?;
                path.pop();
                next_form += 1;
            } else if let Some(text_object) = child.as_text_object() {
                let id = self.out.page_objects + self.out.form_texts.len();
                self.out.form_texts.push(FormText {
                    path: path.clone(),
                    text: next_text,
                });
                self.read_text(text_object, matrix, Some(usage.clip), id);
                next_text += 1;
            }
        }
        Ok(())
    }

    /// テキストオブジェクト 1 つを読み取る
    ///
    /// # Arguments
    /// * `text_object` - テキストオブジェクト
    /// * `parent` - オブジェクトの座標系からページ座標への行列
    /// * `clip` - 見える範囲 (ページ座標)。外にある文字は読まない
    /// * `id` - `TextRun::object` に入れる番号
    fn read_text(
        &mut self,
        text_object: &PdfPageTextObject<'_>,
        parent: Matrix,
        clip: Option<Rect>,
        id: usize,
    ) {
        if !text_object.is_visible() {
            return;
        }
        let Ok(matrix) = text_object.matrix() else {
            return;
        };
        let placed = concat(to_matrix(matrix), parent);
        let axes = [placed[0], placed[1], placed[2], placed[3]];
        let Some(orientation) = Orientation::from_matrix(axes) else {
            return;
        };
        let frame = self.page_box.frame(orientation);
        // `scaled_font_size` は行列の `d` だけを見るため、回転した文字で 0 以下になる
        let size = text_object.unscaled_font_size().value * height_scale(axes);
        let font = text_object.font();
        let bold = font.weight().is_ok_and(weight_is_bold)
            || font.is_bold_reenforced()
            || font.name().contains("Bold");
        let glyphs: Vec<Glyph> =
            self.text_page
                .chars_for_object(text_object)
                .map_or_default(|chars| {
                    chars
                        .iter()
                        .filter_map(|ch| {
                            let bounds = ch.loose_bounds().ok()?;
                            let rect = Rect {
                                left: bounds.left().value,
                                bottom: bounds.bottom().value,
                                right: bounds.right().value,
                                top: bounds.top().value,
                            };
                            let x = f32::midpoint(rect.left, rect.right);
                            let y = f32::midpoint(rect.bottom, rect.top);
                            let hidden = clip.is_some_and(|clip| {
                                x < clip.left || x > clip.right || y < clip.bottom || y > clip.top
                            });
                            if hidden {
                                return None;
                            }
                            Some(Glyph {
                                ch: restore_hyphen(ch.unicode_char()?),
                                rect: frame.rect_from_page(rect),
                            })
                        })
                        .collect()
                });
        let color = text_object.fill_color().map_or(Rgb::BLACK, |color| Rgb {
            r: color.red(),
            g: color.green(),
            b: color.blue(),
        });
        for piece in split_glyphs(&glyphs, size) {
            self.out.runs.push(TextRun {
                text: piece.text,
                rect: piece.rect,
                size,
                bold,
                color,
                object: id,
                orientation,
                glyphs: piece.glyphs,
            });
        }
    }
}

/// 行末のハイフンを `-` に戻す (行をつなぐ処理は `-` を手掛かりにする)
fn restore_hyphen(ch: char) -> char {
    if ch == LINE_END_HYPHEN { '-' } else { ch }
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
    // 足すだけのページは元の内容を作り直さないので、色の固定は要らない
    if !remove.is_empty() {
        pin_colors(page);
    }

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
        let (cos, sin) = placement.orientation.direction();
        let (mut x, mut y) = (placement.x, placement.y);
        for (face, text) in metrics.runs(&placement.text) {
            let font = font_for_run(tokens, face)?;
            let mut object = page
                .objects_mut()
                .create_text_object(
                    PdfPoints::ZERO,
                    PdfPoints::ZERO,
                    text,
                    font,
                    PdfPoints::new(placement.size),
                )
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            // 原点に作った文字列を向きに合わせて回し、置く位置へ移す
            object
                .transform(cos, sin, -sin, cos, x, y)
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            object
                .set_fill_color(PdfColor::new(
                    placement.color.r,
                    placement.color.g,
                    placement.color.b,
                    255,
                ))
                .map_err(|error| PdfError::Edit(error.to_string()))?;
            let advance = metrics.width(text, placement.size);
            x += advance * cos;
            y += advance * sin;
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
/// 1 枚の大きさは原文ページの幅の 2 倍と高さで、ページの大きさは変えない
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
    let mut output = pdfium.create_new_pdf().map_err(edit_error)?;
    let mut start = 0;
    while start < count {
        let len = (count - start).min(SIDE_BY_SIDE_CHUNK);
        side_by_side_chunk(
            pdfium,
            original,
            translated,
            start..start + len,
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
/// * `output` - 並べたページを足す文書
///
/// # Errors
/// ページの複製・並べ直しに失敗した場合
fn side_by_side_chunk(
    pdfium: &'static Pdfium,
    original: &PdfDocument<'_>,
    translated: &PdfDocument<'_>,
    pages: Range<i32>,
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

    // 並べ直しは用紙の大きさが全ページ共通で、合わないページは拡大・縮小される
    // 塊の最大の大きさまで各ページに余白を足して等倍で並べ、用紙を元の 2 ページ分に切り出す
    let mut sizes = Vec::new();
    let mut cell = (0.0_f32, 0.0_f32);
    for index in 0..len {
        let page = pairs.pages().get(index * 2).map_err(edit_error)?;
        let size = (page.width().value, page.height().value);
        cell = (cell.0.max(size.0), cell.1.max(size.1));
        sizes.push(size);
    }
    for (index, &(width, height)) in (0..len).zip(&sizes) {
        let spare = cell.0 - width;
        let top = cell.1 - height;
        // 2 ページが用紙の中央で接するように、原文は左へ、訳文は右へ余白を足す
        for (offset, left, right) in [(0, spare, 0.0), (1, 0.0, spare)] {
            let mut page = pairs.pages().get(index * 2 + offset).map_err(edit_error)?;
            let margin = Margin { left, right, top };
            pad_page(&mut page, margin)?;
        }
    }

    let size = PdfPagePaperSize::Custom(PdfPoints::new(cell.0 * 2.0), PdfPoints::new(cell.1));
    let sheets = pairs
        .pages()
        .tile_into_new_document(1, 2, size)
        .map_err(edit_error)?;
    for (index, &(width, height)) in (0..len).zip(&sizes) {
        let mut sheet = sheets.pages().get(index).map_err(edit_error)?;
        draw_divider(&mut sheet, cell.0, height)?;
        let area = Rect {
            left: cell.0 - width,
            bottom: 0.0,
            right: cell.0 + width,
            top: height,
        };
        set_page_box(&mut sheet, area)?;
    }
    output
        .pages_mut()
        .copy_pages_from_document(&sheets, &format!("1-{len}"), pages.start)
        .map_err(edit_error)
}

/// 表示上の向きで足す余白 (pt)
#[derive(Debug, Clone, Copy)]
struct Margin {
    left: f32,
    right: f32,
    top: f32,
}

/// ページの表示範囲を広げて余白を足す
fn pad_page(page: &mut PdfPage<'_>, margin: Margin) -> Result<(), PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let PageBox(area) = page_box(page)?;
    let rotation = page.rotation().map_err(edit_error)?;
    set_page_box(page, padded(area, rotation, margin))
}

/// 回転を考慮して、表示上の余白の分だけ回転前の矩形を広げる
fn padded(area: Rect, rotation: PdfPageRenderRotation, margin: Margin) -> Rect {
    let Margin { left, right, top } = margin;
    // 回転前の左・下・右・上へ足す量 (回転は時計回り)
    let [to_left, to_bottom, to_right, to_top] = match rotation {
        PdfPageRenderRotation::None => [left, 0.0, right, top],
        PdfPageRenderRotation::Degrees90 => [top, left, 0.0, right],
        PdfPageRenderRotation::Degrees180 => [right, top, left, 0.0],
        PdfPageRenderRotation::Degrees270 => [0.0, right, top, left],
    };
    Rect {
        left: area.left - to_left,
        bottom: area.bottom - to_bottom,
        right: area.right + to_right,
        top: area.top + to_top,
    }
}

/// ページの `MediaBox` と `CropBox` を同じ矩形にする
fn set_page_box(page: &mut PdfPage<'_>, area: Rect) -> Result<(), PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let rect = PdfRect::new_from_values(area.bottom, area.left, area.top, area.right);
    let boundaries = page.boundaries_mut();
    boundaries.set_media(rect).map_err(edit_error)?;
    boundaries.set_crop(rect).map_err(edit_error)
}

/// 並べた用紙の中央の右側に、原文と訳文を分ける縦線を引く
///
/// # Arguments
/// * `sheet` - 並べた用紙
/// * `center` - 原文と訳文の境目の x 座標
/// * `height` - 線の長さ
///
/// # Errors
/// 線の追加またはコンテンツの再生成に失敗した場合
fn draw_divider(sheet: &mut PdfPage<'_>, center: f32, height: f32) -> Result<(), PdfError> {
    let edit_error = |error: PdfiumError| PdfError::Edit(error.to_string());
    let x = PdfPoints::new(center + DIVIDER_WIDTH / 2.0);
    sheet.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    sheet
        .objects_mut()
        .create_path_object_line(
            x,
            PdfPoints::ZERO,
            x,
            PdfPoints::new(height),
            PdfColor::new(DIVIDER_GRAY, DIVIDER_GRAY, DIVIDER_GRAY, 255),
            PdfPoints::new(DIVIDER_WIDTH),
        )
        .map_err(edit_error)?;
    sheet.regenerate_content().map_err(edit_error)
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

    /// 行末のハイフンを表す制御文字だけを `-` に戻すこと
    #[test]
    fn restore_hyphen_replaces_only_line_end_marker() {
        assert_eq!(restore_hyphen('\u{2}'), '-');
        assert_eq!(restore_hyphen('a'), 'a');
    }

    /// 対応する書体が無い番号はエラーにし、文字を黙って捨てないこと
    #[test]
    fn font_for_run_rejects_missing_face() {
        let result = font_for_run(&[], 0);
        assert!(matches!(result, Err(PdfError::Font(_))));
    }

    /// 余白は回転後の見た目の向きに足すこと
    #[test]
    fn padded_follows_page_rotation() {
        let area = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 100.0,
            top: 200.0,
        };
        let margin = Margin {
            left: 1.0,
            right: 2.0,
            top: 3.0,
        };
        // 回転ごとの期待値は左・下・右・上の順
        for (rotation, expected) in [
            (PdfPageRenderRotation::None, [-1.0, 0.0, 102.0, 203.0]),
            (PdfPageRenderRotation::Degrees90, [-3.0, -1.0, 100.0, 202.0]),
            (
                PdfPageRenderRotation::Degrees180,
                [-2.0, -3.0, 101.0, 200.0],
            ),
            (PdfPageRenderRotation::Degrees270, [0.0, -2.0, 103.0, 201.0]),
        ] {
            let result = padded(area, rotation, margin);
            let actual = [result.left, result.bottom, result.right, result.top];
            assert_eq!(actual, expected, "{rotation:?}");
        }
    }
}
