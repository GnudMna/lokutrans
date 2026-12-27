//! 設定画面
//!
//! 一般・表示・モデル・途中経過・ホットキー・更新・情報を変える
//! ここは値の変更と保存、ホットキーのキー入力待ちを扱う

use std::sync::Arc;

use lokutrans::documents::{self, BundledDocument};
use lokutrans::hotkey::{HotkeyConfig, HotkeySpec};
use lokutrans::resume;
use lokutrans::{APP_NAME, ColorScheme, FontScale, current_unix_secs};

use super::Controller;
use crate::desktop::hotkey::HotkeySlot;
use crate::desktop::hotkey_change::{apply_hotkey_config, hotkeys_with_assignment};
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::webui::view::{
    ExternalLink, ScanState, SettingToggle, SettingsContext, SettingsView, settings_view,
};

// ======================================================================
// 定数
// ======================================================================

/// ファイル翻訳中に途中経過を消そうとしたときの案内
const CHECKPOINT_BUSY: &str = "ファイルの翻訳中は途中経過を消せません";

impl Controller {
    // ======================================================================
    // 画面への反映
    // ======================================================================

    /// 設定画面の状態を組み立てる
    ///
    /// # Returns
    /// * `SettingsView` - 画面へ送る状態
    pub(super) fn settings_page(&self) -> SettingsView {
        let fetching = self.model_refreshing || self.fetch_percent.is_some();
        let update = self.updates.summary();
        settings_view(
            &self.config,
            SettingsContext {
                persistable: self.persist.config,
                message: self.settings_message.as_deref(),
                model_blocker: self.model_switch_blocker(),
                fetching,
                checkpoints: &self.file.checkpoints,
                checkpoint_scan: if self.file.checkpoint_scan.is_running() {
                    ScanState::Running
                } else {
                    ScanState::Idle
                },
                file_running: self.file.is_running(),
                capturing: self.hotkeys.capturing,
                now_unix: current_unix_secs(),
                update: &update,
            },
        )
    }

    // ======================================================================
    // 項目の変更
    // ======================================================================

    /// 項目をオン・オフして保存する
    ///
    /// # Arguments
    /// * `toggle` - 項目
    /// * `enabled` - オンにするか
    pub(super) fn set_toggle(&mut self, toggle: SettingToggle, enabled: bool) {
        match toggle {
            SettingToggle::StartOnLogin => {
                self.set_start_on_login(enabled);
                return;
            }
            SettingToggle::Resident => {
                self.set_resident(enabled);
                return;
            }
            SettingToggle::StartHidden => self.config.start_hidden = enabled,
            SettingToggle::NotifyHidden => self.config.notify_hidden = enabled,
            SettingToggle::NotifyTranslationText => {
                self.config.notify_translation_text = enabled;
            }
            SettingToggle::RecordHistory => self.config.record_history = enabled,
            SettingToggle::CheckUpdatesOnStart => self.config.check_updates_on_start = enabled,
        }
        self.persist_config();
    }

    /// 配色を切り替えて保存し、翻訳ウィンドウへ反映する
    ///
    /// # Arguments
    /// * `scheme` - 新しい配色
    pub(super) fn set_color_scheme(&mut self, scheme: ColorScheme) {
        if self.config.color_scheme == scheme {
            return;
        }
        self.config.color_scheme = scheme;
        self.host.set_color_scheme(scheme);
        self.persist_config();
    }

    /// 文字サイズを切り替えて保存する
    ///
    /// # Arguments
    /// * `size` - 新しい文字サイズ
    pub(super) fn set_font_size(&mut self, size: FontScale) {
        if self.config.font_scale == size {
            return;
        }
        self.config.font_scale = size;
        self.persist_config();
    }

