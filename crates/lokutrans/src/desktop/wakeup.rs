//! 多重起動を検出し、既存インスタンスへ翻訳ウィンドウ表示を依頼する
//!
//! 検出は名前付きミューテックス、表示依頼は名前付きイベントで行い、待機スレッドが UI を起こす

#![expect(
    unsafe_code,
    reason = "名前付きミューテックスとイベント (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use lokutrans::update::INSTANCE_MUTEX_NAME;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForMultipleObjects,
};
use windows::core::{HSTRING, PCWSTR, w};

// ======================================================================
// 定数
// ======================================================================

const SHOW_EVENT: PCWSTR = if cfg!(debug_assertions) {
    w!("Local\\lokutrans-GnudMna-debug-show")
} else {
    w!("Local\\lokutrans-GnudMna-show")
};

// ======================================================================
// 多重起動の防止
// ======================================================================

/// 起動中であることを示す名前付きミューテックスの所有権
///
/// 生存中は後から起動した側が既存インスタンスを検出できる。ドロップでハンドルを閉じる
pub(crate) struct InstanceLock(HANDLE);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // SAFETY: ハンドルはこの型が所有し、ここで一度だけ閉じる
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// 多重起動を検出し、最初のインスタンスなら起動中の印を取得する
///
/// # Returns
/// * `Result<Option<InstanceLock>>` - 最初のインスタンスなら `Some`、既存インスタンスがあれば `None`
///
/// # Errors
/// ミューテックスを作成できない場合
pub(crate) fn acquire_instance_lock() -> windows::core::Result<Option<InstanceLock>> {
    // 名前は更新プログラムが常駐アプリの終了を確かめるときにも使う
    let name = HSTRING::from(INSTANCE_MUTEX_NAME);
    let handle = unsafe {
        // SAFETY: `name` は NUL 終端で、この呼び出しのあいだ生きている。セッション内の名前付きミューテックスで、既存があれば開いて返す
        CreateMutexW(None, false, &name)
    }?;
    // 成功時も既存を開いた場合は最終エラーが ERROR_ALREADY_EXISTS になる
    // SAFETY: 引数のない最終エラーの取得で、直前の `CreateMutexW` の結果を読む
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: `handle` は直前に開いた有効なハンドルで、他に渡していない
        let _ = unsafe { CloseHandle(handle) };
        return Ok(None);
    }
    Ok(Some(InstanceLock(handle)))
}

// ======================================================================
// 表示要求の待ち受け
// ======================================================================

/// 表示依頼イベントと待機スレッドの所有権
///
/// ドロップで終了用イベントを通知し、待機スレッドの終了を待ってからハンドルを閉じる
pub(crate) struct ShowListener {
    show: HANDLE,
    stop: HANDLE,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: `HANDLE` は名前付きイベントと無名イベントへの参照で、どのスレッドからでも使える。閉じるのはこの型の `Drop` のみ
unsafe impl Send for ShowListener {}

impl Drop for ShowListener {
    fn drop(&mut self) {
        // SAFETY: `stop` はこの型が所有する有効なイベントハンドル
        let signaled = unsafe { SetEvent(self.stop) }.is_ok();
        if signaled {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        } else {
            // 通知できないと待機が終わらず join で固まるため、スレッドは切り離す
            log::warn!("表示依頼の待機スレッドへ終了を通知できません");
        }
        // 待機スレッドが終わった後 (または切り離し時は待機を諦めた後) に閉じる
        for handle in [self.show, self.stop] {
            if !handle.is_invalid() {
                // SAFETY: 各ハンドルはこの型が所有し、ここで一度だけ閉じる
                let _ = unsafe { CloseHandle(handle) };
            }
        }
    }
}

/// 表示依頼の受信口を作り、到着時に `wake` を呼ぶ
///
/// # Arguments
/// * `wake` - 表示依頼のたびに呼ぶ起床処理 (イベントループへの起床依頼など)
///
/// # Returns
/// * `(Receiver<()>, Option<ShowListener>)` - 表示依頼の受信側とイベントハンドル
pub(crate) fn listen<W>(wake: W) -> (Receiver<()>, Option<ShowListener>)
where
    W: Fn() + Send + 'static,
{
    let show = match unsafe {
        // SAFETY: 名前は静的な NUL 終端文字列。セッション内の名前付きイベントで、既存があれば開いて返す
        CreateEventW(None, false, false, SHOW_EVENT)
    } {
        Ok(handle) => handle,
        Err(error) => {
            log::warn!("表示依頼イベントを作成できません: {error}");
            let (_tx, rx) = mpsc::channel();
            return (rx, None);
        }
    };
    let stop = match unsafe {
        // SAFETY: 無名の手動リセットイベントを作るだけで、渡すポインタは null
        CreateEventW(None, true, false, PCWSTR::null())
    } {
        Ok(handle) => handle,
        Err(error) => {
            log::warn!("終了用イベントを作成できません: {error}");
            // SAFETY: `show` は直前に作った有効なハンドルで、他に渡していない
            let _ = unsafe { CloseHandle(show) };
            let (_tx, rx) = mpsc::channel();
            return (rx, None);
        }
    };

    let (tx, rx) = mpsc::channel();
    let show_raw = show.0 as isize;
    let stop_raw = stop.0 as isize;
    let thread = std::thread::spawn(move || {
        let handles = [
            HANDLE(show_raw as *mut core::ffi::c_void),
            HANDLE(stop_raw as *mut core::ffi::c_void),
        ];
        loop {
            let result = unsafe {
                // SAFETY: 両ハンドルは `ShowListener` が所有し、このスレッドの終了後にだけ閉じられる
                // 表示依頼 (添字 0) か終了通知 (添字 1) を待つ
                WaitForMultipleObjects(&handles, false, INFINITE)
            };
            if result != WAIT_OBJECT_0 {
                break;
            }
            if tx.send(()).is_err() {
                break;
            }
            wake();
        }
    });

    (
        rx,
        Some(ShowListener {
            show,
            stop,
            thread: Some(thread),
        }),
    )
}

// ======================================================================
// 表示要求の送信
// ======================================================================

/// 既存インスタンスへ翻訳ウィンドウの表示を依頼する
///
/// # Returns
/// * `bool` - 既存インスタンスへ届いたら `true`
#[must_use]
pub(crate) fn request_show() -> bool {
    let Ok(handle) = (unsafe {
        // SAFETY: 名前は静的な NUL 終端文字列で、既存インスタンスが作った表示依頼イベントを開くだけ
        OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT)
    }) else {
        return false;
    };
    let ok = unsafe {
        // SAFETY: `handle` は直前に開いた有効なイベントハンドルで、待機中の既存インスタンスを起こす
        SetEvent(handle)
    }
    .is_ok();
    // SAFETY: `handle` はこの関数が開いたもので、ここで一度だけ閉じる
    let _ = unsafe { CloseHandle(handle) };
    ok
}
