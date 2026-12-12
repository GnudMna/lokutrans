//! 子プロセスを本体と道連れにするジョブオブジェクト
//!
//! 本体が異常終了してもハンドルの解放で OS が子プロセスを止め、`llama-server` とモデルのメモリが残らないようにする

#![expect(
    unsafe_code,
    reason = "子プロセスを止めるジョブオブジェクト (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::core::PCWSTR;

// ======================================================================
// 型
// ======================================================================

/// 最後のハンドルを閉じると中のプロセスをすべて止めるジョブオブジェクト
///
/// ハンドルはこの値だけが持つ。本体のプロセスが終わったときも OS がハンドルを閉じるので、中の子プロセスは残らない
pub(super) struct KillOnCloseJob {
    handle: HANDLE,
}

// SAFETY: ジョブオブジェクトのハンドルはスレッドに結び付かないカーネルオブジェクトで、どのスレッドから閉じてもよい
unsafe impl Send for KillOnCloseJob {}

impl KillOnCloseJob {
    /// 名前の無いジョブオブジェクトを作り、閉じたら中を止める設定にする
    ///
    /// # Returns
    /// * `io::Result<Self>` - 作ったジョブオブジェクト
    ///
    /// # Errors
    /// 作成または設定に失敗した場合
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: セキュリティ属性と名前を渡さずに新しく作る。戻ったハンドルは下の `Self` が所有し、`Drop` で閉じる
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io::Error::from)?;
        let job = Self { handle };

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            .map_err(|_| io::Error::other("ジョブオブジェクトの設定が大きすぎます"))?;
        // SAFETY: `job.handle` は上で作った有効なハンドル。`info` はこの呼び出しのあいだ生きていて、`size` はその型の大きさ
        unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size,
            )
        }
        .map_err(io::Error::from)?;
        Ok(job)
    }

    /// 子プロセスをジョブへ入れる
    ///
    /// # Arguments
    /// * `self` - ジョブオブジェクト
    /// * `child` - 入れる子プロセス
    ///
    /// # Errors
    /// プロセスがすでに終わっているなどで入れられない場合
    pub(super) fn assign(&self, child: &Child) -> io::Result<()> {
        let process = HANDLE(child.as_raw_handle());
        // SAFETY: `child` を借りているあいだ、そのプロセスハンドルは閉じられず有効。ジョブのハンドルは `self` が所有する
        unsafe { AssignProcessToJobObject(self.handle, process) }.map_err(io::Error::from)
    }
}

impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        // SAFETY: `handle` はこの値だけが持ち、ここで一度だけ閉じる。閉じると中のプロセスを OS が止める
        if let Err(error) = unsafe { CloseHandle(self.handle) } {
            log::warn!("ジョブオブジェクトを閉じられませんでした: {error}");
        }
    }
}
