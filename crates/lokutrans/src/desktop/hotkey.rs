//! グローバルホットキー
//!
//! 設定のショートカットを登録し、受信イベントを判定する

use std::sync::mpsc::Receiver;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use lokutrans::hotkey::{HotkeyConfig, HotkeySpec};
use lokutrans::{Error, HotkeyError};
use serde::{Deserialize, Serialize};

/// 登録済みホットキーと受信口
pub(crate) struct HotkeySession {
    /// ドロップまで登録を維持するマネージャ
    pub manager: Option<GlobalHotKeyManager>,
    /// 解除用の登録済みホットキー
    pub registered: RegisteredHotkeys,
    /// イベント照合用の ID
    pub ids: HotkeyIds,
    events: Receiver<GlobalHotKeyEvent>,
    /// 設定画面で割り当て待ちの操作
    pub capturing: Option<HotkeySlot>,
}

/// 1 フレーム分のホットキー操作
#[derive(Clone, Copy, Default)]
pub(crate) struct HotkeyPoll {
    /// クリップボード翻訳
    pub translate: bool,
    /// 翻訳ウィンドウを開く
    pub open: bool,
    /// 終了
    pub quit: bool,
}

impl HotkeySession {
    /// 登録結果と受信口からセッションを作る
    ///
    /// # Arguments
    /// * `manager` - ホットキーマネージャ
    /// * `registered` - 登録済みホットキー
    /// * `ids` - 照合用 ID
    /// * `events` - 押下イベント
    ///
    /// # Returns
    /// * `Self` - ホットキーセッション
    pub(crate) fn new(
        manager: Option<GlobalHotKeyManager>,
        registered: RegisteredHotkeys,
        ids: HotkeyIds,
        events: Receiver<GlobalHotKeyEvent>,
    ) -> Self {
        Self {
            manager,
            registered,
            ids,
            events,
            capturing: None,
        }
    }

    /// 押下イベントを吸い上げる
    ///
    /// 割り当て待ちのあいだは捨てる
    ///
    /// # Returns
    /// * `HotkeyPoll` - このフレームの操作
    pub(crate) fn poll(&mut self) -> HotkeyPoll {
        if self.capturing.is_some() {
            while self.events.try_recv().is_ok() {}
            return HotkeyPoll::default();
        }

        let mut poll = HotkeyPoll::default();
        while let Ok(event) = self.events.try_recv() {
            match action_from_event(&self.ids, event) {
                Some(HotkeyAction::Translate) => poll.translate = true,
                Some(HotkeyAction::Open) => poll.open = true,
                Some(HotkeyAction::Quit) => poll.quit = true,
                None => {}
            }
        }
        poll
    }
}

/// 登録したホットキーの ID
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotkeyIds {
    /// クリップボード翻訳
    pub translate: Option<u32>,
    /// 翻訳ウィンドウを開く
    pub open: Option<u32>,
    /// アプリを終了する
    pub quit: Option<u32>,
}

impl HotkeyIds {
    /// 1 つも登録できていないか
    ///
    /// # Arguments
    /// * `self` - 登録結果
    ///
    /// # Returns
    /// * `bool` - すべて未登録なら `true`
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.translate.is_none() && self.open.is_none() && self.quit.is_none()
    }
}

/// 登録済みの `HotKey` (再登録時の解除に使う)
#[derive(Clone, Copy, Debug, Default)]
pub struct RegisteredHotkeys {
    /// クリップボード翻訳
    pub translate: Option<HotKey>,
    /// 翻訳ウィンドウを開く
    pub open: Option<HotKey>,
    /// アプリを終了する
    pub quit: Option<HotKey>,
}

impl RegisteredHotkeys {
    /// 登録できた ID を返す
    ///
    /// # Arguments
    /// * `self` - 登録済みホットキー
    ///
    /// # Returns
    /// * `HotkeyIds` - 各操作の ID
    #[must_use]
    pub fn ids(self) -> HotkeyIds {
        HotkeyIds {
            translate: self.translate.map(|hotkey| hotkey.id()),
            open: self.open.map(|hotkey| hotkey.id()),
            quit: self.quit.map(|hotkey| hotkey.id()),
        }
    }

    fn list(self) -> Vec<HotKey> {
        [self.translate, self.open, self.quit]
            .into_iter()
            .flatten()
            .collect()
    }
}

/// 受信したホットキーが対応する操作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    /// クリップボードを翻訳して書き戻す
    Translate,
    /// 翻訳ウィンドウを前面に出す
    Open,
    /// アプリを終了する
    Quit,
}

