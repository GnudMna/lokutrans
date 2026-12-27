//! UI の状態と操作
//!
//! 翻訳の依頼・取り消し・差し替え、クリップボード往復、トレイ・ホットキー・翻訳スレッドの通知を扱う
//! メインスレッドだけで動かし、操作のたびに `publish` で画面へ状態を送る
//! 翻訳とモデルは `translate`、ファイル翻訳は `file`、画面の切り替えは `page`、履歴の画面は `history`、
//! 用語集の画面は `glossary`、設定画面は `settings`、保存と通知は `persist`、
//! 起動時の準備は `startup`、画面からの個別の操作は `input`、入力欄の案内は `hints`、
//! 画面へ送る状態の組み立ては `state`、ウィンドウの表示と終了は `window` に置く

mod file;
mod glossary;
mod hints;
mod history;
mod input;
mod page;
mod persist;
mod settings;
mod startup;
mod state;
mod translate;
mod update;
mod window;

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use lokutrans::update::UpdateCheckSource;
use lokutrans::{
    APP_NAME, AppConfig, ConfigLoad, DirectionMode, EngineEvent, Glossary, History, HistoryLog,
    TranslationJob, TranslatorService,
};

use super::ipc::UiMessage;
use super::view::{ViewState, WorkspaceMode, parse_choice};
use super::window::WebWindow;
use crate::desktop::clipboard::ClipboardSnapshot;
use crate::desktop::events::install_event_wakers;
use crate::desktop::file::FileSession;
use crate::desktop::history_writer::HistoryWriter;
use crate::desktop::hotkey::HotkeySession;
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::desktop::tray::{TrayAction, TrayHub};
use crate::desktop::update::UpdateSession;
use crate::desktop::wakeup::{self, ShowListener};
use glossary::NewTerm;
use hints::InputHints;
use startup::{create_tray, register_hotkeys, spawn_history_writer, start_engine};

// ======================================================================
// 定数
// ======================================================================

/// 打鍵が止まってから入力の案内を作り直すまでの待ち
const HINT_DEBOUNCE: Duration = Duration::from_millis(250);

// ======================================================================
// 型
// ======================================================================

/// 進行中の翻訳がどこから始まったか
enum PendingKind {
    /// 翻訳ウィンドウの入力欄
    Gui,
    /// グローバルホットキー。書き戻し前に `snapshot` と照合する
    Hotkey {
        /// 依頼時に読んだクリップボード
        snapshot: ClipboardSnapshot,
    },
}

/// 進行中ジョブの完了後にすること
enum FollowUp {
    /// 結果をそのまま出す
    Idle,
    /// 結果を捨てて取り消しと表示する
    Discard,
    /// 結果を捨てて次の翻訳を始める
    Next {
        /// 次の依頼元
        kind: PendingKind,
        /// 次の入力
        text: String,
    },
    /// 結果を捨ててモデル再取得する
    Refresh,
}

/// 進行中の翻訳
struct InFlight {
    /// 依頼元
    kind: PendingKind,
    /// 完了待ち
    job: TranslationJob,
    /// 用語集適用前の原文
    source: String,
}

/// 保存に失敗したストア
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PersistStore {
    /// 設定
    Config,
    /// 用語集。失敗は用語集の画面にも出す
    Glossary,
    /// 履歴。失敗は履歴の画面にも出す
    History,
}

/// 各ストアを本ファイルへ書いてよいか
///
/// 壊れたファイルを読み込んだときは、退避した内容を上書きしないよう書かない
#[derive(Debug, Clone, Copy)]
struct PersistFlags {
    /// 設定
    config: bool,
    /// 用語集
    glossary: bool,
    /// 履歴
    history: bool,
}

/// ウィンドウの開閉と終了
#[derive(Debug, Clone, Copy, Default)]
struct Shell {
    /// 翻訳ウィンドウを表示しているか
    window_open: bool,
    /// 終了を依頼済みか
    exiting: bool,
}

