//! テキスト翻訳とモデルの取得
//!
//! 翻訳の依頼・取り消し・差し替え、クリップボード翻訳の書き戻し、モデルの再取得と取得中止、翻訳スレッドの通知を扱う

use std::sync::mpsc::TryRecvError;

use lokutrans::{APP_NAME, EngineEvent, TranslationOutput};

use super::{Controller, FollowUp, InFlight, PendingKind};
use crate::desktop::clipboard::{self, ClipboardSnapshot, WriteBack};
use crate::desktop::messages::{
    hotkey_done_toast_title, skipped_write_back_status, skipped_write_back_toast,
    translation_done_status,
};
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::webui::view::WorkspaceMode;

impl Controller {
    // ======================================================================
    // 翻訳の依頼と取り消し
    // ======================================================================

    /// 翻訳を依頼する。訳している途中なら取り消して差し替える
    ///
    /// # Arguments
    /// * `kind` - 依頼元
    /// * `text` - 訳す文字列
    pub(super) fn request_translate(&mut self, kind: PendingKind, text: String) {
        // 再取得待ちの `Refresh` を `Next` で上書きして消さない
        let blocker = if self.model_refreshing || matches!(self.follow_up, FollowUp::Refresh) {
            Some("モデルを再取得しています。完了を待ってください")
        } else {
            self.text_translate_blocker()
        };
        if let Some(message) = blocker {
            if self.shell.window_open {
                self.set_status(message, StatusTone::Busy);
            } else {
                notify::show(APP_NAME, message);
            }
            return;
        }
        if text.trim().is_empty() {
            match kind {
                PendingKind::Hotkey { .. } if !self.shell.window_open => {
                    notify::show(APP_NAME, "クリップボードが空です");
                }
                PendingKind::Hotkey { .. } => {
                    self.set_status("クリップボードが空です", StatusTone::Neutral);
                }
                PendingKind::Gui => {
                    self.set_status("翻訳する文字がありません", StatusTone::Neutral);
                }
            }
            return;
        }

        if self.pending.is_some() {
            if matches!(kind, PendingKind::Hotkey { .. }) {
                self.replace_input(text.clone());
            }
            self.clear_output_pane();
            self.follow_up = FollowUp::Next { kind, text };
            self.cancel_in_flight();
            self.set_status("次の翻訳を準備しています…", StatusTone::Busy);
            self.tray
                .set_tooltip(&format!("{APP_NAME} - 次の翻訳を待機"));
            return;
        }

        self.start_translation(kind, &text);
    }

    pub(super) fn start_translation(&mut self, kind: PendingKind, text: &str) {
        self.follow_up = FollowUp::Idle;
        self.clear_output_pane();
        self.set_status("翻訳中…", StatusTone::Busy);
        self.tray.set_tooltip(&format!("{APP_NAME} - 翻訳中"));
        if matches!(kind, PendingKind::Hotkey { .. }) {
            self.replace_input(text.to_owned());
            // 結果を出す入力・出力欄を見えるようにする
            self.set_workspace(WorkspaceMode::Text);
        }
        let source = text.trim().to_owned();
        // 自動判定と用語集の適用はエンジンが文ごとに行う
        let job = self.engine.translate_with_glossary(
            source.clone(),
            self.config.direction,
            self.glossary.clone(),
        );
        self.pending = Some(InFlight { kind, job, source });
    }