/// 設定画面で割り当てを変えようとしている操作
///
/// 画面とは `translate` / `open` / `quit` の名前でやり取りする
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HotkeySlot {
    /// クリップボード翻訳
    Translate,
    /// 翻訳ウィンドウを開く
    Open,
    /// アプリを終了する
    Quit,
}

impl HotkeySlot {
    /// 操作の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 割り当て対象
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの名前
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Translate => "クリップボード翻訳",
            Self::Open => "翻訳ウィンドウを開く",
            Self::Quit => "アプリを終了する",
        }
    }

    /// この操作の既定ショートカットを返す
    ///
    /// # Arguments
    /// * `self` - 割り当て対象
    ///
    /// # Returns
    /// * `HotkeySpec` - 既定
    #[must_use]
    pub const fn default_spec(self) -> HotkeySpec {
        match self {
            Self::Translate => HotkeySpec::translate_default(),
            Self::Open => HotkeySpec::open_default(),
            Self::Quit => HotkeySpec::quit_default(),
        }
    }

    /// 設定からこの操作のショートカットを取る
    ///
    /// # Arguments
    /// * `self` - 割り当て対象
    /// * `config` - ホットキー設定
    ///
    /// # Returns
    /// * `HotkeySpec` - 割り当て
    #[must_use]
    pub const fn get(self, config: &HotkeyConfig) -> HotkeySpec {
        match self {
            Self::Translate => config.translate,
            Self::Open => config.open,
            Self::Quit => config.quit,
        }
    }

    /// 設定のこの操作へショートカットを書く
    ///
    /// # Arguments
    /// * `self` - 割り当て対象
    /// * `config` - 書き込む設定
    /// * `spec` - 新しいショートカット
    pub const fn set(self, config: &mut HotkeyConfig, spec: HotkeySpec) {
        match self {
            Self::Translate => config.translate = spec,
            Self::Open => config.open = spec,
            Self::Quit => config.quit = spec,
        }
    }
}

/// ホットキーの登録結果
pub struct HotkeyRegistration {
    /// ドロップまで登録を維持するマネージャ
    pub manager: GlobalHotKeyManager,
    /// 登録できたホットキー
    pub registered: RegisteredHotkeys,
    /// 個別登録の失敗メッセージ
    pub errors: Vec<String>,
}

/// グローバルホットキーを登録する
///
/// 個別の登録に失敗しても他は続行する
///
/// # Arguments
/// * `config` - 登録するショートカット
///
/// # Returns
/// * `Result<HotkeyRegistration, Error>` - マネージャと登録できた ID
///
/// # Errors
/// ホットキーマネージャの作成に失敗した場合
pub fn register(config: &HotkeyConfig) -> Result<HotkeyRegistration, Error> {
    let manager =
        GlobalHotKeyManager::new().map_err(|error| HotkeyError::Init(error.to_string()))?;
    let outcome = register_all(&manager, config);
    Ok(HotkeyRegistration {
        manager,
        registered: outcome.registered,
        errors: outcome.errors,
    })
}

/// 既存の登録を外し、新しいショートカットを登録する
///
/// # Arguments
/// * `manager` - ホットキーマネージャ
/// * `previous` - 解除する登録
/// * `config` - 新しく登録するショートカット
///
/// # Returns
/// * `RegisterOutcome` - 新しい登録と失敗した操作
pub fn reregister(
    manager: &GlobalHotKeyManager,
    previous: RegisteredHotkeys,
    config: &HotkeyConfig,
) -> RegisterOutcome {
    let old = previous.list();
    if !old.is_empty()
        && let Err(error) = manager.unregister_all(&old)
    {
        log::warn!("ホットキーの解除に失敗しました: {error}");
    }
    register_all(manager, config)
}

/// 登録結果
pub struct RegisterOutcome {
    /// 登録できたホットキー
    pub registered: RegisteredHotkeys,
    /// 失敗メッセージ
    pub errors: Vec<String>,
    /// 登録できなかった操作
    pub failed: Vec<HotkeySlot>,
}

/// 登録に失敗した枠を、直前の値または既定へ戻す
///
/// 直前と今回が違うときは直前を残す。同じときは既定へ戻す
///
/// # Arguments
/// * `requested` - 登録しようとした設定
/// * `previous` - 変更前の設定
/// * `failed` - 登録できなかった操作
///
/// # Returns
/// * `HotkeyConfig` - 保存してよい設定
#[must_use]
pub fn settle_hotkeys(
    requested: HotkeyConfig,
    previous: HotkeyConfig,
    failed: &[HotkeySlot],
) -> HotkeyConfig {
    let mut settled = requested;
    for slot in failed {
        let fallback = if slot.get(&previous) == slot.get(&requested) {
            slot.default_spec()
        } else {
            slot.get(&previous)
        };
        slot.set(&mut settled, fallback);
    }
    settled
}

