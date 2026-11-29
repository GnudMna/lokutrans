//! 数値変換の補助
//!
//! 画面座標や件数を `f32` へ変換する `as` キャストを 1 か所へ集め、
//! `clippy::cast_precision_loss` の許可をこのファイルだけに置く

// ======================================================================
// 変換
// ======================================================================

/// `i32` を `f32` へ変換する
///
/// 2^24 を超える値は丸まる。画面座標とウィンドウサイズの範囲では誤差が出ない
///
/// # Arguments
/// * `value` - 変換する値
///
/// # Returns
/// * `f32` - 最も近い `f32`
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "画面座標の範囲では誤差が出ない")]
pub const fn i32_to_f32(value: i32) -> f32 {
    value as f32
}

/// `u32` を `f32` へ変換する
///
/// 2^24 を超える値は丸まる。ウィンドウサイズの範囲では誤差が出ない
///
/// # Arguments
/// * `value` - 変換する値
///
/// # Returns
/// * `f32` - 最も近い `f32`
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "ウィンドウサイズの範囲では誤差が出ない"
)]
pub const fn u32_to_f32(value: u32) -> f32 {
    value as f32
}

/// `usize` を `f32` へ変換する
///
/// 2^24 を超える値は丸まる。行数など小さな件数での利用に限る
///
/// # Arguments
/// * `value` - 変換する値
///
/// # Returns
/// * `f32` - 最も近い `f32`
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "行数など小さな件数に限る")]
pub const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 小さな整数は誤差なく変換すること
    #[test]
    fn converts_small_integers_exactly() {
        assert!((i32_to_f32(-1280) - -1280.0).abs() < f32::EPSILON);
        assert!((u32_to_f32(1920) - 1920.0).abs() < f32::EPSILON);
        assert!((usize_to_f32(2) - 2.0).abs() < f32::EPSILON);
    }

    /// 境界値でも有限の値になること
    #[test]
    fn converts_extremes_to_finite_values() {
        assert!(i32_to_f32(i32::MIN).is_finite());
        assert!(i32_to_f32(i32::MAX).is_finite());
        assert!(u32_to_f32(u32::MAX).is_finite());
    }
}
