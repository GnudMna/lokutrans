//! ファイル翻訳の画面
//!
//! 選択・ジョブ・文言は `desktop::file` に置き、ここではドロップ・ダイアログ・
//! ステータス・トレイ・通知へつなぐ

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lokutrans::documents;
use lokutrans::resume::ResumePolicy;
use lokutrans::{APP_NAME, FileLayout, FileOutputMode};

use super::Controller;
use crate::desktop::file::{FilePoll, FileStatus, pick_output_dir};
use crate::desktop::status::StatusTone;
use crate::webui::FileDrop;
use crate::webui::view::WorkspaceMode;

impl Controller {
    // ======================================================================
    // 作業領域と入力
    // ======================================================================

    /// 翻訳ウィンドウへのファイルのドラッグを受ける
    ///
    /// 落とされたファイルはファイル翻訳の一覧へ加える
    ///
    /// # Arguments
    /// * `drop` - 重ね始め・離れた・落とされた
    pub(in crate::webui) fn file_drop(&mut self, drop: FileDrop) {
        match drop {
            FileDrop::Hover(hover) => {
                self.drop_hover = hover;
                if hover {
                    self.set_workspace(WorkspaceMode::File);
                }
            }
            FileDrop::Dropped(paths) => {
                self.drop_hover = false;
                self.add_files(paths);
            }
        }
    }

    /// ファイル選択ダイアログで訳すファイルを選ぶ
    ///
    /// ダイアログを閉じるまでイベントループは止まる
    pub(super) fn pick_files(&mut self) {
        if self.file.is_running() {
            return;
        }
        if let Some(paths) = self.file.ask_files() {
            self.add_files(paths);
        }
    }

    /// 訳すファイルを一覧へ加え、ファイル翻訳の作業領域へ切り替える
    ///
    /// # Arguments
    /// * `paths` - 選ばれた、またはドロップされたファイル
    fn add_files(&mut self, paths: Vec<PathBuf>) {
        self.set_workspace(WorkspaceMode::File);
        let (message, tone) = self.file.add_inputs(paths);
        self.set_status(message, tone);
    }

    /// 一覧から 1 つのファイルを外す
    ///
    /// 画面が見ていたパスと一覧が食い違うときは外さない
    ///
    /// # Arguments
    /// * `index` - 一覧での位置
    /// * `path` - 画面が見ていたパス
    pub(super) fn remove_file(&mut self, index: usize, path: &str) {
        let listed = self
            .file
            .inputs
            .get(index)
            .is_some_and(|input| input.display().to_string() == path);
        if listed {
            self.file.remove_input(index);
        }
    }

    /// 出力形式を変えて保存する
    ///
    /// # Arguments
    /// * `layout` - 出力形式
    pub(super) fn set_file_layout(&mut self, layout: FileLayout) {
        if self.config.file_layout == layout || self.file.is_running() {
            return;
        }
        self.config.file_layout = layout;
        self.persist_config();
    }

    /// 保存先の決め方を変えて保存する
    ///
    /// # Arguments
    /// * `output` - 保存先の決め方
    pub(super) fn set_file_output(&mut self, output: FileOutputMode) {
        if self.config.file_output == output || self.file.is_running() {
            return;
        }
        self.config.file_output = output;
        self.persist_config();
    }

    /// 「指定したフォルダ」で保存するフォルダを選び、保存する
    ///
    /// 取り消したときは今の選択を変えない
    pub(super) fn pick_output_folder(&mut self) {
        if self.file.is_running() {
            return;
        }
        let Some(dir) = pick_output_dir(&self.config, &self.file.inputs) else {
            return;
        };
        self.config.file_output_dir = Some(dir);
        self.persist_config();
    }

    // ======================================================================
    // ジョブ
    // ======================================================================