/// 受信イベントから操作を取り出す
///
/// 押下 (`Pressed`) のみを対象にする。離したときは無視する
///
/// # Arguments
/// * `ids` - 登録時のホットキー ID
/// * `event` - 受信したホットキーイベント
///
/// # Returns
/// * `Option<HotkeyAction>` - 既知の押下なら対応する操作
#[must_use]
pub fn action_from_event(ids: &HotkeyIds, event: GlobalHotKeyEvent) -> Option<HotkeyAction> {
    if event.state != HotKeyState::Pressed {
        return None;
    }
    let id = event.id;
    if ids.translate == Some(id) {
        Some(HotkeyAction::Translate)
    } else if ids.open == Some(id) {
        Some(HotkeyAction::Open)
    } else if ids.quit == Some(id) {
        Some(HotkeyAction::Quit)
    } else {
        None
    }
}

fn register_all(manager: &GlobalHotKeyManager, config: &HotkeyConfig) -> RegisterOutcome {
    let mut registered = RegisteredHotkeys::default();
    let mut errors = Vec::new();
    let mut failed = Vec::new();
    register_slot(
        manager,
        config,
        HotkeySlot::Translate,
        &mut registered.translate,
        &mut errors,
        &mut failed,
    );
    register_slot(
        manager,
        config,
        HotkeySlot::Open,
        &mut registered.open,
        &mut errors,
        &mut failed,
    );
    register_slot(
        manager,
        config,
        HotkeySlot::Quit,
        &mut registered.quit,
        &mut errors,
        &mut failed,
    );
    RegisterOutcome {
        registered,
        errors,
        failed,
    }
}

/// 未登録の枠だけを設定どおりに登録する
///
/// # Arguments
/// * `manager` - ホットキーマネージャ
/// * `registered` - いまの登録
/// * `config` - 登録するショートカット
/// * `slots` - 対象の操作
///
/// # Returns
/// * `RegisterOutcome` - 追記後の登録と、なお失敗した操作
pub fn register_slots(
    manager: &GlobalHotKeyManager,
    mut registered: RegisteredHotkeys,
    config: &HotkeyConfig,
    slots: &[HotkeySlot],
) -> RegisterOutcome {
    let mut errors = Vec::new();
    let mut failed = Vec::new();
    for slot in slots {
        let dest = match slot {
            HotkeySlot::Translate => &mut registered.translate,
            HotkeySlot::Open => &mut registered.open,
            HotkeySlot::Quit => &mut registered.quit,
        };
        if dest.is_some() {
            continue;
        }
        register_slot(manager, config, *slot, dest, &mut errors, &mut failed);
    }
    RegisterOutcome {
        registered,
        errors,
        failed,
    }
}

fn register_slot(
    manager: &GlobalHotKeyManager,
    config: &HotkeyConfig,
    slot: HotkeySlot,
    dest: &mut Option<HotKey>,
    errors: &mut Vec<String>,
    failed: &mut Vec<HotkeySlot>,
) {
    if register_one(manager, slot.get(config), slot.label(), dest, errors) {
        return;
    }
    failed.push(slot);
}

