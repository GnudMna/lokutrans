//! 文字の向きごとの座標系
//!
//! 行と段落の組み立てや訳文の配置は横書きを前提にするため、回転した文字は正立する座標系へ写して扱う
//! `/Rotate` 付きのページの文字はページ内で回転して置かれるので、同じ仕組みで扱える

use super::extract::Rect;

// ======================================================================
// 定数
// ======================================================================

/// 直角の向きとみなすずれの上限 (度)
const ANGLE_TOLERANCE: f32 = 5.0;

// ======================================================================
// 型
// ======================================================================

/// 文字が進む向き (ページ座標で反時計回り)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Orientation {
    /// 右へ進む
    #[default]
    Deg0,
    /// 上へ進む
    Deg90,
    /// 左へ進む
    Deg180,
    /// 下へ進む
    Deg270,
}

impl Orientation {
    /// すべての向き
    pub(crate) const ALL: [Self; 4] = [Self::Deg0, Self::Deg90, Self::Deg180, Self::Deg270];

    /// 文字の変換行列から向きを求める
    ///
    /// # Arguments
    /// * `matrix` - 行列の `a` `b` `c` `d`
    ///
    /// # Returns
    /// * `Option<Self>` - 向き。斜めの文字と裏返した文字は `None`
    pub(crate) fn from_matrix([a, b, c, d]: [f32; 4]) -> Option<Self> {
        if a * d - b * c <= 0.0 {
            return None;
        }
        let degrees = b.atan2(a).to_degrees().rem_euclid(360.0);
        [0.0_f32, 90.0, 180.0, 270.0, 360.0]
            .into_iter()
            .zip([
                Self::Deg0,
                Self::Deg90,
                Self::Deg180,
                Self::Deg270,
                Self::Deg0,
            ])
            .find(|(angle, _)| (degrees - angle).abs() <= ANGLE_TOLERANCE)
            .map(|(_, orientation)| orientation)
    }

    /// 文字が進む向きの単位ベクトルを返す
    pub(crate) const fn direction(self) -> (f32, f32) {
        match self {
            Self::Deg0 => (1.0, 0.0),
            Self::Deg90 => (0.0, 1.0),
            Self::Deg180 => (-1.0, 0.0),
            Self::Deg270 => (0.0, -1.0),
        }
    }
}

/// ページの表示範囲 (ページ座標)
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PageBox(pub Rect);

impl PageBox {
    /// `orientation` の文字が正立し、左下が原点になる座標系を返す
    pub(crate) fn frame(self, orientation: Orientation) -> Frame {
        let (cos, sin) = orientation.direction();
        let rotated = turn(self.0, cos, -sin);
        Frame {
            orientation,
            origin: (rotated.left, rotated.bottom),
            width: rotated.right - rotated.left,
            height: rotated.top - rotated.bottom,
        }
    }
}

/// 向きごとの正立した座標系
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    /// 文字の向き
    orientation: Orientation,
    /// 回転しただけの座標での左下
    origin: (f32, f32),
    /// 幅 (pt)
    pub width: f32,
    /// 高さ (pt)
    pub height: f32,
}

impl Frame {
    /// ページ座標の矩形をこの座標系へ写す
    pub(crate) fn rect_from_page(self, rect: Rect) -> Rect {
        let (cos, sin) = self.orientation.direction();
        let rotated = turn(rect, cos, -sin);
        Rect {
            left: rotated.left - self.origin.0,
            bottom: rotated.bottom - self.origin.1,
            right: rotated.right - self.origin.0,
            top: rotated.top - self.origin.1,
        }
    }

    /// この座標系の点をページ座標へ戻す
    pub(crate) fn point_to_page(self, x: f32, y: f32) -> (f32, f32) {
        let (cos, sin) = self.orientation.direction();
        let (x, y) = (x + self.origin.0, y + self.origin.1);
        (x * cos - y * sin, x * sin + y * cos)
    }

