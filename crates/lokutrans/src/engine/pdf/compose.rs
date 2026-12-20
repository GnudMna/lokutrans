//! 訳文をページのどこへ置くかを決める
//!
//! 訳すブロックのオブジェクトを消し、ブロックの左上から使える矩形へ訳文を流し込む
//! 矩形は右と下へ、ほかのブロックに重ならない範囲まで広げる
//! 消すオブジェクトに相乗りしていた訳さないブロック (節番号など) は同じ位置に描き直す

use std::collections::BTreeSet;

use super::extract::{Block, KeepReason, Rect, Rgb};
use super::orient::{Orientation, PageBox};
use super::typeset::{Measure, fit, fit_within};

// ======================================================================
// 定数
// ======================================================================

/// 和文書体の上端からベースラインまで (フォントサイズ比)
const ASCENT: f32 = 0.88;
/// ベースラインから下端まで (フォントサイズ比)
const DESCENT: f32 = 0.12;
/// 右隣のブロックとの間に空ける幅 (pt)
const SIDE_GAP: f32 = 4.0;
/// 下のブロックとの間に空ける高さ (pt)
const BELOW_GAP: f32 = 2.0;
/// 下に何も無いときの下端の余白 (ページ高さ比)
const BOTTOM_MARGIN_RATIO: f32 = 0.06;
/// 右端・中央がそろっているとみなす差 (pt)
const ALIGN_TOLERANCE: f32 = 3.0;
/// 元の段落の高さに収めるときの縮小の下限 (元のサイズ比)
const SNUG_SCALE: f32 = 0.85;

// ======================================================================
// 型
// ======================================================================

/// ページに置く文字列 1 行
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placement {
    /// 太字の書体を使うか
    pub bold: bool,
    /// 塗り色
    pub color: Rgb,
    /// フォントサイズ (pt)
    pub size: f32,
    /// 左端 (pt)
    pub x: f32,
    /// ベースライン (pt)
    pub y: f32,
    /// 文字の向き
    pub orientation: Orientation,
    /// 文字列
    pub text: String,
}

/// ページの書き換え内容
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PageEdit {
    /// 消すオブジェクト番号
    pub remove: Vec<usize>,
    /// 置く文字列
    pub placements: Vec<Placement>,
    /// 下限まで縮めても収まらなかったブロック数
    pub overflow: usize,
}

/// 書体ごとの文字幅
pub(crate) struct Measures<'a, M> {
    /// 標準
    pub regular: &'a M,
    /// 太字
    pub bold: &'a M,
}

impl<M> Measures<'_, M> {
    pub(crate) const fn get(&self, bold: bool) -> &M {
        if bold { self.bold } else { self.regular }
    }
}

/// 行の揃え
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

// ======================================================================
// 関数
// ======================================================================

/// 1 ページ分の書き換え内容を決める
///
/// 文字の向きごとに正立した座標系で組み、置く位置をページ座標へ戻す
/// ほかの向きのブロックは避けるだけの障害物として扱う
///
/// # Arguments
/// * `blocks` - ページの段落ブロック
/// * `translations` - `blocks` と同じ順の訳。訳さないブロックは `None`
/// * `page` - ページの表示範囲
/// * `measures` - 書体ごとの文字幅
///
/// # Returns
/// * `PageEdit` - 消すオブジェクトと置く文字列
#[must_use]
pub(crate) fn compose_page<M: Measure>(
    blocks: &[Block],
    translations: &[Option<String>],
    page: PageBox,
    measures: &Measures<'_, M>,
) -> PageEdit {
    let mut edit = PageEdit::default();
    for orientation in Orientation::ALL {
        if !blocks.iter().any(|block| block.orientation == orientation) {
            continue;
        }
        let frame = page.frame(orientation);
        let (local, texts): (Vec<Block>, Vec<Option<String>>) = blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                if block.orientation == orientation {
                    return (block.clone(), translations.get(index).cloned().flatten());
                }
                let mut obstacle = block.clone();
                obstacle.rect =
                    frame.rect_from_page(page.frame(block.orientation).rect_to_page(block.rect));
                obstacle.keep = Some(KeepReason::NoWords);
                obstacle.objects.clear();
                (obstacle, None)
            })
            .unzip();
        let mut part = compose_upright(&local, &texts, frame.width, frame.height, measures);
        for placement in &mut part.placements {
            (placement.x, placement.y) = frame.point_to_page(placement.x, placement.y);
            placement.orientation = orientation;
        }
        edit.remove.append(&mut part.remove);
        edit.placements.append(&mut part.placements);
        edit.overflow += part.overflow;
    }
    edit
}

