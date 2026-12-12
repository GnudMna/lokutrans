//! 翻訳ウィンドウの位置とサイズの丸め
//!
//! 位置は物理ピクセル、サイズは論理ポイントで持つ `WindowGeometry` を作るための丸めを置く

use lokutrans::WindowGeometry;
use lokutrans::num::u32_to_f32;

/// 物理ピクセルの位置と論理ポイントのサイズから保存用の幾何を作る
///
/// # Arguments
/// * `x` - 外側左 (物理ピクセル)
/// * `y` - 外側上 (物理ピクセル)
/// * `width` - 内側幅 (論理ポイント)
/// * `height` - 内側高さ (論理ポイント)
///
/// # Returns
/// * `Option<WindowGeometry>` - 範囲内なら幾何
pub(crate) fn from_parts(x: i32, y: i32, width: f32, height: f32) -> Option<WindowGeometry> {
    let width = round_u32(width)?;
    let height = round_u32(height)?;
    WindowGeometry {
        x,
        y,
        width,
        height,
    }
    .sanitized()
}

fn round_u32(value: f32) -> Option<u32> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let rounded = value.round();
    if rounded > u32_to_f32(u32::MAX) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "直前で有限・非負・u32 の範囲内と確かめている"
    )]
    Some(rounded as u32)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 物理位置はそのまま、サイズは丸めて幾何を作ること
    #[test]
    fn from_parts_keeps_position_and_rounds_size() {
        let geo = from_parts(-1920, 81, 900.2, 620.8).expect("geo");
        assert_eq!(
            geo,
            WindowGeometry {
                x: -1920,
                y: 81,
                width: 900,
                height: 621,
            }
        );
    }

    /// 小さすぎるサイズは捨てること
    #[test]
    fn from_parts_rejects_tiny_size() {
        assert!(from_parts(0, 0, 100.0, 80.0).is_none());
    }
}
