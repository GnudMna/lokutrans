//! 画面とトレイへ送る状態の組み立て

use super::Controller;
use crate::desktop::tray::{ModelMenuState, TrayState};
use crate::desktop::update::UpdateSummary;
use crate::webui::view::{
    BannerTone, BannerView, FileContext, FileView, StatusView, ViewState, WorkspaceMode,
    beam_blocker, beam_options, file_footer_hint, file_view, footer_hint, language_select,
    model_options, persist_blocked_banner,
};

impl Controller {
    /// トレイメニューへ映す状態を組み立てる
    ///
    /// # Returns
    /// * `TrayState` - 現在の状態
    pub(super) fn tray_state(&self) -> TrayState {
        TrayState {
            direction: self.config.direction,
            model: ModelMenuState {
                family: self.config.model,
                switchable: self.model_switch_blocker().is_none(),
                resident: self.config.resident,
                fetching: self.model_refreshing || self.fetch_percent.is_some(),
            },
            file_running: self.file.is_running(),
            update_available: match self.updates.summary() {
                UpdateSummary::Available(version) => Some(version),
                _ => None,
            },
        }
    }

    /// 画面へ送る状態を組み立てる
    ///
    /// # Returns
    /// * `ViewState` - 現在の状態
    pub(super) fn view(&self) -> ViewState {
        let mut banners = Vec::new();
        if !self.tray.is_available() {
            banners.push(BannerView {
                tone: BannerTone::Error,
                text: "トレイを作成できませんでした。ウィンドウを閉じると終了します。ショートカットは使えます"
                    .to_owned(),
            });
        }
        if !self.engine_available {
            banners.push(BannerView {
                tone: BannerTone::Error,
                text: "翻訳エンジンを起動できませんでした。翻訳は使えません".to_owned(),
            });
        }
        if let Some(text) = persist_blocked_banner(
            self.persist.config,
            self.persist.glossary,
            self.persist.history,
        ) {
            banners.push(BannerView {
                tone: BannerTone::Error,
                text,
            });
        }
        if self.fetch_percent.is_some() {
            banners.push(BannerView {
                tone: BannerTone::Info,
                text: "Hugging Face から固定版を取得しています。中断はトレイの「モデル」→「取得を中止」です。完了後の推論はオフラインです。途中で切れても「再取得」で続きから再開できます"
                    .to_owned(),
            });
        }
        let translating = self.pending.is_some();
        let file_running = self.file.is_running();
        let footer_hint = match self.workspace {
            WorkspaceMode::File => {
                file_footer_hint(file_running, translating, self.file.can_resume()).to_owned()
            }
            WorkspaceMode::Text if file_running => {
                "ファイル翻訳が終わるまで、テキストは翻訳できません".to_owned()
            }
            WorkspaceMode::Text => {
                footer_hint(translating, &self.config.hotkeys.translate.to_string())
            }
            WorkspaceMode::History | WorkspaceMode::Glossary | WorkspaceMode::Settings => {
                String::new()
            }
        };
        ViewState {
            theme: self.config.color_scheme,
            font_scale: self.config.font_scale.multiplier(),
            workspace: self.workspace,
            status: StatusView {
                text: self.status.clone(),
                tone: self.status_tone,
            },
            banners,
            fetch_percent: self.fetch_percent,
            languages: language_select(
                self.config.direction,
                self.config.model.uses_llama(),
                self.hints.target_label,
            ),
            // 画面は `input_rev` が変わったときしか読まないので、それ以外は全文を載せない
            input: self
                .published
                .as_ref()
                .is_none_or(|sent| sent.input_rev != self.input_rev)
                .then(|| self.input.clone()),
            input_rev: self.input_rev,
            // 入力欄と同じく、版が進んだときしか全文を載せない
            output: self
                .published
                .as_ref()
                .is_none_or(|sent| sent.output_rev != self.output_rev)
                .then(|| self.output.clone()),
            output_rev: self.output_rev,
            truncated: self.last_truncated,
            glossary_missed: self.last_glossary_missed,
            changed_literals: self.last_changed_literals,
            detection_hint: self.hints.detection.clone(),
            length_hint: self.hints.length.clone(),
            translating,
            text_blocker: self.text_translate_blocker(),
            engine_available: self.engine_available,
            beam_size: self.config.beam_size,
            beam_blocker: beam_blocker(self.config.model, file_running),
            beam_options: beam_options(),
            model: self.config.model,
            model_options: model_options(),
            model_blocker: self.model_switch_blocker(),
            footer_hint,
            copy_count: self.copy_count,
            file_running,
            file: self.file_page(),
            history: (self.workspace == WorkspaceMode::History).then(|| self.history_page()),
            glossary: (self.workspace == WorkspaceMode::Glossary).then(|| self.glossary_page()),
            settings: (self.workspace == WorkspaceMode::Settings).then(|| self.settings_page()),
        }
    }

    /// ファイル翻訳の画面の状態を組み立てる
    ///
    /// 保存先の確認はファイルを調べるので、ネットワークドライブで他の画面の操作が
    /// 止まらないよう、開いているときだけ組み立てる
    ///
    /// # Returns
    /// * `Option<FileView>` - ファイル翻訳の画面を開いていなければ `None`
    fn file_page(&self) -> Option<FileView> {
        (self.workspace == WorkspaceMode::File).then(|| {
            file_view(&FileContext {
                session: &self.file,
                config: &self.config,
                blocker: self.file_translate_blocker(),
                drop_hover: self.drop_hover,
            })
        })
    }
}
