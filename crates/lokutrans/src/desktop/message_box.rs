//! モーダルのメッセージボックス
//!
//! トーストでは見逃されやすい、起動を続けられない場合の警告に使う

#![expect(
    unsafe_code,
    reason = "起動を続けられないときの警告 (`MessageBoxW`)。docs/dev/quality.md の Lint 方針で許可"
)]

use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
use windows::core::PCWSTR;

// ======================================================================
// パブリック関数
// ======================================================================

/// 警告アイコン付きのメッセージボックスを出し、閉じられるまで待つ
///
/// # Arguments
/// * `title` - タイトルバーの文字列
/// * `body` - 本文
pub fn warn(title: &str, body: &str) {
    let title = wide_null(title);
    let body = wide_null(body);
    // SAFETY: `body` と `title` は NUL 終端で、この呼び出しのあいだ生きている。親ウィンドウは持たない
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