/// UI の状態
///
/// トレイ・ホットキーのハンドルは `Send` でないため、メインスレッドから動かさない
pub(super) struct Controller {
    /// 翻訳ウィンドウと画面
    host: WebWindow,
    /// 別スレッドの処理 (更新) を終えたあとにメインスレッドを起こす
    wake: Arc<dyn Fn() + Send + Sync>,
    /// 更新の確認と適用
    updates: UpdateSession,
    /// 履歴の画面に出す直近の保存失敗
    history_message: Option<String>,
    /// 用語集の画面に出す直近の操作の結果
    glossary_message: Option<String>,
    /// 用語を足せた回数。増えたら用語集の画面が入力欄を空にする
    glossary_added: u64,
    /// 設定画面に出す直近の操作の結果
    settings_message: Option<String>,
    /// ファイル翻訳の選択・進行・結果と、残っている途中経過 (設定画面を開くときに読み直す)
    file: FileSession,
    /// 翻訳ウィンドウで開いている画面
    workspace: WorkspaceMode,
    /// ファイルを翻訳ウィンドウへ重ねている途中か
    drop_hover: bool,
    config: AppConfig,
    /// 各ストアを本ファイルへ書いてよいか
    persist: PersistFlags,
    engine: TranslatorService,
    engine_available: bool,
    events: Receiver<EngineEvent>,
    glossary: Glossary,
    history: History,
    history_writer: HistoryWriter,
    tray: TrayHub,
    hotkeys: HotkeySession,
    show_requests: Receiver<()>,
    /// ドロップまで表示依頼を待ち受ける
    _show_listener: Option<ShowListener>,
    /// 進行中の翻訳
    pending: Option<InFlight>,
    /// 完了後に続ける操作
    follow_up: FollowUp,
    input: String,
    input_rev: u64,
    output: String,
    /// `output` を書き換えた回数。画面へ全文を送り直すかの判定に使う
    output_rev: u64,
    status: String,
    status_tone: StatusTone,
    last_truncated: usize,
    /// 直近の翻訳で用語を適用できなかった文の数
    last_glossary_missed: usize,
    /// 直近の翻訳で URL やメールアドレスが原文のまま残らなかった文の数
    last_changed_literals: usize,
    /// モデルの強制再取得が進行中か
    model_refreshing: bool,
    /// Hugging Face 取得の全体パーセント。取得中のみ `Some`
    fetch_percent: Option<u8>,
    copy_count: u64,
    /// ウィンドウの開閉と終了
    shell: Shell,
    /// 直前に画面へ送った状態
    published: Option<ViewState>,
    /// 入力欄から決まる案内 (訳し先・判定・長い文の注意)
    hints: InputHints,
    /// 打鍵が続いているとみなす期限。過ぎるまで案内を作り直さない
    typing_until: Option<Instant>,
}

impl Controller {
    /// トレイ・ホットキー・翻訳スレッドを用意する
    ///
    /// トレイの作成に失敗しても起動し、翻訳ウィンドウを開く
    ///
    /// # Arguments
    /// * `host` - 隠した状態で作った翻訳ウィンドウ
    /// * `loaded` - 起動前に読んだ設定
    /// * `wake` - 別スレッドの通知をメインスレッドへ届ける起床処理
    ///
    /// # Returns
    /// * `Self` - 状態。翻訳ウィンドウは隠したまま
    pub(super) fn new<W>(host: WebWindow, loaded: ConfigLoad, wake: W) -> Self
    where
        W: Fn() + Clone + Send + Sync + 'static,
    {
        let ConfigLoad {
            config,
            persistable,
            warning,
        } = loaded;
        let waker: Arc<dyn Fn() + Send + Sync> = Arc::new(wake.clone());
        let (hotkey_events, tray_events, menu_events) = install_event_wakers(wake.clone());
        let (show_requests, show_listener) = wakeup::listen(wake.clone());
        let (event_tx, events) = std::sync::mpsc::channel();
        let (engine, engine_available, mut status, mut status_tone) =
            start_engine(&config, event_tx, wake.clone());
        let tray = TrayHub::new(create_tray(&config), tray_events, menu_events);
        let (hotkeys, hotkey_error) = register_hotkeys(&config, hotkey_events);
        if let Some(message) = hotkey_error {
            status = message;
            status_tone = StatusTone::Error;
        }
        let glossary_load = Glossary::load();
        let history_load = History::load();
        let history_writer =
            spawn_history_writer(HistoryLog::for_default_path(&history_load), wake);

        let config_direction = config.direction;
        let config_multilingual = config.model.uses_llama();
        let mut controller = Self {
            host,
            wake: waker,
            updates: UpdateSession::new(),
            history_message: None,
            glossary_message: None,
            glossary_added: 0,
            settings_message: None,
            file: FileSession::default(),
            workspace: WorkspaceMode::default(),
            drop_hover: false,
            config,
            persist: PersistFlags {
                config: persistable,
                glossary: glossary_load.persistable,
                history: history_load.persistable,
            },
            engine,
            engine_available,
            events,
            glossary: glossary_load.glossary,
            history: history_load.history,
            history_writer,
            tray,
            hotkeys,
            show_requests,
            _show_listener: show_listener,
            pending: None,
            follow_up: FollowUp::Idle,
            input: String::new(),
            input_rev: 0,
            output: String::new(),
            output_rev: 0,
            status,
            status_tone,
            last_truncated: 0,
            last_glossary_missed: 0,
            last_changed_literals: 0,
            model_refreshing: false,
            fetch_percent: None,
            copy_count: 0,
            shell: Shell::default(),
            published: None,
            hints: InputHints::compute(config_direction, config_multilingual, ""),
            typing_until: None,
        };
        for warning in [warning.clone(), glossary_load.warning, history_load.warning]
            .into_iter()
            .flatten()
        {
            log::warn!("{warning}");
            notify::show(APP_NAME, &warning);
        }
        if let Some(warning) = warning
            && controller.engine_available
        {
            controller.set_status(warning, StatusTone::Error);
        }
        if let Err(error) = lokutrans::autostart::apply(controller.config.start_on_login) {
            log::warn!("{error}");
        }
        if controller.config.check_updates_on_start {
            controller.start_update_check(UpdateCheckSource::Startup);
        }
        controller
    }

