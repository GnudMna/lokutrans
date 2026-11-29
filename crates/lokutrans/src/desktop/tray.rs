//! タスクトレイ
//!
//! アイコンとメニューから翻訳ウィンドウの各画面・クリップボード翻訳・ファイル翻訳・方向・モデル・更新を操作する。
//! メニューの選択・有効状態・出し入れは `TrayState` から毎回まとめて揃える。
//! 作成に失敗したときは無効ハンドルとして扱い、状態更新は何もしない

use std::cell::RefCell;
use std::sync::mpsc::Receiver;

use lokutrans::hotkey::HotkeyConfig;
use lokutrans::models::ModelFamily;
use lokutrans::{APP_NAME, DirectionMode, Error, TrayError};
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::icon;

// ======================================================================
// メニュー見出し
// ======================================================================

const LABEL_OPEN: &str = "翻訳ウィンドウ";
const LABEL_TRANSLATE: &str = "クリップボードを翻訳";
const LABEL_FILE: &str = "ファイルを翻訳…";
const LABEL_CANCEL_FILE: &str = "ファイル翻訳を中止";
const LABEL_HISTORY: &str = "履歴";
const LABEL_GLOSSARY: &str = "用語集";
const LABEL_SETTINGS: &str = "設定";
const LABEL_DIRECTION: &str = "翻訳方向";
const LABEL_MODEL: &str = "モデル";
const LABEL_UPDATE: &str = "更新";
const LABEL_QUIT: &str = "終了";
const LABEL_RESIDENT: &str = "モデルをメモリに置く";
const LABEL_REFRESH: &str = "再取得";
const LABEL_CANCEL_FETCH: &str = "取得を中止";
const LABEL_CHECK: &str = "確認";
const LABEL_APPLY: &str = "適用…";

/// 出し入れする項目より前に常に並ぶトップレベルの項目の数 (翻訳ウィンドウ・クリップボード・ファイル)
const BEFORE_CANCEL_FILE: usize = 3;

/// 「ファイル翻訳を中止」を除いて、トップレベルの更新の項目より前に常に並ぶ項目の数
///
/// 翻訳ウィンドウ・クリップボード・ファイル / 区切り / 履歴・用語集・設定 / 区切り / 翻訳方向・モデル・更新
const BEFORE_UPDATE_NOW: usize = 11;

/// モデルサブメニューの並び (系統の選択を除く)
#[cfg(test)]
const MODEL_ITEMS: &[&str] = &[LABEL_RESIDENT, LABEL_REFRESH, LABEL_CANCEL_FETCH];

/// 常に出すトップレベルの並び。`None` はセパレータ
#[cfg(test)]
const TOP_LEVEL: &[Option<&str>] = &[
    Some(LABEL_OPEN),
    Some(LABEL_TRANSLATE),
    Some(LABEL_FILE),
    None,
    Some(LABEL_HISTORY),
    Some(LABEL_GLOSSARY),
    Some(LABEL_SETTINGS),
    None,
    Some(LABEL_DIRECTION),
    Some(LABEL_MODEL),
    Some(LABEL_UPDATE),
    None,
    Some(LABEL_QUIT),
];

// ======================================================================
// 型
// ======================================================================

/// トレイメニューから起きた操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// 翻訳ウィンドウを開く
    Open,
    /// クリップボードを翻訳して書き戻す
    Translate,
    /// ファイル翻訳の画面を開く
    File,
    /// 進行中のファイル翻訳を取り消す
    CancelFile,
    /// 履歴の画面を開く
    History,
    /// 用語集の画面を開く
    Glossary,
    /// 設定画面を開く
    Settings,
    /// 方向を変更する
    Direction(DirectionMode),
    /// 翻訳モデルの系統を変更する
    Model(ModelFamily),
    /// 常駐の切り替え (現在のチェック状態)
    Resident(bool),
    /// 固定版モデルを取り直す
    RefreshModels,
    /// 進行中のモデル取得を中断する
    CancelFetch,
    /// 更新を確認する
    CheckUpdate,
    /// 確認済みの更新を適用する
    ApplyUpdate,
    /// 終了
    Quit,
}