fn register_one(
    manager: &GlobalHotKeyManager,
    spec: HotkeySpec,
    label: &str,
    slot: &mut Option<HotKey>,
    errors: &mut Vec<String>,
) -> bool {
    let hotkey = spec.to_hotkey();
    let display = spec.to_string();
    match manager.register(hotkey) {
        Ok(()) => {
            *slot = Some(hotkey);
            true
        }
        Err(error) => {
            errors.push(format!(
                "`{label}` (`{display}`) の登録に失敗しました: {error}"
            ));
            false
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ids() -> HotkeyIds {
        HotkeyIds {
            translate: Some(HotkeySpec::translate_default().to_hotkey().id()),
            open: Some(HotkeySpec::open_default().to_hotkey().id()),
            quit: Some(HotkeySpec::quit_default().to_hotkey().id()),
        }
    }

    fn event(id: u32, state: HotKeyState) -> GlobalHotKeyEvent {
        GlobalHotKeyEvent { id, state }
    }

    /// 押下した翻訳ホットキーを `Translate` と判定すること
    #[test]
    fn pressed_translate_hotkey_is_translate_action() {
        let ids = sample_ids();
        let id = ids.translate.expect("translate id");
        assert_eq!(
            action_from_event(&ids, event(id, HotKeyState::Pressed)),
            Some(HotkeyAction::Translate)
        );
    }

    /// 押下した開くホットキーを `Open` と判定すること
    #[test]
    fn pressed_open_hotkey_is_open_action() {
        let ids = sample_ids();
        let id = ids.open.expect("open id");
        assert_eq!(
            action_from_event(&ids, event(id, HotKeyState::Pressed)),
            Some(HotkeyAction::Open)
        );
    }

    /// 押下した終了ホットキーを `Quit` と判定すること
    #[test]
    fn pressed_quit_hotkey_is_quit_action() {
        let ids = sample_ids();
        let id = ids.quit.expect("quit id");
        assert_eq!(
            action_from_event(&ids, event(id, HotKeyState::Pressed)),
            Some(HotkeyAction::Quit)
        );
    }

    /// 離したホットキーは操作にしないこと
    #[test]
    fn released_hotkey_is_ignored() {
        let ids = sample_ids();
        let id = ids.open.expect("open id");
        assert_eq!(
            action_from_event(&ids, event(id, HotKeyState::Released)),
            None
        );
    }

    /// 失敗した枠は直前の割り当てへ戻すこと
    #[test]
    fn settle_hotkeys_reverts_failed_slot_to_previous() {
        let previous = HotkeyConfig::default();
        let mut requested = previous;
        requested.translate = "Ctrl+Shift+T".parse().expect("spec");
        let settled = settle_hotkeys(requested, previous, &[HotkeySlot::Translate]);
        assert_eq!(settled.translate, previous.translate);
        assert_eq!(settled.open, requested.open);
    }

    /// 直前と同じ割り当てが失敗したときは既定へ戻すこと
    #[test]
    fn settle_hotkeys_falls_back_to_default_when_unchanged() {
        let previous = HotkeyConfig::default();
        let mut requested = previous;
        requested.translate = "Ctrl+Shift+T".parse().expect("spec");
        let settled = settle_hotkeys(requested, requested, &[HotkeySlot::Translate]);
        assert_eq!(settled.translate, HotkeySpec::translate_default());
        assert_eq!(settled.open, requested.open);
    }

    /// 未登録の ID は操作にしないこと
    #[test]
    fn unknown_id_is_ignored() {
        let ids = sample_ids();
        assert_eq!(
            action_from_event(&ids, event(0, HotKeyState::Pressed)),
            None
        );
    }

    const SLOTS: [HotkeySlot; 3] = [HotkeySlot::Translate, HotkeySlot::Open, HotkeySlot::Quit];

    /// 各枠の読み書きが対応する設定項目だけに効くこと
    #[test]
    fn slot_get_and_set_touch_only_own_field() {
        let custom: HotkeySpec = "Ctrl+Shift+F9".parse().expect("spec");
        for slot in SLOTS {
            let mut config = HotkeyConfig::default();
            assert_eq!(slot.get(&config), slot.default_spec());

            slot.set(&mut config, custom);
            assert_eq!(slot.get(&config), custom);
            // 他の枠は既定のまま
            for other in SLOTS.into_iter().filter(|other| *other != slot) {
                assert_eq!(other.get(&config), other.default_spec(), "{other:?}");
            }
        }
    }

    /// 枠の表示名が重複しないこと
    #[test]
    fn slot_labels_are_distinct() {
        let labels: std::collections::HashSet<_> = SLOTS.iter().map(|slot| slot.label()).collect();
        assert_eq!(labels.len(), SLOTS.len());
    }

    /// 登録済みの枠だけ ID と解除対象に含めること
    #[test]
    fn registered_hotkeys_report_ids_and_list() {
        let translate = HotkeySpec::translate_default().to_hotkey();
        let quit = HotkeySpec::quit_default().to_hotkey();
        let registered = RegisteredHotkeys {
            translate: Some(translate),
            open: None,
            quit: Some(quit),
        };

        let ids = registered.ids();
        assert_eq!(
            ids,
            HotkeyIds {
                translate: Some(translate.id()),
                open: None,
                quit: Some(quit.id()),
            }
        );
        assert!(!ids.is_empty());
        assert_eq!(registered.list(), vec![translate, quit]);

        // 何も登録できていなければ空
        let none = RegisteredHotkeys::default();
        assert!(none.ids().is_empty());
        assert_eq!(none.list(), []);
    }
}
