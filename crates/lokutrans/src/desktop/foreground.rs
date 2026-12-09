//! ウィンドウの前面化
//!
//! tao の `set_focus` はキー入力を偽装するため、Win32 の `SetForegroundWindow` で前面に出す

#![expect(
    unsafe_code,
    reason = "ウィンドウの前面化 (`SetForegroundWindow`)。docs/dev/quality.md の Lint 方針で許可"
)]

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

// ======================================================================
// 関数
// ======================================================================

/// `HasWindowHandle` から Win32 の HWND 値を取り出す
///
/// # Arguments
/// * `handle` - tao のウィンドウ
///
/// # Returns
/// * `Option<isize>` - 取得できた HWND 値
pub(crate) fn hwnd_value(handle: &impl HasWindowHandle) -> Option<isize> {
    let raw = handle.window_handle().ok()?.as_raw();
    match raw {
        RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
        _ => None,
    }
}

/// ウィンドウを前面に出して入力フォーカスを渡す
///
/// tao の `set_focus` は前面化のために Alt の押下と解放を `SendInput` で偽装する。
/// ホットキーで呼ぶと押しっぱなしの Alt が OS 上で解放扱いになり、続けて押した
/// 修飾キー付きのホットキーが効かなくなるため、キー入力を偽装せずに前面化する
///
/// # Arguments
/// * `hwnd` - 生存中のトップレベルウィンドウ
pub(crate) fn bring_to_foreground(hwnd: isize) {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: `hwnd` は tao が保持する生存中のウィンドウで、引数はハンドルだけ
    let ok = unsafe { SetForegroundWindow(hwnd) };
    if !ok.as_bool() {
        log::debug!("ウィンドウを前面に出せませんでした");
    }
}