    /// ログイン時起動をレジストリへ反映し、設定へ残す
    ///
    /// 失敗時は設定を変えず、設定画面へ理由を出す
    ///
    /// # Arguments
    /// * `enabled` - ログイン時に起動するか
    fn set_start_on_login(&mut self, enabled: bool) {
        match lokutrans::autostart::set_enabled(enabled) {
            Ok(()) => {
                self.config.start_on_login = enabled;
                if !self.persist_config() {
                    return;
                }
                let message = if enabled {
                    "Windows のログイン時に起動するようにしました"
                } else {
                    "ログイン時の自動起動をやめました"
                };
                self.settings_message = Some(message.to_owned());
                self.set_status(message, StatusTone::Ok);
            }
            Err(error) => {
                log::error!("{error}");
                self.settings_message = Some(error.to_string());
                self.set_status(
                    "ログイン時の自動起動を変更できませんでした",
                    StatusTone::Error,
                );
            }
        }
    }

    // ======================================================================
    // 途中経過
    // ======================================================================

    /// 残っている途中経過を読み直す
    ///
    /// 一覧は別スレッドで読み、`handle_checkpoint_scan` で受け取る
    /// 選んだファイルのうち途中経過が残っているものも調べ直す
    pub(super) fn refresh_checkpoints(&mut self) {
        let wake = Arc::clone(&self.wake);
        self.file
            .checkpoint_scan
            .request(resume::default_dir(), move || wake());
        self.file.refresh_resumable();
    }

    /// 読み終えた途中経過の一覧を受け取る
    pub(super) fn handle_checkpoint_scan(&mut self) {
        if let Some(list) = self.file.checkpoint_scan.poll() {
            self.file.checkpoints = list;
        }
    }

    /// 途中経過を 1 つ消す
    ///
    /// 一覧に載っていないファイルは消さない。ファイル翻訳中は書き出し中の途中経過と食い違うため消さない
    ///
    /// # Arguments
    /// * `path` - 消す途中経過 (`CheckpointInfo::path` の表示)
    pub(super) fn remove_checkpoint(&mut self, path: &str) {
        if self.file.is_running() {
            self.settings_message = Some(CHECKPOINT_BUSY.to_owned());
            return;
        }
        let Some(path) = self
            .file
            .checkpoints
            .iter()
            .map(|info| info.path.clone())
            .find(|candidate| candidate.display().to_string() == path)
        else {
            self.settings_message =
                Some("途中経過が変わったため消しませんでした。もう一度選んでください".to_owned());
            self.refresh_checkpoints();
            return;
        };
        match resume::remove_checkpoint(&resume::default_dir(), &path) {
            Ok(()) => {
                self.file.forget_checkpoint(&path);
                self.settings_message = Some("途中経過を消しました".to_owned());
            }
            Err(error) => {
                log::warn!("途中経過を消せませんでした: {error}");
                self.settings_message = Some(format!("途中経過を消せませんでした: {error}"));
            }
        }
        self.refresh_checkpoints();
    }

    /// 途中経過をすべて消す
    ///
    /// ファイル翻訳中は書き出し中の途中経過と食い違うため消さない
    pub(super) fn remove_all_checkpoints(&mut self) {
        if self.file.is_running() {
            self.settings_message = Some(CHECKPOINT_BUSY.to_owned());
            return;
        }
        let message = match resume::remove_all_checkpoints(&resume::default_dir()) {
            Ok(count) => {
                self.file.forget_all_checkpoints();
                format!("途中経過を {count} 件消しました")
            }
            Err(error) => {
                log::warn!("途中経過を消せませんでした: {error}");
                format!("途中経過の一部を消せませんでした: {error}")
            }
        };
        self.settings_message = Some(message);
        self.refresh_checkpoints();
    }

    // ======================================================================
    // ホットキー
    // ======================================================================

    /// ホットキーのキー入力を待つ。待っている間はグローバルホットキーを処理しない
    ///
    /// # Arguments
    /// * `slot` - 割り当てを変える枠
    pub(super) fn start_hotkey_capture(&mut self, slot: HotkeySlot) {
        self.hotkeys.capturing = Some(slot);
        self.settings_message = Some(format!(
            "{} のキーを押してください (Esc で取消)",
            slot.label()
        ));
    }