    /// この座標系の矩形をページ座標へ戻す
    pub(crate) fn rect_to_page(self, rect: Rect) -> Rect {
        let (cos, sin) = self.orientation.direction();
        let shifted = Rect {
            left: rect.left + self.origin.0,
            bottom: rect.bottom + self.origin.1,
            right: rect.right + self.origin.0,
            top: rect.top + self.origin.1,
        };
        turn(shifted, cos, sin)
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 文字の進む向きに垂直な方向の拡大率を返す
///
/// # Arguments
/// * `matrix` - 行列の `a` `b` `c` `d` (`Orientation::from_matrix` が向きを返すもの)
pub(crate) fn height_scale([a, b, c, d]: [f32; 4]) -> f32 {
    (a * d - b * c) / a.hypot(b)
}

/// 原点まわりに直角回転した矩形を返す
fn turn(rect: Rect, cos: f32, sin: f32) -> Rect {
    let x0 = rect.left * cos - rect.bottom * sin;
    let y0 = rect.left * sin + rect.bottom * cos;
    let x1 = rect.right * cos - rect.top * sin;
    let y1 = rect.right * sin + rect.top * cos;
    Rect {
        left: x0.min(x1),
        bottom: y0.min(y1),
        right: x0.max(x1),
        top: y0.max(y1),
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: PageBox = PageBox(Rect {
        left: 100.0,
        bottom: 100.0,
        right: 712.0,
        top: 892.0,
    });

    /// 行列の向きを直角単位で判定し、斜めと裏返しは対象外にすること
    #[test]
    fn from_matrix_snaps_to_right_angles() {
        let cases = [
            ([1.0, 0.0, 0.2, 1.0], Some(Orientation::Deg0)),
            ([1.0, -0.02, 0.02, 1.0], Some(Orientation::Deg0)),
            ([0.0, 1.0, -1.0, 0.0], Some(Orientation::Deg90)),
            ([-1.0, 0.0, 0.0, -1.0], Some(Orientation::Deg180)),
            ([0.0, -1.0, 1.0, 0.0], Some(Orientation::Deg270)),
            ([0.7, 0.7, -0.7, 0.7], None),
            ([-1.0, 0.0, 0.0, 1.0], None),
        ];
        for (matrix, expected) in cases {
            assert_eq!(Orientation::from_matrix(matrix), expected, "{matrix:?}");
        }
    }

    /// 回転や傾きがあっても文字の高さ方向の拡大率を返すこと
    #[test]
    fn height_scale_ignores_rotation_and_shear() {
        for matrix in [
            [2.0, 0.0, 0.0, 3.0],
            [0.0, 2.0, -3.0, 0.0],
            [-2.0, 0.0, 0.0, -3.0],
            [2.0, 0.0, 0.6, 3.0],
        ] {
            assert!((height_scale(matrix) - 3.0).abs() < 0.001, "{matrix:?}");
        }
    }

    /// どの向きでもページの左下を原点にし、戻すと元の矩形になること
    #[test]
    fn frame_round_trips_rect() {
        let rect = Rect {
            left: 120.0,
            bottom: 130.0,
            right: 200.0,
            top: 150.0,
        };
        for orientation in Orientation::ALL {
            let frame = PAGE.frame(orientation);
            // ページ全体は原点から幅と高さの範囲に収まる
            let whole = frame.rect_from_page(PAGE.0);
            assert_eq!((whole.left, whole.bottom), (0.0, 0.0));
            assert_eq!((whole.right, whole.top), (frame.width, frame.height));
            assert_eq!(frame.rect_to_page(frame.rect_from_page(rect)), rect);
        }
    }

    /// 90 度の座標系では下から上への文字が左から右になること
    #[test]
    fn frame_makes_vertical_text_upright() {
        let frame = PAGE.frame(Orientation::Deg90);
        assert_eq!((frame.width, frame.height), (792.0, 612.0));
        // ページの右下が正立した座標系の左下になる
        assert_eq!(frame.point_to_page(0.0, 0.0), (712.0, 100.0));
        assert_eq!(frame.point_to_page(10.0, 0.0), (712.0, 110.0));
    }
}
