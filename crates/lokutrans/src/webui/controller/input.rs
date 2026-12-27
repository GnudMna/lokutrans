//! 入力欄・方向・モデルなど、画面からの個別の操作
//!
//! `apply` が受けた操作ごとの処理。翻訳の依頼と取り消し、ペイン間のコピー・貼り付け・入れ替えを扱う

use std::time::Instant;

use lokutrans::models::ModelFamily;
use lokutrans::{APP_NAME, DirectionMode, MAX_BEAM_SIZE, MIN_BEAM_SIZE};

use super::{Controller, FollowUp, HINT_DEBOUNCE, PendingKind};
use crate::desktop::clipboard;
use crate::desktop::status::StatusTone;
use crate::webui::view::beam_blocker;

impl Controller {
    // ======================================================================
    // 入力と翻訳方向
    // ======================================================================

    /// 入力欄の内容を受け取る
    ///
    /// 画面が持つ入力欄をそのまま写すだけなので、`input_rev` は進めない
    /// 案内の作り直しは打鍵が止まってからにする
    ///
    /// バックエンドが入力を書き換えた後に、書き換え前の画面から届いた古い送信は捨てる
    ///
    /// # Arguments
    /// * `text` - 入力欄の文字列
    /// * `input_rev` - 画面が最後に反映した `input_rev`
    pub(super) fn set_input(&mut self, text: String, input_rev: u64) {
        if input_rev != self.input_rev {
            return;
        }
        self.input = text;
        self.typing_until = Some(Instant::now() + HINT_DEBOUNCE);
    }

    /// 入力欄を翻訳する
    ///
    /// # Arguments
    /// * `text` - 入力欄の文字列 (画面からの最新)
    pub(super) fn translate_input(&mut self, text: String) {
        self.input.clone_from(&text);
        self.request_translate(PendingKind::Gui, text);
    }

    /// 方向を切り替えて保存する
    ///
    /// # Arguments
    /// * `mode` - 新しい方向
    pub(super) fn set_direction(&mut self, mode: DirectionMode) {
        if self.config.direction == mode {
            return;
        }
        self.config.direction = mode;
        self.persist_config();
    }

    /// beam 幅を切り替えて保存する
    ///
    /// 実行中の翻訳は変えず、次の依頼から効く。ファイル翻訳中は途中経過の条件とずれるため変えず、
    /// beam 幅を使わない Hy-MT3 を選んでいる間も変えない
    ///
    /// # Arguments
    /// * `beam_size` - 新しい beam 幅。範囲外は収める
    pub(super) fn set_beam_size(&mut self, beam_size: usize) {
        let beam_size = beam_size.clamp(MIN_BEAM_SIZE, MAX_BEAM_SIZE);
        if self.config.beam_size == beam_size
            || beam_blocker(self.config.model, self.file.is_running()).is_some()
        {
            return;
        }
        self.config.beam_size = beam_size;
        self.engine.set_beam_size(beam_size);
        self.persist_config();
    }

    /// モデルの系統を切り替えて保存する
    ///
    /// 訳している途中なら取り消す。切り替えた系統は次に訳すときに読み込み、未取得なら取得する
    ///
    /// # Arguments
    /// * `family` - 英日・日英で使う系統
    pub(super) fn set_model(&mut self, family: ModelFamily) {
        if self.config.model == family {
            return;
        }
        if let Some(message) = self.model_switch_blocker() {
            self.set_status(message, StatusTone::Busy);
            return;
        }
        self.cancel_translate();
        self.config.model = family;
        self.engine.set_model(family);
        // 英語と日本語だけを訳す系統へ戻したら、ほかの言語を含む方向は使えないので直す
        let narrowed = !family.uses_llama() && self.config.direction.is_multilingual();
        if narrowed {
            self.config.direction = self.config.direction.bilingual();
        }
        let saved = self.persist_config();
        // 書き込みの失敗は報告済み。壊れて保存を禁じているときだけ、切り替えの結果を伝える
        if !saved && self.persist.config {
            return;
        }
        let note = match (saved, narrowed) {
            (true, false) => "",
            (true, true) => {
                "。英語・日本語以外の言語は Hy-MT3 だけが訳せるため、翻訳方向を自動に戻しました"
            }
            (false, _) => "。設定ファイルが壊れているため、この切り替えは保存されません",
        };
        self.set_status(
            format!(
                "翻訳モデルを {} に切り替えました。次に訳すときに読み込みます{note}",
                family.label()
            ),
            StatusTone::Ok,
        );
    }

    // ======================================================================
    // 出力欄と入力欄の操作
    // ======================================================================

    /// 出力をクリップボードへコピーする
    pub(super) fn copy_output(&mut self) {
        if self.output.is_empty() {
            return;
        }
        match clipboard::write_text(&self.output) {
            Ok(()) => {
                self.copy_count += 1;
                self.set_status("出力をコピーしました", StatusTone::Ok);
            }
            Err(error) => self.set_status(error.to_string(), StatusTone::Error),
        }
    }

    /// クリップボードの文字を入力欄へ入れる
    pub(super) fn paste_input(&mut self) {
        match clipboard::read_text() {
            Ok(text) => {
                self.replace_input(text);
                self.set_status("クリップボードから貼り付けました", StatusTone::Neutral);
            }
            Err(error) => self.set_status(error.to_string(), StatusTone::Error),
        }
    }

    /// 入力欄と出力欄を空にする
    ///
    /// 訳している途中は、あとから届く結果が空の欄へ戻るため何もしない
    pub(super) fn clear_panes(&mut self) {
        if self.reject_while_translating() {
            return;
        }
        self.replace_input(String::new());
        self.clear_output_pane();
        self.set_status("入力と翻訳結果を消しました", StatusTone::Neutral);
    }

    /// 入力と出力を入れ替える
    ///
    /// 固定方向なら向きも反転する。訳している途中は出力欄が空のため何もしない
    pub(super) fn swap_sides(&mut self) {
        if self.reject_while_translating() {
            return;
        }
        let output = std::mem::take(&mut self.output);
        self.output = std::mem::replace(&mut self.input, output);
        self.input_rev += 1;
        self.output_rev += 1;
        if let Some(direction) = self.config.direction.fixed() {
            self.set_direction(direction.opposite().as_mode());
        }
        self.last_truncated = 0;
        self.last_glossary_missed = 0;
        self.last_changed_literals = 0;
        self.set_status("入力と出力を入れ替えました", StatusTone::Neutral);
    }

    // ======================================================================
    // 翻訳の制御
    // ======================================================================

    /// 訳している途中なら、欄を書き換える操作を断って伝える
    ///
    /// # Returns
    /// * `bool` - 断った場合は `true`
    pub(super) fn reject_while_translating(&mut self) -> bool {
        if self.pending.is_none() {
            return false;
        }
        self.set_status(
            "翻訳中は操作できません。終わるか取り消してから行ってください",
            StatusTone::Busy,
        );
        true
    }

    /// 進行中の翻訳を取り消し、待ちも捨てる
    pub(super) fn cancel_translate(&mut self) {
        // 取り消しはすでに依頼済み。`Refresh` を `Discard` で上書きせず再取得へ進ませる
        if self.pending.is_none() || matches!(self.follow_up, FollowUp::Refresh) {
            return;
        }
        self.follow_up = FollowUp::Discard;
        self.cancel_in_flight();
        self.set_status("翻訳を取り消しています…", StatusTone::Busy);
        self.tray.set_tooltip(&format!("{APP_NAME} - 取り消し中"));
    }
}
