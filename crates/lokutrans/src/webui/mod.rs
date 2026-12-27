//! UI (wry + tao)
//!
//! 状態と操作はメインスレッドの `Controller` が持ち、画面 (`ui/`) へは状態のスナップショットを送る
//! 画面からの操作・トレイ・ホットキー・翻訳スレッドの通知は、いったんイベントループへ積んでから処理する

mod assets;
mod controller;
mod ipc;
mod view;
mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use lokutrans::{ConfigLoad, paths};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use wry::WebContext;

use controller::Controller;
use ipc::UiMessage;

// ======================================================================
// 型
// ======================================================================

/// イベントループへ積む UI の出来事
#[derive(Debug)]
enum UserEvent {
    /// トレイ・ホットキー・翻訳スレッドなどからの起床
    Wake,
    /// 画面からの操作
    Ui(UiMessage),
    /// 翻訳ウィンドウへのファイルのドラッグ
    Drop(FileDrop),
}

/// 翻訳ウィンドウへのファイルのドラッグ
///
/// WebView2 はドロップされたファイルのパスをページへ渡さないため、wry の受け口からバックエンドへ直接届ける
#[derive(Debug)]
enum FileDrop {
    /// ファイルを重ね始めた (`true`) か、離れた・取り消した (`false`)
    Hover(bool),
    /// ファイルが落とされた
    Dropped(Vec<PathBuf>),
}

/// イベントループが 1 件のイベントで行ったこと
#[derive(Debug, Clone, Copy)]
enum Turn {
    /// ループの開始
    Started,
    /// 処理しないイベント
    Ignored,
    /// イベントを処理した。`next_refresh` は次に画面を更新する時刻
    Handled { next_refresh: Option<Instant> },
    /// 処理した結果、終了が決まった
    Exiting,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 翻訳ウィンドウを作り、イベントループを回す
///
/// 終了 (トレイ・ホットキーの終了、またはトレイが無いときの閉じる操作) まで戻らない
///
/// # Arguments
/// * `loaded` - 起動前に読んだ設定
///
/// # Returns
/// * `Result<(), String>` - イベントループの終了。ウィンドウや WebView2 を用意できなければその理由
pub(crate) fn run(loaded: ConfigLoad) -> Result<(), String> {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    // WebView2 のデータは他のアプリと混ざらないよう、アプリのデータフォルダに置く
    let mut context = WebContext::new(Some(paths::data_dir().join("webview")));
    let host = window::create_main(&event_loop, &mut context, &loaded.config, proxy.clone())?;
    let queued = Arc::new(AtomicBool::new(false));
    let mut controller = Controller::new(host, loaded, waker(proxy, Arc::clone(&queued)));
    if controller.opens_on_start() {
        controller.show_window();
    }
    // トレイに常駐した。更新後の起動なら、待っている更新プログラムが成功と判定する
    lokutrans::update::notify_startup_complete();

    event_loop.run_return(|event, _, control_flow| {
        // ログオフ・シャットダウン (`WM_ENDSESSION`) では、この通知の直後にプロセスが終わる
        if matches!(event, Event::LoopDestroyed) {
            controller.finish_session();
            return;
        }
        // 終了を決めた後に届いたイベントでは、何もせず抜けるのを待つ
        if controller.exiting() {
            *control_flow = ControlFlow::Exit;
            return;
        }
        let started = matches!(event, Event::NewEvents(StartCause::Init));
        let handled = match event {
            Event::UserEvent(UserEvent::Wake) => {
                queued.store(false, Ordering::Release);
                true
            }
            Event::UserEvent(UserEvent::Ui(message)) => {
                controller.apply(message);
                true
            }
            Event::UserEvent(UserEvent::Drop(drop)) => {
                controller.file_drop(drop);
                true
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                controller.close_requested();
                true
            }
            // 打鍵が止まったあとの案内の作り直しと、履歴の経過時間の数え直し
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => true,
            _ => false,
        };
        let turn = if handled {
            controller.pump();
            controller.publish();
            if controller.exiting() {
                Turn::Exiting
            } else {
                Turn::Handled {
                    next_refresh: controller.next_refresh(),
                }
            }
        } else if started {
            Turn::Started
        } else {
            Turn::Ignored
        };
        *control_flow = next_control_flow(*control_flow, turn);
    });
    // トレイアイコンを消し、履歴の書き込みを終えてからウィンドウを閉じる
    drop(controller);
    Ok(())
}

// ======================================================================
// プライベート関数
// ======================================================================

/// イベントを受けた後の `ControlFlow` を決める
///
/// 処理しないイベントで書き換えると、予約した `WaitUntil` が消える
///
/// # Arguments
/// * `current` - いまの `ControlFlow`
/// * `turn` - このイベントで行ったこと
///
/// # Returns
/// * `ControlFlow` - 次の待ち方
fn next_control_flow(current: ControlFlow, turn: Turn) -> ControlFlow {
    match turn {
        // 初期値の `Poll` のままでは待たずに回り続ける
        Turn::Started => ControlFlow::Wait,
        Turn::Ignored => current,
        // 予定が無ければ、期限を過ぎた `WaitUntil` を残さず `Wait` に戻す
        Turn::Handled { next_refresh } => {
            next_refresh.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        }
        Turn::Exiting => ControlFlow::Exit,
    }
}

/// 別スレッドからイベントループを起こす関数を作る
///
/// 積んだ起床が処理されるまでは重ねて積まない
///
/// # Arguments
/// * `proxy` - イベントループへ積む窓口
/// * `queued` - 起床を積んだままか。イベントループが受け取ったら下ろす
///
/// # Returns
/// * `impl Fn() + Clone + Send + Sync + 'static` - 起床処理
fn waker(
    proxy: EventLoopProxy<UserEvent>,
    queued: Arc<AtomicBool>,
) -> impl Fn() + Clone + Send + Sync + 'static {
    move || {
        if !queued.swap(true, Ordering::AcqRel) && proxy.send_event(UserEvent::Wake).is_err() {
            // イベントループが終わった後の起床は捨てる
            queued.store(false, Ordering::Release);
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tao::event_loop::ControlFlow;

    use super::{Turn, next_control_flow};

    /// 処理しないイベントでは予約した更新時刻を残すこと
    #[test]
    fn ignored_event_keeps_scheduled_refresh() {
        let deadline = Instant::now() + Duration::from_secs(1);
        let scheduled = next_control_flow(
            ControlFlow::Wait,
            Turn::Handled {
                next_refresh: Some(deadline),
            },
        );
        // 処理の直後に届く `MainEventsCleared` などを想定
        assert_eq!(
            next_control_flow(scheduled, Turn::Ignored),
            ControlFlow::WaitUntil(deadline)
        );
    }

    /// 更新予定が無ければ期限を過ぎた予約を残さないこと
    #[test]
    fn handled_event_without_refresh_waits() {
        let expired = ControlFlow::WaitUntil(Instant::now());
        let turn = Turn::Handled { next_refresh: None };
        assert_eq!(next_control_flow(expired, turn), ControlFlow::Wait);
    }

    /// 開始時は初期値の `Poll` から待機へ移ること
    #[test]
    fn start_waits_instead_of_polling() {
        assert_eq!(
            next_control_flow(ControlFlow::Poll, Turn::Started),
            ControlFlow::Wait
        );
    }

    /// 終了が決まればループを抜けること
    #[test]
    fn exiting_leaves_loop() {
        assert_eq!(
            next_control_flow(ControlFlow::Wait, Turn::Exiting),
            ControlFlow::Exit
        );
    }
}