    /// テキスト翻訳を受け付けられない、ファイル翻訳側の理由を返す
    ///
    /// # Returns
    /// * `Option<&'static str>` - ファイル翻訳中ならその旨。受け付けられるなら `None`
    pub(super) const fn text_translate_blocker(&self) -> Option<&'static str> {
        if self.file.is_running() {
            Some("ファイルを翻訳しています。完了するか取り消してから訳してください")
        } else {
            None
        }
    }

    pub(super) fn cancel_in_flight(&self) {
        if let Some(pending) = &self.pending {
            pending.job.cancel();
        }
    }

    pub(super) fn finish_in_flight(&mut self) {
        match std::mem::replace(&mut self.follow_up, FollowUp::Idle) {
            FollowUp::Next { kind, text } => self.start_translation(kind, &text),
            FollowUp::Refresh => self.begin_model_refresh(),
            FollowUp::Discard | FollowUp::Idle => self.tray.set_tooltip(APP_NAME),
        }
    }

    /// 差し替え・再取得・取り消し待ちなら結果を捨てて続きを始める
    ///
    /// # Returns
    /// * `bool` - 結果を捨てたなら `true`
    pub(super) fn take_overriding_follow_up(&mut self) -> bool {
        match &self.follow_up {
            FollowUp::Next { .. } | FollowUp::Refresh => {
                self.finish_in_flight();
                true
            }
            FollowUp::Discard => {
                self.follow_up = FollowUp::Idle;
                self.set_status("翻訳を取り消しました", StatusTone::Neutral);
                self.tray.set_tooltip(APP_NAME);
                true
            }
            FollowUp::Idle => false,
        }
    }

    // ======================================================================
    // クリップボード翻訳
    // ======================================================================

    /// クリップボードのテキストを翻訳して書き戻す
    ///
    /// 完了時は依頼時の本文と世代が残っているときだけ書き戻す
    pub(super) fn translate_from_clipboard(&mut self) {
        match clipboard::read_snapshot() {
            Ok(snapshot) => {
                let text = snapshot.text.clone();
                self.request_translate(PendingKind::Hotkey { snapshot }, text);
            }
            Err(error) => {
                if self.shell.window_open {
                    self.set_status(error.to_string(), StatusTone::Error);
                } else {
                    notify::show(APP_NAME, &error.to_string());
                }
            }
        }
    }

    /// 完了した翻訳を受け取り、ホットキーならクリップボードへ条件付きで書き戻す
    pub(super) fn handle_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let received = pending.job.try_recv();
        if !matches!(received, Err(TryRecvError::Empty)) {
            // 結果より前に送られた通知を先に反映し、後から結果の表示を上書きさせない
            self.handle_engine_events();
        }
        match received {
            Ok(Ok(output)) => {
                if self.take_overriding_follow_up() {
                    return;
                }
                self.on_translated(pending.kind, &pending.source, &output);
            }
            Ok(Err(error)) => {
                if self.take_overriding_follow_up() {
                    return;
                }
                self.tray.set_tooltip(APP_NAME);
                if error.is_fetch_cancelled() {
                    self.fetch_percent = None;
                    self.set_status(
                        "モデル取得を取り消しました。再取得で続きから再開できます",
                        StatusTone::Neutral,
                    );
                    return;
                }
                if error.is_cancelled() {
                    self.set_status("翻訳を取り消しました", StatusTone::Neutral);
                    return;
                }
                self.set_status(error.to_string(), StatusTone::Error);
                if matches!(pending.kind, PendingKind::Hotkey { .. }) {
                    self.notify_if_hidden("翻訳に失敗しました", &self.status);
                }
            }
            Err(TryRecvError::Empty) => self.pending = Some(pending),
            Err(TryRecvError::Disconnected) => {
                // 停止したエンジンへの再取得は完了しないため、待ち行列ごと捨てて理由を示す
                self.follow_up = FollowUp::Idle;
                self.set_status("翻訳エンジンが停止しました", StatusTone::Error);
                self.tray.set_tooltip(&format!("{APP_NAME} - エラー"));
                self.notify_if_hidden(APP_NAME, &self.status);
            }
        }
    }

    pub(super) fn on_translated(
        &mut self,
        kind: PendingKind,
        source: &str,
        output: &TranslationOutput,
    ) {
        self.last_truncated = output.truncated_sentences;
        self.last_glossary_missed = output.glossary_missed_sentences;
        self.last_changed_literals = output.changed_literal_sentences;
        self.replace_output(&output.text);
        match kind {
            PendingKind::Gui => {
                let (text, tone) = translation_done_status(output, false);
                self.set_status(text, tone);
            }
            PendingKind::Hotkey { snapshot } => self.write_back(&snapshot, output),
        }
        self.record_history(source, &output.text, output.direction);
        self.tray.set_tooltip(APP_NAME);
    }

    /// ホットキー翻訳の結果を、クリップボードが変わっていなければ書き戻す
    ///
    /// # Arguments
    /// * `snapshot` - 依頼時に読んだクリップボード
    /// * `output` - 翻訳結果
    pub(super) fn write_back(&mut self, snapshot: &ClipboardSnapshot, output: &TranslationOutput) {
        match clipboard::write_text_if_unchanged(snapshot, &output.text) {
            Ok(WriteBack::Written) => {
                let (text, tone) = translation_done_status(output, true);
                self.set_status(text, tone);
                if !self.shell.window_open && self.config.notify_hidden {
                    notify::show_translation_result(
                        &hotkey_done_toast_title(output),
                        &output.text,
                        self.config.notify_translation_text,
                    );
                }
            }
            Ok(WriteBack::SkippedChanged) => {
                self.set_status(skipped_write_back_status(output), StatusTone::Neutral);
                if !self.shell.window_open {
                    self.show_window();
                    if self.config.notify_hidden {
                        notify::show(APP_NAME, skipped_write_back_toast(output.is_truncated()));
                    }
                }
            }
            Err(error) => {
                self.set_status(error.to_string(), StatusTone::Error);
                self.notify_if_hidden(APP_NAME, &self.status);
            }
        }
    }

    // ======================================================================
    // モデル
    // ======================================================================

    /// モデルを切り替えられない理由を返す
    ///
    /// # Returns
    /// * `Option<&'static str>` - 切り替えられないならその理由
    pub(super) const fn model_switch_blocker(&self) -> Option<&'static str> {
        if self.model_refreshing {
            Some("モデルの再取得が終わってから切り替えてください")
        } else if self.file.is_running() {
            Some("ファイルの翻訳が終わってから切り替えてください")
        } else if self.updates.busy() {
            Some("更新処理が終わってから切り替えてください")
        } else {
            None
        }
    }

    // ======================================================================
    // モデルの再取得
    // ======================================================================

    /// 固定版モデルの再取得を翻訳スレッドへ依頼する
    ///
    /// 翻訳中なら取り消し、完了後に再取得する。再取得中は受け付けない
    pub(super) fn start_model_refresh(&mut self) {
        if self.model_refreshing {
            let message = "モデルの再取得はすでに実行中です";
            self.set_status(message, StatusTone::Busy);
            self.notify_if_hidden(APP_NAME, message);
            return;
        }
        if self.updates.busy() {
            let message = "更新処理の完了を待ってください";
            self.set_status(message, StatusTone::Busy);
            self.notify_if_hidden(APP_NAME, message);
            return;
        }
        if self.file.is_running() {
            let message = "ファイルを翻訳しています。完了するか取り消してから再取得してください";
            self.set_status(message, StatusTone::Busy);
            self.notify_if_hidden(APP_NAME, message);
            return;
        }
        if self.pending.is_some() {
            let message = "翻訳を取り消してからモデルを再取得します";
            self.follow_up = FollowUp::Refresh;
            self.cancel_in_flight();
            self.set_status(message, StatusTone::Busy);
            self.notify_if_hidden(APP_NAME, message);
            return;
        }
        self.begin_model_refresh();
    }

    pub(super) fn begin_model_refresh(&mut self) {
        self.follow_up = FollowUp::Idle;
        self.model_refreshing = true;
        self.fetch_percent = Some(0);
        self.set_status("モデルを再取得しています…", StatusTone::Busy);
        self.engine.refresh_models();
    }

    /// 進行中のモデル取得を中断する。部分ファイルは残る
    pub(super) fn cancel_model_fetch(&mut self) {
        if self.fetch_percent.is_none() && !self.model_refreshing {
            return;
        }
        self.engine.cancel_fetch();
        self.set_status("モデル取得を取り消しています…", StatusTone::Busy);
        self.tray.set_tooltip(&format!("{APP_NAME} - 取得を中止"));
    }

    /// 取得の終わりを反映する
    pub(super) fn end_fetch(&mut self) {
        self.model_refreshing = false;
        self.fetch_percent = None;
    }

    pub(super) fn set_resident(&mut self, resident: bool) {
        self.config.resident = resident;
        self.engine.set_resident(resident);
        self.persist_config();
    }

    // ======================================================================
    // エンジンイベント
    // ======================================================================

    pub(super) fn handle_engine_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                EngineEvent::Status { text, tone } => {
                    self.tray.set_tooltip(&format!("{APP_NAME} - {text}"));
                    self.set_status(text, StatusTone::from(tone));
                }
                EngineEvent::FetchProgress(progress) => {
                    // 取得開始の最初の進捗だけ開く (閉じた後に開き直さない)
                    let fetch_started = self.fetch_percent.is_none();
                    self.fetch_percent = Some(progress.overall_percent());
                    let text = progress.status_text();
                    self.tray.set_tooltip(&format!("{APP_NAME} - {text}"));
                    self.set_status(text, StatusTone::Busy);
                    if fetch_started && !self.shell.window_open {
                        self.show_window();
                    }
                }
                EngineEvent::FetchFinished => {
                    // 再取得は両方向の取得と読み込みが続くため、完了の通知まで表示を残す
                    if !self.model_refreshing {
                        self.fetch_percent = None;
                    }
                }
                EngineEvent::Ready => {
                    let refreshed = self.model_refreshing;
                    self.end_fetch();
                    self.tray.set_tooltip(APP_NAME);
                    if refreshed {
                        self.set_status("モデルを再取得しました", StatusTone::Ok);
                    } else {
                        self.set_status("準備完了", StatusTone::Ok);
                    }
                }
                EngineEvent::FetchCancelled => {
                    self.end_fetch();
                    self.tray.set_tooltip(APP_NAME);
                    let message = "モデル取得を取り消しました。再取得で続きから再開できます";
                    self.set_status(message, StatusTone::Neutral);
                    self.notify_if_hidden(APP_NAME, message);
                }
                EngineEvent::Failed(text) => {
                    self.end_fetch();
                    self.tray.set_tooltip(&format!("{APP_NAME} - エラー"));
                    self.set_status(text, StatusTone::Error);
                    self.notify_if_hidden(APP_NAME, &self.status);
                    if !self.shell.window_open {
                        self.show_window();
                    }
                }
            }
        }
    }
}