    /// 起動時に翻訳ウィンドウを開くか
    ///
    /// トレイが無いと隠す先が無いので、起動時非表示でも開く
    ///
    /// # Returns
    /// * `bool` - 開くなら `true`
    pub(super) const fn opens_on_start(&self) -> bool {
        !self.config.start_hidden || !self.tray.is_available()
    }

    // ======================================================================
    // 起床と画面への反映
    // ======================================================================

    /// トレイ・ホットキー・表示依頼・翻訳スレッドの通知を処理する
    pub(super) fn pump(&mut self) {
        if self.shell.exiting {
            return;
        }
        self.report_history_write_failures();
        self.handle_engine_events();
        self.handle_update_events();
        self.handle_file_job();
        self.handle_checkpoint_scan();
        if self.shell.exiting {
            return;
        }
        self.handle_tray();
        if self.shell.exiting {
            return;
        }
        while self.show_requests.try_recv().is_ok() {
            self.show_window();
        }
        self.handle_hotkeys();
        if self.shell.exiting {
            return;
        }
        self.handle_pending();
    }

    /// 状態が変わっていれば画面とトレイメニューへ送る
    pub(super) fn publish(&mut self) {
        if self.shell.exiting {
            return;
        }
        self.tray.sync(&self.tray_state());
        self.refresh_hints();
        let view = self.view();
        if self.published.as_ref() == Some(&view) {
            return;
        }
        match serde_json::to_string(&view) {
            Ok(json) => self.host.send_state(&json),
            Err(error) => {
                log::warn!("画面へ送る状態を JSON にできません: {error}");
                return;
            }
        }
        self.published = Some(view);
    }

    /// 終了を依頼済みか
    ///
    /// # Returns
    /// * `bool` - イベントループを抜けてよければ `true`
    pub(super) const fn exiting(&self) -> bool {
        self.shell.exiting
    }

    // ======================================================================
    // 画面からの操作
    // ======================================================================

