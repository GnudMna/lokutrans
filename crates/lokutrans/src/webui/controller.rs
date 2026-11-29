//! UI の状態と操作
//!
//! 翻訳の依頼・取り消し・差し替え、クリップボード往復、トレイ・ホットキー・翻訳スレッドの通知を扱う。
//! メインスレッドだけで動かし、操作のたびに `publish` で画面へ状態を送る。
//! 翻訳とモデルは `translate`、ファイル翻訳は `file`、画面の切り替えは `page`、履歴の画面は `history`、
//! 用語集の画面は `glossary`、設定画面は `settings`、保存と通知は `persist`、
//! 起動時の準備は `startup` に置く

mod file;
mod glossary;
mod history;
mod page;
mod persist;
mod settings;
mod startup;
mod translate;
mod update;

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use lokutrans::models::ModelFamily;
use lokutrans::update::UpdateCheckSource;
use lokutrans::{
    APP_NAME, AppConfig, ConfigLoad, DirectionMode, EngineEvent, Glossary, History, HistoryLog,
    MAX_BEAM_SIZE, MIN_BEAM_SIZE, TranslationJob, TranslatorService,
};

use super::ipc::UiMessage;
use super::view::{
    BannerTone, BannerView, FileContext, StatusView, ViewState, WorkspaceMode, beam_blocker,
    beam_options, file_footer_hint, file_view, footer_hint, language_select, model_options,
    parse_choice, persist_blocked_banner, target_name,
};
use super::window::WebWindow;
use crate::desktop::clipboard::{self, ClipboardSnapshot};
use crate::desktop::events::install_event_wakers;
use crate::desktop::file::FileSession;
use crate::desktop::history_writer::HistoryWriter;
use crate::desktop::hotkey::HotkeySession;
use crate::desktop::messages::{auto_detection_hint, input_length_risk_hint};
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::desktop::tray::{ModelMenuState, TrayAction, TrayHub, TrayState, hides_on_close};
use crate::desktop::update::{UpdateSession, UpdateSummary};
use crate::desktop::wakeup::{self, ShowListener};
use glossary::NewTerm;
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