/// 正立した座標系で書き換え内容を決める
fn compose_upright<M: Measure>(
    blocks: &[Block],
    translations: &[Option<String>],
    page_width: f32,
    page_height: f32,
    measures: &Measures<'_, M>,
) -> PageEdit {
    let translated: Vec<usize> = (0..blocks.len())
        .filter(|&index| {
            blocks[index].translates()
                && translations
                    .get(index)
                    .is_some_and(|text| text.as_ref().is_some_and(|text| !text.trim().is_empty()))
        })
        .collect();
    if translated.is_empty() {
        return PageEdit::default();
    }

    let remove: BTreeSet<usize> = translated
        .iter()
        .flat_map(|&index| blocks[index].objects.iter().copied())
        .collect();
    let frame = text_frame(blocks, page_width);
    let mut edit = PageEdit {
        remove: remove.iter().copied().collect(),
        ..PageEdit::default()
    };

    for (index, block) in blocks.iter().enumerate() {
        if translated.contains(&index) {
            let text = translations[index].as_deref().unwrap_or_default();
            place_block(block, text, blocks, frame, page_height, measures, &mut edit);
        } else if !block.objects.is_disjoint(&remove) {
            redraw_block(block, &mut edit);
        }
    }
    edit
}

/// 訳したブロックを流し込む
fn place_block<M: Measure>(
    block: &Block,
    text: &str,
    blocks: &[Block],
    frame: Rect,
    page_height: f32,
    measures: &Measures<'_, M>,
    edit: &mut PageEdit,
) {
    let measure = measures.get(block.bold);
    let align = alignment(block, frame);
    let (left, right) = match align {
        Align::Left => (block.body_left, right_limit(block, blocks, frame)),
        Align::Center | Align::Right => (frame.left.min(block.rect.left), block.rect.right),
    };
    let width = (right - left).max(block.size * 2.0);
    let height = (block.rect.top - bottom_limit(block, blocks, right, page_height)).max(block.size);
    // まず元の段落の高さに少しの縮小で収め、無理なときだけ下の空きへ広げる
    let own_height = (block.rect.top - block.rect.bottom).max(block.size);
    let snug = fit_within(text, measure, width, own_height, block.size, SNUG_SCALE);
    let fitted = if snug.overflow {
        fit(text, measure, width, height, block.size)
    } else {
        snug
    };
    if fitted.overflow {
        edit.overflow += 1;
    }

    let first_baseline = block.rect.top - fitted.size * ASCENT;
    if let Some(marker) = &block.marker {
        edit.placements.push(Placement {
            bold: block.bold,
            color: block.color,
            size: fitted.size,
            x: block.rect.left,
            y: first_baseline,
            orientation: block.orientation,
            text: marker.clone(),
        });
    }
    let mut baseline = first_baseline;
    for line in fitted.lines {
        let line_width = measure.width(&line, fitted.size);
        let x = match align {
            Align::Left => left,
            Align::Right => block.rect.right - line_width,
            Align::Center => (block.rect.left + block.rect.right - line_width) * 0.5,
        };
        edit.placements.push(Placement {
            bold: block.bold,
            color: block.color,
            size: fitted.size,
            x,
            y: baseline,
            orientation: block.orientation,
            text: line,
        });
        baseline -= fitted.leading;
    }
}

/// 訳さないブロックを元の位置に描き直す
fn redraw_block(block: &Block, edit: &mut PageEdit) {
    for line in &block.lines {
        edit.placements.push(Placement {
            bold: line.bold,
            color: line.color,
            size: line.size,
            x: line.rect.left,
            y: line.rect.bottom + line.size * DESCENT,
            orientation: block.orientation,
            text: line.text.clone(),
        });
    }
}

/// 本文が並ぶ範囲 (訳すブロックの左右端) を返す
fn text_frame(blocks: &[Block], page_width: f32) -> Rect {
    let mut frame: Option<Rect> = None;
    for block in blocks.iter().filter(|block| block.translates()) {
        frame = Some(frame.map_or(block.rect, |frame| frame.union(block.rect)));
    }
    frame.unwrap_or(Rect {
        left: 0.0,
        bottom: 0.0,
        right: page_width,
        top: 0.0,
    })
}

