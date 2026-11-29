//! 起動時の準備
//!
//! 翻訳スレッド・トレイ・グローバルホットキー・履歴の書き込みスレッドを用意する。どれも失敗しても起動は続ける

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, PoisonError};

use global_hotkey::GlobalHotKeyEvent;
use lokutrans::{APP_NAME, AppConfig, EngineEvent, HistoryLog, TranslatorService};

use crate::desktop::history_writer::HistoryWriter;
use crate::desktop::hotkey::{self, HotkeyIds, HotkeySession, RegisteredHotkeys};
use crate::desktop::notify;
use crate::desktop::status::StatusTone;
use crate::desktop::tray::TrayUi;

/// 翻訳スレッドを起動し、失敗時は無効ハンドルとエラー表示を返す
///
/// # Arguments
/// * `config` - 常駐・beam 幅・モデルを読む設定
/// * `events` - 状態を送るチャネル
/// * `wake` - 通知のたびに呼ぶ起床処理
///
/// # Returns
/// * `(TranslatorService, bool, String, StatusTone)` - ハンドル、起動できたか、ステータス文言、色
pub(super) fn start_engine<W>(
    config: &AppConfig,
    events: Sender<EngineEvent>,
    wake: W,
) -> (TranslatorService, bool, String, StatusTone)
where
    W: Fn() + Send + Sync + 'static,
{
    match TranslatorService::start(config.resident, events, wake) {
        Ok(engine) => {
            engine.set_beam_size(config.beam_size);
            engine.set_model(config.model);
            // モデルは翻訳した方向だけ、その場で取得して読む。起動時には載せない
            let status = if config.resident {
                "準備完了"
            } else {
                "準備完了（都度読み込み）"
            };
            (engine, true, status.to_owned(), StatusTone::Ok)
        }
        Err(error) => {
            log::error!("{error}");
            notify::show(APP_NAME, &error.to_string());
            (
                TranslatorService::disabled(),
                false,
                error.to_string(),
                StatusTone::Error,
            )
        }
    }
}

/// トレイを作る。失敗しても起動を続け、無効なトレイを返す
///
/// # Arguments
/// * `config` - 常駐・方向・ホットキー表示を読む設定
///
/// # Returns
/// * `TrayUi` - トレイ。作れなければ `TrayUi::disabled()`
pub(super) fn create_tray(config: &AppConfig) -> TrayUi {
    TrayUi::new(&config.hotkeys).unwrap_or_else(|error| {
        log::error!("{error}");
        notify::show(
            APP_NAME,
            &format!("{error} 翻訳ウィンドウから操作してください。閉じると終了します"),
        );
        TrayUi::disabled()
    })
}

/// 設定どおりにグローバルホットキーを登録する
///
/// 失敗してもアプリは起動し、通知へ出す
///
/// # Arguments
/// * `config` - 登録するショートカットを読む設定
/// * `events` - 押下イベントの受信側
///
/// # Returns
/// * `(HotkeySession, Option<String>)` - 登録結果と、1 つも登録できなかったときのステータス文言
pub(super) fn register_hotkeys(
    config: &AppConfig,
    events: Receiver<GlobalHotKeyEvent>,
) -> (HotkeySession, Option<String>) {
    match hotkey::register(&config.hotkeys) {
        Ok(registration) => {
            let ids = registration.registered.ids();
            let mut status = None;
            if !registration.errors.is_empty() {
                let message = registration.errors.join("\n");
                log::error!("{message}");
                notify::show(APP_NAME, &message);
                if ids.is_empty() {
                    status = Some(message);
                }
            }
            let session = HotkeySession::new(
                Some(registration.manager),
                registration.registered,
                ids,
                events,
            );
            (session, status)
        }
        Err(error) => {
            log::error!("{error}");
            notify::show(APP_NAME, &error.to_string());
            let session = HotkeySession::new(
                None,
                RegisteredHotkeys::default(),
                HotkeyIds::default(),
                events,
            );
            (session, Some(error.to_string()))
        }
    }
}

/// 履歴の書き込みスレッドを起動する
///
/// # Arguments
/// * `log` - 書き込み先 (読み込んだ履歴から作る)
/// * `wake` - 書き込みの失敗を知らせる起床処理
///
/// # Returns
/// * `HistoryWriter` - 書き込みスレッドの窓口
pub(super) fn spawn_history_writer<W>(log: HistoryLog, wake: W) -> HistoryWriter
where
    W: Fn() + Send + Sync + 'static,
{
    let log = Mutex::new(log);
    HistoryWriter::spawn(
        move |change| {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .write(change)
        },
        wake,
    )
}
