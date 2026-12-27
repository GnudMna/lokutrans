//! 履歴の画面
//!
//! 直近の成功した翻訳を入力欄と結果へ戻す・消す

use lokutrans::{HistoryChange, current_unix_secs};

use super::{Controller, PersistStore};
use crate::desktop::status::StatusTone;
use crate::webui::view::{HistoryView, WorkspaceMode, history_view};

impl Controller {
    /// 履歴の画面の状態を組み立てる
    ///
    /// # Returns
    /// * `HistoryView` - 画面へ送る状態
    pub(super) fn history_page(&self) -> HistoryView {
        history_view(
            &self.config,
            &self.history.entries,
            self.persist.history,
            self.history_message.as_deref(),
            current_unix_secs(),
        )
    }

    /// 履歴を入力欄と出力欄へ戻し、テキストの画面を開く
    ///
    /// 画面が見ていた記録と一覧の記録が違えば (操作のあいだに一覧が変わった) 戻さない。
    /// 訳している途中は、あとから届く結果が戻した訳文を上書きするため戻さない
    ///
    /// # Arguments
    /// * `index` - 一覧での位置 (新しい順)
    /// * `key` - 画面が見ていた記録の識別キー
    pub(super) fn restore_history(&mut self, index: usize, key: &str) {
        if self.reject_while_translating() {
            return;
        }
        let Some(entry) = self
            .history
            .entries
            .get(index)
            .filter(|entry| entry.key() == key)
            .cloned()
        else {
            self.set_status(
                "履歴が変わったため戻せませんでした。もう一度選んでください",
                StatusTone::Neutral,
            );
            return;
        };
        self.replace_input(entry.input);
        self.set_workspace(WorkspaceMode::Text);
        self.replace_output(&entry.output);
        self.last_truncated = 0;
        self.last_glossary_missed = 0;
        self.last_changed_literals = 0;
        self.show_window();
        self.set_status(
            format!("{}の履歴を戻しました", entry.direction.label()),
            StatusTone::Ok,
        );
    }

    /// 履歴を 1 件消して保存する
    ///
    /// 画面が見ていた記録と一覧の記録が違えば消さない
    ///
    /// # Arguments
    /// * `index` - 一覧での位置 (新しい順)
    /// * `key` - 画面が見ていた記録の識別キー
    pub(super) fn remove_history(&mut self, index: usize, key: &str) {
        let matches = self
            .history
            .entries
            .get(index)
            .is_some_and(|entry| entry.key() == key);
        if !matches {
            self.set_status(
                "履歴が変わったため消しませんでした。もう一度選んでください",
                StatusTone::Neutral,
            );
            return;
        }
        if self.history.remove(index) && self.persist_history() {
            self.set_status("履歴を削除しました", StatusTone::Neutral);
        }
    }

    /// 履歴をすべて消して保存する
    pub(super) fn clear_history(&mut self) {
        if self.history.clear() && self.persist_history() {
            self.set_status("履歴をすべて消しました", StatusTone::Neutral);
        }
    }

    /// 履歴の全体の書き直しを書き込みスレッドへ依頼する。消す操作のあとに使う
    ///
    /// # Returns
    /// * `bool` - 依頼できたときだけ `true`
    fn persist_history(&mut self) -> bool {
        if !self.persist.history {
            log::warn!("履歴ファイルが壊れているため保存しません");
            return false;
        }
        match self
            .history_writer
            .submit(HistoryChange::Replace(self.history.clone()))
        {
            Ok(()) => true,
            Err(error) => {
                self.report_persist_failure(
                    PersistStore::History,
                    &format!("履歴の保存に失敗しました: {error}"),
                );
                false
            }
        }
    }
}
