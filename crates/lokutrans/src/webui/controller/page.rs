//! 翻訳ウィンドウの中の画面 (テキスト・ファイル・履歴・用語集・設定) の切り替え
//!
//! 画面は左端のナビゲーションとトレイから切り替える。
//! 履歴と設定は経過時間 (`N分前`) を出すので、開いている間は一定の間隔で数え直す

use std::time::{Duration, Instant};

use super::Controller;
use crate::webui::view::WorkspaceMode;

// ======================================================================
// 定数
// ======================================================================

/// 履歴・設定の画面を開いている間に経過時間を数え直す間隔
const AGE_REFRESH: Duration = Duration::from_secs(30);

impl Controller {
    /// 開く画面を切り替える
    ///
    /// 設定画面を離れるときはホットキーのキー入力待ちをやめる。
    /// 途中経過はファイル翻訳で増減するので、設定画面を開くたびに読み直す
    ///
    /// # Arguments
    /// * `mode` - 切り替え先
    pub(super) fn set_workspace(&mut self, mode: WorkspaceMode) {
        if self.workspace == mode {
            return;
        }
        if self.workspace == WorkspaceMode::Settings {
            self.hotkeys.capturing = None;
        }
        if mode == WorkspaceMode::Settings {
            self.refresh_checkpoints();
        }
        self.workspace = mode;
    }

    /// 画面を切り替えて翻訳ウィンドウを前面へ出す (トレイのメニューから開くとき)
    ///
    /// # Arguments
    /// * `mode` - 開く画面
    pub(super) fn open_page(&mut self, mode: WorkspaceMode) {
        self.set_workspace(mode);
        self.show_window();
    }

    /// 次に画面を数え直す時刻
    ///
    /// 履歴・設定の経過時間と、打鍵が止まったあとの入力の案内が対象
    ///
    /// # Returns
    /// * `Option<Instant>` - 数え直す予定があれば、その早い方の時刻
    pub(in crate::webui) fn next_refresh(&self) -> Option<Instant> {
        let ages = matches!(
            self.workspace,
            WorkspaceMode::History | WorkspaceMode::Settings
        );
        let age_due = (self.shell.window_open && ages).then(|| Instant::now() + AGE_REFRESH);
        match (age_due, self.typing_until) {
            (Some(age), Some(typing)) => Some(age.min(typing)),
            (age, typing) => age.or(typing),
        }
    }
}
