//! トレイ・ホットキーのイベントを UI の起床へつなぐ

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use global_hotkey::GlobalHotKeyEvent;
use tray_icon::TrayIconEvent;
use tray_icon::menu::MenuEvent;

/// ホットキー・トレイ・メニューの受信口を作り、到着時に `wake` を呼ぶ
///
/// # Arguments
/// * `wake` - 受信のたびに呼ぶ起床処理 (イベントループへの起床依頼など)
///
/// # Returns
/// * `(Receiver<GlobalHotKeyEvent>, Receiver<TrayIconEvent>, Receiver<MenuEvent>)` -
///   ホットキー・トレイクリック・メニューの受信側
pub(crate) fn install_event_wakers<W>(
    wake: W,
) -> (
    Receiver<GlobalHotKeyEvent>,
    Receiver<TrayIconEvent>,
    Receiver<MenuEvent>,
)
where
    W: Fn() + Clone + Send + Sync + 'static,
{
    let (hotkey_tx, hotkey_rx) = mpsc::channel();
    let hotkey_wake = wake.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |event| {
        let _ = hotkey_tx.send(event);
        hotkey_wake();
    }));

    let (tray_tx, tray_rx) = mpsc::channel();
    let tray_wake = wake.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = tray_tx.send(event);
        tray_wake();
    }));

    let (menu_tx, menu_rx) = mpsc::channel();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_tx.send(event);
        wake();
    })));

    (hotkey_rx, tray_rx, menu_rx)
}