/// 入力欄から決まる案内
///
/// 作ったときの方向と入力を覚え、変わっていなければ使い回す
struct InputHints {
    /// 作ったときの方向
    direction: DirectionMode,
    /// 作ったときに多言語を訳せる系統だったか
    multilingual: bool,
    /// 作ったときの入力
    input: String,
    /// 訳し先の表示名
    target_label: &'static str,
    /// 自動判定の案内
    detection: Option<String>,
    /// 長い文の注意
    length: Option<String>,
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
    fn compute(direction: DirectionMode, multilingual: bool, input: &str) -> Self {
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
    fn matches(&self, direction: DirectionMode, multilingual: bool, input: &str) -> bool {
        self.same_scope(direction, multilingual) && self.input == input
    }

    /// 同じ方向と系統の範囲で作った案内か
    fn same_scope(&self, direction: DirectionMode, multilingual: bool) -> bool {
        self.direction == direction && self.multilingual == multilingual
    }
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

    /// 入力欄から決まる案内を作り直す
    ///
    /// 全文の言語判定と文の走査は重いので、打鍵が続いている間は前の案内のまま待つ。
    /// 方向が変わったときは待たずに作り直す
    fn refresh_hints(&mut self) {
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

    /// 終了を依頼済みか
    ///
    /// # Returns
    /// * `bool` - イベントループを抜けてよければ `true`
    pub(super) const fn exiting(&self) -> bool {
        self.shell.exiting
    }

    /// トレイメニューへ映す状態を組み立てる
    ///
    /// # Returns
    /// * `TrayState` - 現在の状態
    fn tray_state(&self) -> TrayState {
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
    fn view(&self) -> ViewState {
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
            file: file_view(&FileContext {
                session: &self.file,
                config: &self.config,
                blocker: self.file_translate_blocker(),
                drop_hover: self.drop_hover,
            }),
            history: (self.workspace == WorkspaceMode::History).then(|| self.history_page()),
            glossary: (self.workspace == WorkspaceMode::Glossary).then(|| self.glossary_page()),
            settings: (self.workspace == WorkspaceMode::Settings).then(|| self.settings_page()),
        }
    }

    // ======================================================================
    // ウィンドウ
    // ======================================================================

    /// 翻訳ウィンドウを開いて前面へ出す
    pub(super) fn show_window(&mut self) {
        self.host.show();
        self.shell.window_open = true;
    }

    /// 翻訳ウィンドウを隠し、位置とサイズを保存する
    ///
    /// ホットキーのキー入力待ちはグローバルホットキーを止めるため、隠すときにやめる
    fn hide_window(&mut self) {
        self.hotkeys.capturing = None;
        self.remember_geometry();
        self.host.hide();
        self.shell.window_open = false;
    }

    /// ウィンドウの閉じる操作を受ける
    ///
    /// トレイがあれば隠すだけにし、無ければ終了する
    pub(super) fn close_requested(&mut self) {
        if hides_on_close(self.tray.is_available()) {
            self.hide_window();
        } else {
            self.request_exit();
        }
    }

    /// 位置とサイズを設定へ書く
    ///
    /// 変わっていなければ保存しない
    fn remember_geometry(&mut self) {
        let Some(geometry) = self.host.read_geometry() else {
            return;
        };
        if self.config.window == Some(geometry) {
            return;
        }
        self.config.window = Some(geometry);
        self.persist_config();
    }

    /// イベントループの終了時に、保存していない状態を書き切る
    ///
    /// ログオフ・シャットダウンでは tao が `Controller` を破棄せずにプロセスを終えるため、
    /// 開いたままのウィンドウの位置とサイズと、履歴の書き込みスレッドに溜まった分をここで保存する。
    /// 何度呼んでもよい
    pub(super) fn finish_session(&mut self) {
        if !self.shell.exiting && self.shell.window_open {
            self.remember_geometry();
        }
        self.history_writer.flush();
    }

    /// 位置とサイズを保存して終了する
    ///
    /// ファイル翻訳の途中なら確認し、続けるを選ばれたら終了しない
    fn request_exit(&mut self) {
        if self.shell.exiting || !self.file.confirm_exit() {
            return;
        }
        if self.shell.window_open {
            self.remember_geometry();
        }
        self.shell.exiting = true;
        self.cancel_in_flight();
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
            UiMessage::SetInput { text } => self.set_input(text),
            UiMessage::Translate { text } => self.translate_input(text),
            UiMessage::CancelTranslate => self.cancel_translate(),
            UiMessage::SetDirection { mode } => self.set_direction(mode),
            UiMessage::SetLanguages { source, target } => self.set_direction(
                DirectionMode::from_choices(parse_choice(&source), parse_choice(&target)),
            ),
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

    /// 入力欄の内容を受け取る
    ///
    /// 画面が持つ入力欄をそのまま写すだけなので、`input_rev` は進めない。
    /// 案内の作り直しは打鍵が止まってからにする
    ///
    /// # Arguments
    /// * `text` - 入力欄の文字列
    fn set_input(&mut self, text: String) {
        self.input = text;
        self.typing_until = Some(Instant::now() + HINT_DEBOUNCE);
    }

    /// 入力欄を翻訳する
    ///
    /// # Arguments
    /// * `text` - 入力欄の文字列 (画面からの最新)
    fn translate_input(&mut self, text: String) {
        self.input.clone_from(&text);
        self.request_translate(PendingKind::Gui, text);
    }

    /// 方向を切り替えて保存する
    ///
    /// # Arguments
    /// * `mode` - 新しい方向
    fn set_direction(&mut self, mode: DirectionMode) {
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
    fn set_beam_size(&mut self, beam_size: usize) {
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
    fn set_model(&mut self, family: ModelFamily) {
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

    /// 出力をクリップボードへコピーする
    fn copy_output(&mut self) {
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
    fn paste_input(&mut self) {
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
    fn clear_panes(&mut self) {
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
    fn swap_sides(&mut self) {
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
        self.set_status("入力と出力を入れ替えました", StatusTone::Neutral);
    }

    /// 訳している途中なら、欄を書き換える操作を断って伝える
    ///
    /// # Returns
    /// * `bool` - 断った場合は `true`
    fn reject_while_translating(&mut self) -> bool {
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
    fn cancel_translate(&mut self) {
        // 取り消しはすでに依頼済み。`Refresh` を `Discard` で上書きせず再取得へ進ませる
        if self.pending.is_none() || matches!(self.follow_up, FollowUp::Refresh) {
            return;
        }
        self.follow_up = FollowUp::Discard;
        self.cancel_in_flight();
        self.set_status("翻訳を取り消しています…", StatusTone::Busy);
        self.tray.set_tooltip(&format!("{APP_NAME} - 取り消し中"));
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
    }

    /// 出力欄を書き換え、画面へ反映させる
    fn replace_output(&mut self, text: &str) {
        self.output.clear();
        self.output.push_str(text);
        self.output_rev += 1;
    }
}
