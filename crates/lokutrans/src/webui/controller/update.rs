//! アプリ本体の更新確認・適用
//!
//! 進行状態・ワーカースレッド・文言は `desktop::update` に置き、ここではステータス・トレイ・終了へつなぐ

use std::sync::Arc;

use lokutrans::update::{UpdateCheckOutcome, UpdateCheckSource, UpdaterSessionEnd};

use super::Controller;
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::desktop::update::{
    EXIT_GRACE, UPDATE_ALREADY_RUNNING, UPDATE_BLOCKED_BY_FILE_JOB, UPDATE_NOT_CHECKED,
    UPDATE_NOTIFY_TITLE, UpdateFeedback, UpdateJobResult, apply_failed_feedback,
    apply_started_feedback, check_busy_feedback, check_finished_feedback, force_exit_after,
    launch_installed_updater, updater_finished_feedback,
};

impl Controller {
    /// 新しい版があるか確認する
    ///
    /// 処理中なら起動元に応じて知らせるだけにする
    ///
    /// # Arguments
    /// * `source` - 確認の起動元
    pub(super) fn start_update_check(&mut self, source: UpdateCheckSource) {
        if self.updates.busy() {
            self.show_update_feedback(check_busy_feedback(source));
            return;
        }
        if matches!(source, UpdateCheckSource::Window) {
            self.set_status("更新を確認しています…", StatusTone::Busy);
        }
        let wake = Arc::clone(&self.wake);
        if let Err(error) = self.updates.start_check(source, move || wake()) {
            log::error!("更新確認を開始できませんでした: {error}");
            self.set_status("更新確認を開始できませんでした", StatusTone::Error);
        }
    }

    /// 確認で見つかった版を、更新プログラムを起動して適用する
    ///
    /// ダウンロードからインストール・再起動までは更新プログラムが行い、終了を依頼されたらアプリを終了する
    pub(super) fn start_update_apply(&mut self) {
        if self.updates.busy() {
            self.set_status(UPDATE_ALREADY_RUNNING, StatusTone::Busy);
            notify::show(UPDATE_NOTIFY_TITLE, UPDATE_ALREADY_RUNNING);
            return;
        }
        if self.file.is_running() {
            self.set_status(UPDATE_BLOCKED_BY_FILE_JOB, StatusTone::Busy);
            notify::show(UPDATE_NOTIFY_TITLE, UPDATE_BLOCKED_BY_FILE_JOB);
            return;
        }
        let wake = Arc::clone(&self.wake);
        match self
            .updates
            .start_apply(launch_installed_updater, move || wake())
        {
            Ok(Some(version)) => self.show_update_feedback(apply_started_feedback(&version)),
            Ok(None) => {
                self.set_status(UPDATE_NOT_CHECKED, StatusTone::Neutral);
                notify::show(UPDATE_NOTIFY_TITLE, UPDATE_NOT_CHECKED);
            }
            Err(message) => {
                log::error!("更新プログラムを起動できませんでした: {message}");
                self.show_update_feedback(apply_failed_feedback(&message));
            }
        }
    }

    /// 更新スレッドから届いた結果を処理する
    pub(super) fn handle_update_events(&mut self) {
        for result in self.updates.drain() {
            match result {
                UpdateJobResult::Check { source, outcome } => {
                    self.on_update_check_finished(source, outcome);
                }
                UpdateJobResult::Updater(end) => self.on_updater_finished(end),
            }
        }
    }

    fn on_update_check_finished(&mut self, source: UpdateCheckSource, outcome: UpdateCheckOutcome) {
        let feedback = check_finished_feedback(source, &outcome);
        self.updates.finish_check(outcome);
        self.show_update_feedback(feedback);
    }

    /// 更新プログラムが終了を依頼したらアプリを終了する
    ///
    /// 適用中はファイル翻訳を始めないため、通常は確認なしで終了へ進む。終了へ進めなかったときは、更新プログラムが終了待ちの上限で失敗を伝える。
    /// 終了へ進んだら、通常の終了が猶予内に済まなくても更新を進められるよう強制終了を予約する
    fn on_updater_finished(&mut self, end: UpdaterSessionEnd) {
        let should_exit = self.updates.finish_apply(end);
        self.show_update_feedback(updater_finished_feedback(end));
        if !should_exit {
            return;
        }
        log::info!("更新プログラムから終了を依頼されたため終了します");
        self.request_exit();
        if self.exiting() {
            let spawned = std::thread::Builder::new()
                .name("lokutrans-update-exit".to_owned())
                .spawn(|| force_exit_after(EXIT_GRACE));
            if let Err(error) = spawned {
                log::warn!("強制終了の予約に失敗しました: {error}");
            }
        }
    }

    /// ステータス行とトーストへ更新の知らせを出す
    fn show_update_feedback(&mut self, feedback: UpdateFeedback) {
        if let Some((text, tone)) = feedback.status {
            self.set_status(text, tone);
        }
        if let Some(body) = feedback.toast {
            notify::show(UPDATE_NOTIFY_TITLE, &body);
        }
    }
}
