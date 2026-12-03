//! 入力欄から決まる案内
//!
//! 自動判定の案内と長い文の注意を、方向と入力が変わったときだけ作り直す

use std::time::Instant;

use lokutrans::DirectionMode;

use super::Controller;
use crate::desktop::messages::{auto_detection_hint, input_length_risk_hint};
use crate::webui::view::target_name;

/// 入力欄から決まる案内
///
/// 作ったときの方向と入力を覚え、変わっていなければ使い回す
pub(super) struct InputHints {
    /// 作ったときの方向
    pub(super) direction: DirectionMode,
    /// 作ったときに多言語を訳せる系統だったか
    pub(super) multilingual: bool,
    /// 作ったときの入力
    pub(super) input: String,
    /// 訳し先の表示名
    pub(super) target_label: &'static str,
    /// 自動判定の案内
    pub(super) detection: Option<String>,
    /// 長い文の注意
    pub(super) length: Option<String>,
}

impl InputHints {
    /// 入力から案内を作る
    ///
    /// # Arguments
    /// * `direction` - 選んでいる翻訳方向
    /// * `input` - 入力欄の文字列
    ///
    /// # Returns
    /// * `Self` - 案内
    pub(super) fn compute(direction: DirectionMode, multilingual: bool, input: &str) -> Self {
        Self {
            direction,
            multilingual,
            input: input.to_owned(),
            target_label: target_name(direction, input, multilingual),
            detection: auto_detection_hint(direction, input, multilingual),
            length: input_length_risk_hint(input, multilingual),
        }
    }

    /// 同じ方向と入力から作った案内か
    ///
    /// # Arguments
    /// * `direction` - 選んでいる翻訳方向
    /// * `input` - 入力欄の文字列
    ///
    /// # Returns
    /// * `bool` - 使い回せるなら `true`
    pub(super) fn matches(
        &self,
        direction: DirectionMode,
        multilingual: bool,
        input: &str,
    ) -> bool {
        self.same_scope(direction, multilingual) && self.input == input
    }

    /// 同じ方向と系統の範囲で作った案内か
    pub(super) fn same_scope(&self, direction: DirectionMode, multilingual: bool) -> bool {
        self.direction == direction && self.multilingual == multilingual
    }
}

impl Controller {
    /// 入力欄から決まる案内を作り直す
    ///
    /// 全文の言語判定と文の走査は重いので、打鍵が続いている間は前の案内のまま待つ。
    /// 方向が変わったときは待たずに作り直す
    pub(super) fn refresh_hints(&mut self) {
        let multilingual = self.config.model.uses_llama();
        if self
            .hints
            .matches(self.config.direction, multilingual, &self.input)
        {
            self.typing_until = None;
            return;
        }
        let typing = self.typing_until.is_some_and(|due| Instant::now() < due);
        if typing && self.hints.same_scope(self.config.direction, multilingual) {
            return;
        }
        self.typing_until = None;
        self.hints = InputHints::compute(self.config.direction, multilingual, &self.input);
    }
}