/// メニューへ映すアプリの状態
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrayState {
    /// 翻訳方向
    pub direction: DirectionMode,
    /// モデルのサブメニュー
    pub model: ModelMenuState,
    /// ファイルを訳している途中か
    pub file_running: bool,
    /// 確認で見つかった、適用できる版
    pub update_available: Option<String>,
}

/// モデルのサブメニューへ映す状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModelMenuState {
    /// 翻訳モデルの系統
    pub family: ModelFamily,
    /// 系統を切り替えられるか (再取得・ファイル翻訳・更新の最中は切り替えない)
    pub switchable: bool,
    /// モデルをメモリに置くか
    pub resident: bool,
    /// モデルを取得している途中か
    pub fetching: bool,
}

/// 1 フレーム分のトレイ入力
pub(crate) struct TrayPoll {
    /// 左クリックで翻訳ウィンドウを開く
    pub open_window: bool,
    /// メニューから起きた操作
    pub actions: Vec<TrayAction>,
}

/// 実体があるときのトレイアイコンとメニュー項目
struct TrayInner {
    icon: TrayIcon,
    menu: Menu,
    open: MenuItem,
    translate: MenuItem,
    file: MenuItem,
    cancel_file: MenuItem,
    glossary: MenuItem,
    history: MenuItem,
    settings: MenuItem,
    quit: MenuItem,
    models: Vec<(ModelFamily, CheckMenuItem)>,
    refresh_models: MenuItem,
    cancel_fetch: MenuItem,
    check_update: MenuItem,
    apply_update: MenuItem,
    update_now: MenuItem,
    resident: CheckMenuItem,
    auto: CheckMenuItem,
    en_ja: CheckMenuItem,
    ja_en: CheckMenuItem,
    /// トップレベルへ出している出し入れ項目
    shown: RefCell<Shown>,
}

/// トップレベルへ出している出し入れ項目
#[derive(Debug, Clone, Copy, Default)]
struct Shown {
    /// 「ファイル翻訳を中止」
    cancel_file: bool,
    /// 「vX に更新…」
    update_now: bool,
}

/// トレイアイコンとメニュー項目
///
/// 作成失敗時は `disabled` で、操作は無視する
pub struct TrayUi {
    inner: Option<TrayInner>,
}

/// トレイ UI とクリック / メニューの受信口
pub(crate) struct TrayHub {
    ui: TrayUi,
    icon_events: Receiver<TrayIconEvent>,
    menu_events: Receiver<MenuEvent>,
    /// 直前にメニューへ映した状態。メニューを選ぶとチェックが勝手に変わるので、選択のたびに捨てる
    synced: RefCell<Option<TrayState>>,
}

impl TrayHub {
    /// トレイと受信口を束ねる
    ///
    /// # Arguments
    /// * `ui` - アイコンとメニュー
    /// * `icon_events` - アイコンクリック
    /// * `menu_events` - メニュー選択
    ///
    /// # Returns
    /// * `Self` - トレイ入力の窓口
    pub(crate) fn new(
        ui: TrayUi,
        icon_events: Receiver<TrayIconEvent>,
        menu_events: Receiver<MenuEvent>,
    ) -> Self {
        Self {
            ui,
            icon_events,
            menu_events,
            synced: RefCell::new(None),
        }
    }

    /// トレイアイコンが存在するか
    ///
    /// # Returns
    /// * `bool` - アイコンがあれば `true`
    #[must_use]
    pub(crate) const fn is_available(&self) -> bool {
        self.ui.is_available()
    }

    /// ツールチップを更新する
    ///
    /// # Arguments
    /// * `text` - ツールチップ文字列
    pub(crate) fn set_tooltip(&self, text: &str) {
        self.ui.set_tooltip(text);
    }

    /// ホットキー表示をメニューへ反映する
    ///
    /// # Arguments
    /// * `hotkeys` - 表示するショートカット
    pub(crate) fn sync_hotkey_labels(&self, hotkeys: &HotkeyConfig) {
        self.ui.sync_hotkey_labels(hotkeys);
    }

