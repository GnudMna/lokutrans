//! ステータス行の色分け
//!
//! エンジンのトーン (`EngineStatusTone`) に、UI 側だけが付ける注意とエラーを足す

use lokutrans::EngineStatusTone;
use serde::Serialize;

/// ステータス行の色分け
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StatusTone {
    Neutral,
    Busy,
    Ok,
    /// 翻訳はできたが切り捨てなど注意がある
    Warn,
    Error,
}

impl From<EngineStatusTone> for StatusTone {
    /// エンジンのトーンを UI のステータス色へ写す
    ///
    /// # Arguments
    /// * `tone` - エンジンが付けた色
    ///
    /// # Returns
    /// * `Self` - ステータス行の色。`Error` には写さない
    fn from(tone: EngineStatusTone) -> Self {
        match tone {
            EngineStatusTone::Neutral => Self::Neutral,
            EngineStatusTone::Busy => Self::Busy,
            EngineStatusTone::Ok => Self::Ok,
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// エンジンのトーンを UI 色へ写し、Error は作らないこと
    #[test]
    fn status_tone_from_engine_never_becomes_error() {
        assert_eq!(
            StatusTone::from(EngineStatusTone::Neutral),
            StatusTone::Neutral
        );
        assert_eq!(StatusTone::from(EngineStatusTone::Busy), StatusTone::Busy);
        assert_eq!(StatusTone::from(EngineStatusTone::Ok), StatusTone::Ok);
    }
}