    /// 画面からの操作を行う
    ///
    /// # Arguments
    /// * `message` - 画面から届いた操作
    pub(super) fn apply(&mut self, message: UiMessage) {
        match message {
            // 読み込み直後 (再読み込みを含む) は、変わっていなくても状態を送り直す
            UiMessage::Ready => self.published = None,
            UiMessage::SetInput { text, input_rev } => self.set_input(text, input_rev),
            UiMessage::Translate { text } => self.translate_input(text),
            UiMessage::CancelTranslate => self.cancel_translate(),
            UiMessage::SetDirection { mode } => self.set_direction(mode),
            UiMessage::SetLanguages { source, target } => {
                self.set_direction(DirectionMode::from_choices(
                    parse_choice(&source),
                    parse_choice(&target),
                ));
                // 選択が丸められて方向が変わらなくても、画面の選択欄を戻すために送り直す
                self.published = None;
            }
            UiMessage::SetBeamSize { beam_size } => self.set_beam_size(beam_size),
            UiMessage::SetModel { model } => self.set_model(model),
            UiMessage::SwapSides => self.swap_sides(),
            UiMessage::ClearPanes => self.clear_panes(),
            UiMessage::PasteInput => self.paste_input(),
            UiMessage::CopyOutput => self.copy_output(),
            UiMessage::SetWorkspace { mode } => self.set_workspace(mode),
            UiMessage::PickFiles => self.pick_files(),
            UiMessage::RemoveFile { index, path } => self.remove_file(index, &path),
            UiMessage::ClearFiles => self.file.clear(),
            UiMessage::SetFileLayout { layout } => self.set_file_layout(layout),
            UiMessage::SetFileOutput { output } => self.set_file_output(output),
            UiMessage::PickOutputDir => self.pick_output_folder(),
            UiMessage::TranslateFiles { fresh } => self.start_file_translate(fresh),
            UiMessage::CancelFileTranslate => self.cancel_file_translate(),
            UiMessage::OpenOutput { path } => self.open_output(&path),
            UiMessage::RevealOutput { path } => self.reveal_output(&path),
            UiMessage::RestoreHistory { index, key } => {
                self.restore_history(index, &key);
            }
            UiMessage::RemoveHistory { index, key } => {
                self.remove_history(index, &key);
            }
            UiMessage::ClearHistory => self.clear_history(),
            UiMessage::AddGlossary {
                source,
                target,
                source_language,
                target_language,
                way,
            } => self.add_glossary(&NewTerm {
                source: &source,
                target: &target,
                source_language: &source_language,
                target_language: &target_language,
                way: &way,
            }),
            UiMessage::RemoveGlossary { index, source, key } => {
                self.remove_glossary(index, &source, &key);
            }
            UiMessage::SetToggle { toggle, enabled } => self.set_toggle(toggle, enabled),
            UiMessage::SetColorScheme { scheme } => self.set_color_scheme(scheme),
            UiMessage::SetFontSize { size } => self.set_font_size(size),
            UiMessage::RefreshModels => self.start_model_refresh(),
            UiMessage::CancelFetch => self.cancel_model_fetch(),
            UiMessage::RefreshCheckpoints => self.refresh_checkpoints(),
            UiMessage::RemoveCheckpoint { path } => self.remove_checkpoint(&path),
            UiMessage::RemoveAllCheckpoints => self.remove_all_checkpoints(),
            UiMessage::StartHotkeyCapture { slot } => self.start_hotkey_capture(slot),
            UiMessage::CancelHotkeyCapture => self.cancel_hotkey_capture(),
            UiMessage::AssignHotkey { slot, keys } => self.assign_hotkey(slot, &keys),
            UiMessage::ResetHotkeys => self.reset_hotkeys(),
            UiMessage::OpenDocument { document } => self.open_document(document),
            UiMessage::OpenLink { link } => self.open_link(link),
            UiMessage::CheckUpdate => self.start_update_check(UpdateCheckSource::Window),
            UiMessage::ApplyUpdate => self.start_update_apply(),
        }
    }

    // ======================================================================
    // トレイとホットキー
    // ======================================================================

    fn handle_tray(&mut self) {
        let poll = self.tray.poll();
        if poll.open_window {
            self.show_window();
        }
        for action in poll.actions {
            match action {
                TrayAction::Open => self.show_window(),
                TrayAction::Translate => self.translate_from_clipboard(),
                TrayAction::File => self.open_page(WorkspaceMode::File),
                TrayAction::CancelFile => self.cancel_file_translate(),
                TrayAction::History => self.open_page(WorkspaceMode::History),
                TrayAction::Glossary => self.open_page(WorkspaceMode::Glossary),
                TrayAction::Settings => self.open_page(WorkspaceMode::Settings),
                TrayAction::CheckUpdate => self.start_update_check(UpdateCheckSource::Tray),
                TrayAction::ApplyUpdate => self.start_update_apply(),
                TrayAction::Quit => {
                    self.request_exit();
                    return;
                }
                TrayAction::Direction(mode) => self.set_direction(mode),
                TrayAction::Model(family) => self.set_model(family),
                TrayAction::Resident(resident) => self.set_resident(resident),
                TrayAction::RefreshModels => self.start_model_refresh(),
                TrayAction::CancelFetch => self.cancel_model_fetch(),
            }
        }
    }

    /// グローバルホットキーを処理する。終了が来た場合は他の操作を行わない
    fn handle_hotkeys(&mut self) {
        let poll = self.hotkeys.poll();
        if poll.quit {
            self.request_exit();
            return;
        }
        if poll.open {
            self.show_window();
        }
        if poll.translate {
            self.translate_from_clipboard();
        }
    }

    // ======================================================================
    // 状態の書き換え
    // ======================================================================

    fn set_status(&mut self, text: impl AsRef<str>, tone: StatusTone) {
        text.as_ref().clone_into(&mut self.status);
        self.status_tone = tone;
    }

    /// バックエンドから入力欄を書き換え、画面へ反映させる
    fn replace_input(&mut self, text: String) {
        self.input = text;
        self.input_rev += 1;
    }

    fn clear_output_pane(&mut self) {
        if !self.output.is_empty() {
            self.output.clear();
            self.output_rev += 1;
        }
        self.last_truncated = 0;
        self.last_glossary_missed = 0;
        self.last_changed_literals = 0;
    }

    /// 出力欄を書き換え、画面へ反映させる
    fn replace_output(&mut self, text: &str) {
        self.output.clear();
        self.output.push_str(text);
        self.output_rev += 1;
    }
}