    /// アプリの状態をメニューへ映す。直前と同じなら何もしない
    ///
    /// # Arguments
    /// * `state` - 現在の状態
    pub(crate) fn sync(&self, state: &TrayState) {
        if self.synced.borrow().as_ref() == Some(state) {
            return;
        }
        self.ui.apply_state(state);
        *self.synced.borrow_mut() = Some(state.clone());
    }

    /// クリックとメニュー選択を吸い上げる
    ///
    /// # Returns
    /// * `TrayPoll` - このフレームの操作
    pub(crate) fn poll(&self) -> TrayPoll {
        let mut open_window = false;
        while let Ok(event) = self.icon_events.try_recv() {
            if is_tray_left_click(&event) {
                open_window = true;
            }
        }

        let mut actions = Vec::new();
        while let Ok(event) = self.menu_events.try_recv() {
            // チェック項目は選ぶと見た目だけ切り替わるため、次の `sync` で状態どおりに戻す
            self.synced.borrow_mut().take();
            if let Some(action) = self.ui.action_from_menu(&event) {
                actions.push(action);
            }
        }

        TrayPoll {
            open_window,
            actions,
        }
    }
}

impl TrayUi {
    /// トレイを作る
    ///
    /// 選択と有効状態は既定のまま作り、最初の `TrayHub::sync` で状態へ揃える
    ///
    /// # Arguments
    /// * `hotkeys` - メニューに出すショートカット表示
    ///
    /// # Returns
    /// * `Result<Self, Error>` - トレイアイコンとメニュー項目
    ///
    /// # Errors
    /// アイコンまたはメニューの作成に失敗した場合
    pub fn new(hotkeys: &HotkeyConfig) -> Result<Self, Error> {
        let (rgba, width, height) = icon::tray_icon_rgba();
        let tray_icon = tray_icon::Icon::from_rgba(rgba, width, height)
            .map_err(|error| TrayError::Icon(error.to_string()))?;
        let menu_error = |error: tray_icon::menu::Error| TrayError::Menu(error.to_string());

        let open = MenuItem::new(open_label(hotkeys), true, None);
        let translate = MenuItem::new(translate_label(hotkeys), true, None);
        let file = MenuItem::new(LABEL_FILE, true, None);
        let cancel_file = MenuItem::new(LABEL_CANCEL_FILE, true, None);
        let history = MenuItem::new(LABEL_HISTORY, true, None);
        let glossary = MenuItem::new(LABEL_GLOSSARY, true, None);
        let settings = MenuItem::new(LABEL_SETTINGS, true, None);
        let auto = CheckMenuItem::new("自動", true, false, None);
        let en_ja = CheckMenuItem::new("英→日", true, false, None);
        let ja_en = CheckMenuItem::new("日→英", true, false, None);
        let models: Vec<_> = ModelFamily::ALL
            .into_iter()
            .map(|family| {
                (
                    family,
                    CheckMenuItem::new(family.label(), true, false, None),
                )
            })
            .collect();
        let resident_item = CheckMenuItem::new(LABEL_RESIDENT, true, false, None);
        let refresh_models = MenuItem::new(LABEL_REFRESH, true, None);
        let cancel_fetch = MenuItem::new(LABEL_CANCEL_FETCH, false, None);
        let check_update = MenuItem::new(LABEL_CHECK, true, None);
        let apply_update = MenuItem::new(apply_label(None), false, None);
        let update_now = MenuItem::new(update_now_label(""), true, None);
        let quit = MenuItem::new(quit_label(hotkeys), true, None);

        let direction_menu = Submenu::new(LABEL_DIRECTION, true);
        direction_menu
            .append_items(&[&auto, &en_ja, &ja_en])
            .map_err(menu_error)?;

        let model_menu = Submenu::new(LABEL_MODEL, true);
        for (_, item) in &models {
            model_menu.append(item).map_err(menu_error)?;
        }
        model_menu
            .append_items(&[
                &PredefinedMenuItem::separator(),
                &resident_item,
                &refresh_models,
                &cancel_fetch,
            ])
            .map_err(menu_error)?;

        let update_menu = Submenu::new(LABEL_UPDATE, true);
        update_menu
            .append_items(&[&check_update, &apply_update])
            .map_err(menu_error)?;

        let menu = Menu::new();
        menu.append_items(&[
            &open,
            &translate,
            &file,
            &PredefinedMenuItem::separator(),
            &history,
            &glossary,
            &settings,
            &PredefinedMenuItem::separator(),
            &direction_menu,
            &model_menu,
            &update_menu,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(menu_error)?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip(APP_NAME)
            .with_icon(tray_icon)
            .build()
            .map_err(|error| TrayError::Create(error.to_string()))?;

        Ok(Self {
            inner: Some(TrayInner {
                icon,
                menu,
                open,
                translate,
                file,
                cancel_file,
                glossary,
                history,
                settings,
                quit,
                models,
                refresh_models,
                cancel_fetch,
                check_update,
                apply_update,
                update_now,
                resident: resident_item,
                auto,
                en_ja,
                ja_en,
                shown: RefCell::new(Shown::default()),
            }),
        })
    }

    /// トレイ無しのハンドルを返す
    ///
    /// メニュー操作は無視し、状態更新は何もしない
    ///
    /// # Returns
    /// * `Self` - 無効なトレイ
    #[must_use]
    pub const fn disabled() -> Self {
        Self { inner: None }
    }

    /// トレイアイコンが存在するか
    ///
    /// # Arguments
    /// * `self` - トレイ UI
    ///
    /// # Returns
    /// * `bool` - アイコンがあれば `true`
    #[must_use]
    pub const fn is_available(&self) -> bool {
        self.inner.is_some()
    }

    /// ツールチップを更新する
    ///
    /// トレイが無ければ何もしない
    ///
    /// # Arguments
    /// * `self` - トレイ UI
    /// * `text` - ツールチップ文字列
    pub fn set_tooltip(&self, text: &str) {
        let Some(inner) = &self.inner else {
            return;
        };
        if let Err(error) = inner.icon.set_tooltip(Some(text)) {
            log::debug!("トレイのツールチップを更新できません: {error}");
        }
    }

    /// ホットキー表示をメニューへ反映する
    ///
    /// トレイが無ければ何もしない
    ///
    /// # Arguments
    /// * `self` - トレイ UI
    /// * `hotkeys` - 表示するショートカット
    pub fn sync_hotkey_labels(&self, hotkeys: &HotkeyConfig) {
        let Some(inner) = &self.inner else {
            return;
        };
        inner.open.set_text(open_label(hotkeys));
        inner.translate.set_text(translate_label(hotkeys));
        inner.quit.set_text(quit_label(hotkeys));
    }

    /// 状態をメニューの選択・有効状態・出し入れへ映す
    ///
    /// 取得中は中止だけ、それ以外は再取得だけを有効にする。
    /// ファイル翻訳中は「ファイル翻訳を中止」を、適用できる版があれば「vX に更新…」をトップレベルへ出す。
    /// トレイが無ければ何もしない
    ///
    /// # Arguments
    /// * `self` - トレイ UI
    /// * `state` - 映す状態
    pub(crate) fn apply_state(&self, state: &TrayState) {
        let Some(inner) = &self.inner else {
            return;
        };
        inner
            .auto
            .set_checked(state.direction == DirectionMode::Auto);
        inner
            .en_ja
            .set_checked(state.direction == DirectionMode::EnJa);
        inner
            .ja_en
            .set_checked(state.direction == DirectionMode::JaEn);
        let model = state.model;
        for (family, item) in &inner.models {
            item.set_checked(*family == model.family);
            item.set_enabled(model.switchable);
        }
        inner.resident.set_checked(model.resident);
        inner.refresh_models.set_enabled(!model.fetching);
        inner.cancel_fetch.set_enabled(model.fetching);
        inner
            .apply_update
            .set_enabled(state.update_available.is_some());
        inner
            .apply_update
            .set_text(apply_label(state.update_available.as_deref()));
        if let Some(version) = &state.update_available {
            inner.update_now.set_text(update_now_label(version));
        }

        let mut shown = inner.shown.borrow_mut();
        // 「ファイル翻訳を中止」を先に出し入れし、その結果で更新の項目の位置を決める
        if shown.cancel_file != state.file_running {
            shown.cancel_file =
                inner.toggle_top_level(&inner.cancel_file, state.file_running, BEFORE_CANCEL_FILE);
        }
        let wants_update = state.update_available.is_some();
        if shown.update_now != wants_update {
            let position = BEFORE_UPDATE_NOW + usize::from(shown.cancel_file);
            shown.update_now = inner.toggle_top_level(&inner.update_now, wants_update, position);
        }
    }

    /// メニュー選択から操作を取り出す
    ///
    /// トレイが無ければ常に `None`
    ///
    /// # Arguments
    /// * `self` - トレイ UI
    /// * `event` - メニューイベント
    ///
    /// # Returns
    /// * `Option<TrayAction>` - 既知の項目なら対応する操作
    #[must_use]
    pub fn action_from_menu(&self, event: &MenuEvent) -> Option<TrayAction> {
        let inner = self.inner.as_ref()?;
        let id = event.id();
        if let Some((family, _)) = inner.models.iter().find(|(_, item)| item.id() == id) {
            return Some(TrayAction::Model(*family));
        }
        let action = if id == inner.open.id() {
            TrayAction::Open
        } else if id == inner.translate.id() {
            TrayAction::Translate
        } else if id == inner.file.id() {
            TrayAction::File
        } else if id == inner.cancel_file.id() {
            TrayAction::CancelFile
        } else if id == inner.glossary.id() {
            TrayAction::Glossary
        } else if id == inner.history.id() {
            TrayAction::History
        } else if id == inner.settings.id() {
            TrayAction::Settings
        } else if id == inner.quit.id() {
            TrayAction::Quit
        } else if id == inner.check_update.id() {
            TrayAction::CheckUpdate
        } else if id == inner.apply_update.id() || id == inner.update_now.id() {
            TrayAction::ApplyUpdate
        } else if id == inner.resident.id() {
            TrayAction::Resident(inner.resident.is_checked())
        } else if id == inner.refresh_models.id() {
            TrayAction::RefreshModels
        } else if id == inner.cancel_fetch.id() {
            TrayAction::CancelFetch
        } else if id == inner.auto.id() {
            TrayAction::Direction(DirectionMode::Auto)
        } else if id == inner.en_ja.id() {
            TrayAction::Direction(DirectionMode::EnJa)
        } else if id == inner.ja_en.id() {
            TrayAction::Direction(DirectionMode::JaEn)
        } else {
            return None;
        };
        Some(action)
    }
}

impl TrayInner {
    /// トップレベルの項目を出し入れする
    ///
    /// # Arguments
    /// * `self` - メニュー
    /// * `item` - 出し入れする項目
    /// * `show` - 出すか
    /// * `position` - 出す位置
    ///
    /// # Returns
    /// * `bool` - 操作の後に出ているか。失敗したら元のまま
    fn toggle_top_level(&self, item: &dyn IsMenuItem, show: bool, position: usize) -> bool {
        let result = if show {
            self.menu.insert(item, position)
        } else {
            self.menu.remove(item)
        };
        match result {
            Ok(()) => show,
            Err(error) => {
                log::warn!("トレイメニューの項目を出し入れできません: {error}");
                !show
            }
        }
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 翻訳ウィンドウを閉じたときトレイへ隠すか
///
/// トレイが無ければ隠す先が無いので呼び出し側は終了する
///
/// # Arguments
/// * `tray_available` - トレイアイコンがあるか
///
/// # Returns
/// * `bool` - 隠すなら `true`。`false` なら終了する
#[must_use]
pub(crate) const fn hides_on_close(tray_available: bool) -> bool {
    tray_available
}

fn open_label(hotkeys: &HotkeyConfig) -> String {
    format!("{LABEL_OPEN}\t{}", hotkeys.open)
}

fn translate_label(hotkeys: &HotkeyConfig) -> String {
    format!("{LABEL_TRANSLATE}\t{}", hotkeys.translate)
}

fn quit_label(hotkeys: &HotkeyConfig) -> String {
    format!("{LABEL_QUIT}\t{}", hotkeys.quit)
}

fn apply_label(version: Option<&str>) -> String {
    match version {
        Some(version) => format!("v{version} を適用…"),
        None => LABEL_APPLY.to_owned(),
    }
}

fn update_now_label(version: &str) -> String {
    format!("v{version} に更新…")
}

/// トレイアイコンの左クリックでウィンドウを開く判定
///
/// # Arguments
/// * `event` - トレイアイコンイベント
///
/// # Returns
/// * `bool` - 左ボタンを離したとき `true`
fn is_tray_left_click(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

/// 常に出すトップレベル項目の並びを返す
///
/// セパレータは `None`
///
/// # Returns
/// * `Vec<Option<&'static str>>` - 見出し順
#[cfg(test)]
#[must_use]
fn top_level_outline() -> Vec<Option<&'static str>> {
    TOP_LEVEL.to_vec()
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use lokutrans::HotkeyConfig;

    fn state() -> TrayState {
        TrayState {
            direction: DirectionMode::JaEn,
            model: ModelMenuState {
                family: ModelFamily::QuickMt,
                switchable: false,
                resident: false,
                fetching: true,
            },
            file_running: true,
            update_available: Some("1.2.3".to_owned()),
        }
    }

    /// 無効トレイはアイコン無しで状態更新しても落ちないこと
    #[test]
    fn disabled_tray_ignores_updates() {
        let tray = TrayUi::disabled();
        assert!(!tray.is_available());
        tray.set_tooltip("x");
        tray.sync_hotkey_labels(&HotkeyConfig::default());
        tray.apply_state(&state());
    }

    /// トレイが無いときはウィンドウ閉鎖で終了すること
    #[test]
    fn missing_tray_closes_the_app() {
        assert!(hides_on_close(true));
        assert!(!hides_on_close(false));
    }

    /// モデルメニューに常駐・再取得・取得中止があり、すぐ実行する項目に「…」を付けないこと
    #[test]
    fn model_menu_has_refresh_and_cancel() {
        assert_eq!(
            MODEL_ITEMS,
            ["モデルをメモリに置く", "再取得", "取得を中止"]
        );
        assert_eq!(LABEL_CHECK, "確認");
    }

    /// トップレベルが操作・画面・設定のグループ、最後に終了の順であること
    #[test]
    fn top_level_groups_actions_pages_settings_then_quit() {
        assert_eq!(
            top_level_outline(),
            [
                Some("翻訳ウィンドウ"),
                Some("クリップボードを翻訳"),
                Some("ファイルを翻訳…"),
                None,
                Some("履歴"),
                Some("用語集"),
                Some("設定"),
                None,
                Some("翻訳方向"),
                Some("モデル"),
                Some("更新"),
                None,
                Some("終了"),
            ]
        );
    }

    /// 出し入れする項目の位置が、常に出す並びと合うこと
    #[test]
    fn toggled_items_follow_fixed_outline() {
        let outline = top_level_outline();
        // 「ファイル翻訳を中止」は「ファイルを翻訳…」の直後
        assert_eq!(outline[BEFORE_CANCEL_FILE - 1], Some(LABEL_FILE));
        // 更新の項目は「更新」サブメニューの直後で、終了の区切りの前
        assert_eq!(outline[BEFORE_UPDATE_NOW - 1], Some(LABEL_UPDATE));
        assert_eq!(outline[BEFORE_UPDATE_NOW], None);
    }

    /// ホットキー付き見出しと更新の版表示を組み立てること
    #[test]
    fn menu_labels_include_hotkeys_and_apply_version() {
        let hotkeys = HotkeyConfig::default();
        assert_eq!(
            open_label(&hotkeys),
            format!("翻訳ウィンドウ\t{}", hotkeys.open)
        );
        assert_eq!(
            translate_label(&hotkeys),
            format!("クリップボードを翻訳\t{}", hotkeys.translate)
        );
        assert_eq!(quit_label(&hotkeys), format!("終了\t{}", hotkeys.quit));
        assert_eq!(apply_label(None), "適用…");
        assert_eq!(apply_label(Some("0.1.0")), "v0.1.0 を適用…");
        assert_eq!(update_now_label("0.1.0"), "v0.1.0 に更新…");
        assert_eq!(LABEL_CANCEL_FETCH, "取得を中止");
        assert_eq!(LABEL_CANCEL_FILE, "ファイル翻訳を中止");
    }
}