    /// ファイル翻訳を始められない理由を返す
    ///
    /// # Returns
    /// * `Option<&'static str>` - 始められるなら `None`
    pub(super) const fn file_translate_blocker(&self) -> Option<&'static str> {
        if self.file.is_running() {
            Some("ファイルを翻訳しています")
        } else if self.updates.busy() {
            Some("更新処理の完了を待ってください")
        } else if self.pending.is_some() {
            Some("テキストを翻訳しています。完了してからファイルを翻訳してください")
        } else if self.model_refreshing {
            Some("モデルを再取得しています。完了を待ってください")
        } else if !self.engine_available {
            Some("翻訳エンジンを起動できなかったため翻訳できません")
        } else {
            None
        }
    }

    /// 選んだファイルの翻訳を始める
    ///
    /// # Arguments
    /// * `fresh` - 途中経過を捨てて最初から訳すか。`false` なら途中経過があれば続きから訳す
    pub(super) fn start_file_translate(&mut self, fresh: bool) {
        if self.file.inputs.is_empty() {
            self.set_status("翻訳するファイルを選んでください", StatusTone::Neutral);
            return;
        }
        if let Some(message) = self.file_translate_blocker() {
            self.set_status(message, StatusTone::Busy);
            return;
        }
        let policy = if fresh {
            ResumePolicy::Fresh
        } else {
            self.file.main_policy()
        };
        let wake = Arc::clone(&self.wake);
        if let Err(message) = self.file.start(
            &self.config,
            policy,
            &self.engine,
            &self.glossary,
            move || wake(),
        ) {
            self.set_status(message, StatusTone::Error);
            return;
        }
        self.set_status(self.file.label(), StatusTone::Busy);
        self.tray
            .set_tooltip(&format!("{APP_NAME} - ファイルを翻訳中"));
    }

    /// 進行中のファイル翻訳を取り消す
    pub(super) fn cancel_file_translate(&mut self) {
        if self.file.cancel() {
            self.set_status("ファイル翻訳を取り消しています…", StatusTone::Busy);
        }
    }

    /// ファイル翻訳スレッドの知らせを受け取り、ステータスと通知へ出す
    pub(super) fn handle_file_job(&mut self) {
        match self.file.poll() {
            FilePoll::Idle => {}
            FilePoll::Progress(label) => self.set_status(label, StatusTone::Busy),
            FilePoll::Finished { message, tone } => {
                // 結果より前に送られた通知を先に反映し、後から結果の表示を上書きさせない
                self.handle_engine_events();
                if self.workspace == WorkspaceMode::Settings {
                    self.refresh_checkpoints();
                }
                self.tray.set_tooltip(APP_NAME);
                self.set_status(&message, tone);
                if tone != StatusTone::Neutral {
                    self.notify_if_hidden(APP_NAME, &message);
                }
            }
        }
    }

    // ======================================================================
    // 結果
    // ======================================================================

    /// 訳したファイルを関連付けられたアプリで開く
    ///
    /// # Arguments
    /// * `path` - 結果に載っている保存したファイル
    pub(super) fn open_output(&mut self, path: &str) {
        let Some(path) = self.saved_output(path) else {
            return;
        };
        if let Err(error) = documents::open_file(&path) {
            self.set_status(
                format!("ファイルを開けませんでした: {error}"),
                StatusTone::Error,
            );
        }
    }

    /// 訳したファイルをエクスプローラーで表示する
    ///
    /// # Arguments
    /// * `path` - 結果に載っている保存したファイル
    pub(super) fn reveal_output(&mut self, path: &str) {
        let Some(path) = self.saved_output(path) else {
            return;
        };
        if let Err(error) = documents::reveal_file(&path) {
            self.set_status(
                format!("フォルダを開けませんでした: {error}"),
                StatusTone::Error,
            );
        }
    }

    /// 画面から届いたパスが、今回保存したファイルなら返す
    ///
    /// 画面からは任意のパスを開かせない
    ///
    /// # Arguments
    /// * `path` - 画面が示したパス
    ///
    /// # Returns
    /// * `Option<PathBuf>` - 結果に載っていれば `Some`
    fn saved_output(&self, path: &str) -> Option<PathBuf> {
        self.file
            .results
            .iter()
            .filter_map(|status| match status {
                FileStatus::Done(summary) => Some(summary.outputs()),
                FileStatus::Failed(_) | FileStatus::Cancelled => None,
            })
            .flatten()
            .find(|output| output.display().to_string() == path)
            .map(|output| Path::to_path_buf(output))
    }
}