/// 1 行のブロックが右寄せ・中央寄せかを見分ける
fn alignment(block: &Block, frame: Rect) -> Align {
    if block.lines.len() != 1 || block.marker.is_some() {
        return Align::Left;
    }
    let indented = block.rect.left > frame.left + 20.0;
    if indented && (block.rect.right - frame.right).abs() < ALIGN_TOLERANCE {
        return Align::Right;
    }
    let center = f32::midpoint(block.rect.left, block.rect.right);
    let frame_center = f32::midpoint(frame.left, frame.right);
    if indented && (center - frame_center).abs() < ALIGN_TOLERANCE {
        return Align::Center;
    }
    Align::Left
}

/// 右へ広げてよい端を返す
///
/// 本文の右端まで広げ、右隣に縦が重なるブロックがあればその手前で止める
fn right_limit(block: &Block, blocks: &[Block], frame: Rect) -> f32 {
    let mut right = block.rect.right.max(frame.right);
    for other in blocks {
        if std::ptr::eq(other, block) {
            continue;
        }
        if other.rect.vertical_overlap(block.rect) > 1.0
            && other.rect.left >= block.rect.right - 1.0
        {
            right = right.min(other.rect.left - SIDE_GAP);
        }
    }
    right.max(block.rect.right)
}

/// 下へ広げてよい端を返す
///
/// 左右が重なる下のブロックの上端の少し上で止める
fn bottom_limit(block: &Block, blocks: &[Block], right: f32, page_height: f32) -> f32 {
    let mut bottom = page_height * BOTTOM_MARGIN_RATIO;
    let span = Rect {
        right,
        ..block.rect
    };
    for other in blocks {
        if std::ptr::eq(other, block) {
            continue;
        }
        if other.rect.horizontal_overlap(span) > 1.0 && other.rect.top <= block.rect.bottom + 1.0 {
            bottom = bottom.max(other.rect.top + BELOW_GAP);
        }
    }
    bottom.min(block.rect.bottom)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::super::extract::{TextRun, build_blocks, build_page_blocks};
    use super::*;

    const PAGE: PageBox = PageBox(Rect {
        left: 0.0,
        bottom: 0.0,
        right: 540.0,
        top: 648.0,
    });

    /// 半角 0.5、全角 1.0 の幅とみなす計測器
    struct Fixed;

    impl Measure for Fixed {
        fn advance(&self, ch: char) -> f32 {
            if ch.is_ascii() { 0.5 } else { 1.0 }
        }
    }

    fn run(text: &str, left: f32, bottom: f32, right: f32, object: usize) -> TextRun {
        TextRun {
            text: text.to_owned(),
            rect: Rect {
                left,
                bottom,
                right,
                top: bottom + 9.0,
            },
            size: 9.0,
            bold: false,
            color: Rgb::BLACK,
            object,
            orientation: Orientation::Deg0,
        }
    }

    fn compose(blocks: &[Block], translations: &[Option<String>]) -> PageEdit {
        let measures = Measures {
            regular: &Fixed,
            bold: &Fixed,
        };
        compose_page(blocks, translations, PAGE, &measures)
    }

    /// 訳したブロックのオブジェクトを消し、ブロックの左上から訳文を置くこと
    #[test]
    fn compose_places_translation_at_block_origin() {
        let blocks = build_blocks(
            &[
                run("The GIC is a centralized resource", 95.0, 411.0, 475.0, 3),
                run("for managing interrupts.", 95.0, 400.0, 300.0, 4),
            ],
            648.0,
        );
        let edit = compose(&blocks, &[Some("GIC は割り込みを管理する".to_owned())]);
        assert_eq!(edit.remove, vec![3, 4]);
        assert_eq!(edit.placements.len(), 1);
        let line = &edit.placements[0];
        assert!((line.x - 95.0).abs() < f32::EPSILON);
        assert!(line.y < 420.0 && line.y > 400.0);
        assert_eq!(edit.overflow, 0);
    }

    /// 記号は元の位置に置き、本文は記号の後ろからそろえること
    #[test]
    fn compose_keeps_marker_and_hanging_indent() {
        let blocks = build_blocks(
            &[
                run("•", 95.0, 389.0, 98.0, 0),
                run("registers for managing", 119.0, 387.0, 464.0, 1),
            ],
            648.0,
        );
        let edit = compose(&blocks, &[Some("割り込みを管理するレジスタ".to_owned())]);
        assert_eq!(edit.placements[0].text, "•");
        assert!((edit.placements[0].x - 95.0).abs() < f32::EPSILON);
        assert!((edit.placements[1].x - 119.0).abs() < f32::EPSILON);
    }

    /// 消すオブジェクトを共有する訳さないブロックは描き直すこと
    #[test]
    fn compose_redraws_kept_block_sharing_objects() {
        let mut blocks = build_blocks(
            &[
                run("ICDISER", 300.0, 300.0, 340.0, 7),
                run("Table shows the bit assignments.", 95.0, 200.0, 263.0, 8),
            ],
            648.0,
        );
        // 1 つのオブジェクトに両方の文字が入っていた場合を再現する
        blocks[1].objects.insert(7);
        let edit = compose(
            &blocks,
            &[None, Some("表はビット割り当てを示す".to_owned())],
        );
        assert_eq!(edit.remove, vec![7, 8]);
        assert!(
            edit.placements
                .iter()
                .any(|placement| placement.text == "ICDISER")
        );
    }

    /// 訳文と記号は元の文字色で置き、描き直す訳さないブロックも元の色を保つこと
    #[test]
    fn compose_inherits_source_color() {
        let white = Rgb {
            r: 255,
            g: 255,
            b: 255,
        };
        let red = Rgb { r: 200, g: 0, b: 0 };
        let mut runs = [
            run("•", 95.0, 389.0, 98.0, 0),
            run("registers for managing", 119.0, 387.0, 464.0, 1),
            run("ICDISER", 300.0, 300.0, 340.0, 2),
        ];
        runs[0].color = white;
        runs[1].color = white;
        runs[2].color = red;
        let mut blocks = build_blocks(&runs, 648.0);
        // 訳すブロックと同じオブジェクトに相乗りしていた場合を再現する
        blocks[1].objects.insert(1);
        let edit = compose(
            &blocks,
            &[Some("割り込みを管理するレジスタ".to_owned()), None],
        );
        // 記号と訳文の行
        assert!(
            edit.placements
                .iter()
                .filter(|placement| placement.text != "ICDISER")
                .all(|placement| placement.color == white)
        );
        // 描き直した訳さないブロック
        let redrawn = edit
            .placements
            .iter()
            .find(|placement| placement.text == "ICDISER")
            .expect("redrawn");
        assert_eq!(redrawn.color, red);
    }

    /// 回転した文字は同じ向きのまま、元の位置から訳文を置くこと
    #[test]
    fn compose_places_rotated_text_along_its_direction() {
        // 左端で下から上へ読む行。正立した座標系では左上付近になる
        let mut vertical = run("vertical note", 200.0, 500.0, 300.0, 0);
        vertical.orientation = Orientation::Deg90;
        let blocks = build_page_blocks(&[vertical], PAGE);
        let edit = compose(&blocks, &[Some("縦の注記".to_owned())]);
        let line = &edit.placements[0];
        assert_eq!(line.orientation, Orientation::Deg90);
        // 元の矩形はページ座標で x が 31 から 40、y が 200 から 300
        assert!(line.x > 31.0 && line.x < 40.0, "{line:?}");
        assert!((line.y - 200.0).abs() < 0.01, "{line:?}");
    }

    /// 訳が無いページは何も変えないこと
    #[test]
    fn compose_without_translation_is_empty() {
        let blocks = build_blocks(&[run("Some text here", 95.0, 300.0, 200.0, 0)], 648.0);
        assert_eq!(compose(&blocks, &[None]), PageEdit::default());
        assert_eq!(
            compose(&blocks, &[Some("  ".to_owned())]),
            PageEdit::default()
        );
    }

    /// 右端にそろった 1 行は右寄せのまま置くこと
    #[test]
    fn compose_keeps_right_aligned_caption() {
        let blocks = build_blocks(
            &[
                run("Body text spans the full width here", 95.0, 500.0, 477.0, 0),
                run("Table 4-8 bit assignments", 330.0, 557.0, 477.0, 1),
            ],
            648.0,
        );
        let edit = compose(
            &blocks,
            &[
                Some("本文".to_owned()),
                Some("表 4-8 ビット割り当て".to_owned()),
            ],
        );
        let caption = edit
            .placements
            .iter()
            .find(|placement| placement.text.starts_with('表'))
            .expect("caption");
        let width = Fixed.width(&caption.text, caption.size);
        assert!((caption.x + width - 477.0).abs() < 0.01);
    }
}