    /// ホットキーのキー入力待ちをやめる
    pub(super) fn cancel_hotkey_capture(&mut self) {
        if self.hotkeys.capturing.take().is_some() {
            self.settings_message = Some("割り当てを取り消しました".to_owned());
        }
    }

    /// 押されたキーをホットキーに割り当てる
    ///
    /// 割り当てられないキー (テンキーなど) は無視して待ち続ける
    ///
    /// # Arguments
    /// * `slot` - 割り当てを変える枠
    /// * `keys` - 押されたキー (`Ctrl+Alt+KeyT` など)
    pub(super) fn assign_hotkey(&mut self, slot: HotkeySlot, keys: &str) {
        if self.hotkeys.capturing != Some(slot) {
            return;
        }
        let spec = match keys.parse::<HotkeySpec>() {
            Ok(spec) => spec,
            Err(error) => {
                log::debug!("割り当てられないキーを無視しました: {error}");
                return;
            }
        };
        self.hotkeys.capturing = None;
        match hotkeys_with_assignment(self.config.hotkeys, slot, spec) {
            Ok(next) => self.apply_hotkeys(next),
            Err(rejection) => {
                self.settings_message = Some(rejection.message);
                self.set_status(rejection.status, StatusTone::Error);
            }
        }
    }

    /// ホットキーを既定に戻す
    pub(super) fn reset_hotkeys(&mut self) {
        self.hotkeys.capturing = None;
        self.apply_hotkeys(HotkeyConfig::default());
    }

    /// ホットキーを登録し直して保存する
    ///
    /// 登録できなかった枠は元の割り当てへ戻し、理由を設定画面と通知へ出す
    ///
    /// # Arguments
    /// * `requested` - 新しい割り当て
    fn apply_hotkeys(&mut self, requested: HotkeyConfig) {
        let previous = self.config.hotkeys;
        let Some(change) = apply_hotkey_config(&mut self.hotkeys, previous, requested) else {
            self.settings_message =
                Some("ホットキーを初期化できていないため、割り当てを変更できません".to_owned());
            self.set_status("ホットキーを変更できませんでした", StatusTone::Error);
            return;
        };
        self.config.hotkeys = change.config;
        self.tray.sync_hotkey_labels(&self.config.hotkeys);
        let saved = self.persist_config();

        let Some(message) = change.failure else {
            if saved {
                self.settings_message = Some("ホットキーを更新しました".to_owned());
                self.set_status("ホットキーを更新しました", StatusTone::Ok);
            }
            return;
        };
        log::error!("{message}");
        self.settings_message = Some(message.clone());
        self.set_status("ホットキーの一部を登録できませんでした", StatusTone::Error);
        if self.config.notify_hidden {
            notify::show(APP_NAME, &message);
        }
    }

    // ======================================================================
    // 情報
    // ======================================================================

    /// 同梱文書を開く
    ///
    /// # Arguments
    /// * `document` - 開く文書
    pub(super) fn open_document(&mut self, document: BundledDocument) {
        let Some(path) = document.locate() else {
            self.settings_message = Some(
                "このビルドには同梱されていません (インストール版・ポータブル版に含まれます)"
                    .to_owned(),
            );
            return;
        };
        if let Err(error) = document.open(&path) {
            log::warn!("同梱文書を開けません ({}): {error}", path.display());
            self.settings_message = Some(format!("文書を開けませんでした: {error}"));
        }
    }

    /// 外部のページをブラウザで開く
    ///
    /// # Arguments
    /// * `link` - 開くページ
    pub(super) fn open_link(&mut self, link: ExternalLink) {
        let url = link.url();
        if let Err(error) = documents::open_web_page(&url) {
            log::warn!("ページを開けません ({url}): {error}");
            self.settings_message = Some(format!("ページを開けませんでした: {error}"));
        }
    }
}
