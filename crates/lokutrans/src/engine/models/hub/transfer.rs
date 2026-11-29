//! サイズ上限付きのコピーと取り消し
//!
//! 読み取りながら SHA-256 を計算し、上限を超えるチャンクは書かずに打ち切る
//! 取り消し印はチャンクの合間と再試行待ちの間に見る

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lokutrans_updater::digest::{self, CopyLimitedError};
use sha2::Sha256;
use thiserror::Error;

// ======================================================================
// 定数
// ======================================================================

/// 再試行待ちを細切れにして取り消せる間隔
const FETCH_RETRY_POLL: Duration = Duration::from_millis(50);

// ======================================================================
// 型
// ======================================================================

/// `copy_and_hash_limited` の失敗の種類
#[derive(Debug, Error)]
pub(super) enum CopyError {
    /// 取り消し印が付いた
    #[error("モデル取得を取り消しました")]
    Cancelled,
    /// 次のチャンクで上限を超える。累積オーバーフローも上限超過として扱う
    #[error("ダウンロードをサイズ上限で打ち切りました (written={written} chunk={chunk} cap={cap})")]
    TooLarge { written: u64, chunk: u64, cap: u64 },
    /// 読み取りまたは書き込みの失敗
    #[error("{0}")]
    Io(#[from] io::Error),
}

// ======================================================================
// 関数
// ======================================================================

/// 取り消し印が付いているか
pub(super) fn is_cancel_requested(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// 再試行までの待ち。取り消されたら `true`
pub(super) fn sleep_cancellable(total: Duration, cancel: &AtomicBool) -> bool {
    let start = Instant::now();
    while start.elapsed() < total {
        if is_cancel_requested(cancel) {
            return true;
        }
        let remain = total.saturating_sub(start.elapsed());
        thread::sleep(remain.min(FETCH_RETRY_POLL));
    }
    is_cancel_requested(cancel)
}

/// 試行回数に応じた再試行待ち
pub(super) fn retry_backoff(attempt: u32) -> Duration {
    Duration::from_millis(400 * u64::from(attempt))
}

/// 取り消さない印
#[cfg(test)]
pub(crate) fn never_cancel() -> &'static AtomicBool {
    static FLAG: AtomicBool = AtomicBool::new(false);
    &FLAG
}

/// サイズ上限付きで読み取りながらハッシュする
///
/// 次のチャンクで上限を超えるときは、そのチャンクを書かずに打ち切る
/// チャンクの合間で取り消し印を見る
///
/// # Arguments
/// * `reader` - 入力
/// * `writer` - 出力
/// * `hasher` - SHA-256
/// * `cap` - 許容する最大バイト数 (ピンしたサイズ)
/// * `on_written` - 書き込み済みバイトの通知
/// * `cancel` - 取り消し印
///
/// # Returns
/// * `Result<u64, CopyError>` - 書き込んだバイト数
///
/// # Errors
/// 読み取り・書き込み失敗、サイズ上限超過、または取り消し
pub(super) fn copy_and_hash_limited<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    hasher: &mut Sha256,
    cap: u64,
    on_written: impl FnMut(u64),
    cancel: &AtomicBool,
) -> Result<u64, CopyError> {
    digest::copy_and_hash_limited(reader, writer, hasher, cap, on_written, || {
        is_cancel_requested(cancel)
    })
    .map_err(|error| match error {
        CopyLimitedError::Cancelled => CopyError::Cancelled,
        CopyLimitedError::TooLarge {
            written,
            chunk,
            cap,
        } => CopyError::TooLarge {
            written,
            chunk,
            cap,
        },
        CopyLimitedError::Read(error) | CopyLimitedError::Write(error) => CopyError::Io(error),
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use lokutrans_updater::digest::to_hex;
    use sha2::Digest;

    use super::*;
    use std::io::{self, Cursor};

    /// 上限ちょうどの入力はコピーできること
    #[test]
    fn copy_and_hash_limited_accepts_exact_cap() {
        let payload = b"exact-cap-payload";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let written = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            payload.len() as u64,
            |_| {},
            never_cancel(),
        )
        .expect("copy");
        assert_eq!(written, payload.len() as u64);
        assert_eq!(out, payload);
        assert_eq!(to_hex(&hasher.finalize()), to_hex(&Sha256::digest(payload)));
    }

    /// 上限を超える応答は書き込み前に打ち切ること
    #[test]
    fn copy_and_hash_limited_aborts_before_writing_overflow() {
        let payload = b"0123456789";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let err = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            4,
            |_| {},
            never_cancel(),
        )
        .expect_err("cap");
        assert!(matches!(err, CopyError::TooLarge { .. }), "{err}");
        assert_eq!(out.len(), 0);
    }

    /// 複数チャンクでも累積が上限を超えた時点で打ち切ること
    #[test]
    fn copy_and_hash_limited_aborts_after_partial_write() {
        struct Chunked<'a> {
            data: &'a [u8],
            pos: usize,
            chunk: usize,
        }

        impl Read for Chunked<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.pos >= self.data.len() {
                    return Ok(0);
                }
                let remain = self.data.len() - self.pos;
                let n = remain.min(self.chunk).min(buf.len());
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let payload = b"abcdefgh";
        let mut reader = Chunked {
            data: payload,
            pos: 0,
            chunk: 3,
        };
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let err = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            6,
            |_| {},
            never_cancel(),
        )
        .expect_err("cap");
        assert!(matches!(err, CopyError::TooLarge { .. }), "{err}");
        assert_eq!(out, b"abcdef");
    }

    /// 進捗コールバックが書き込み量を受け取ること
    #[test]
    fn copy_and_hash_limited_reports_written_bytes() {
        let payload = b"progress-bytes";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let mut seen = Vec::new();
        let written = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            payload.len() as u64,
            |n| seen.push(n),
            never_cancel(),
        )
        .expect("copy");
        assert_eq!(written, payload.len() as u64);
        assert_eq!(*seen.last().expect("progress"), written);
        let _ = seen;
    }

    /// 取り消し印があればコピーを中断すること
    #[test]
    fn copy_and_hash_limited_stops_when_cancelled() {
        let payload = b"cancel-me-please";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let cancel = AtomicBool::new(true);
        let err = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            payload.len() as u64,
            |_| {},
            &cancel,
        )
        .expect_err("cancelled");
        assert!(matches!(err, CopyError::Cancelled), "{err}");
        assert_eq!(out.len(), 0);
    }

    /// 読み取り失敗を入出力エラーとして返すこと
    #[test]
    fn copy_and_hash_limited_maps_read_errors() {
        struct Broken;

        impl Read for Broken {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::ConnectionReset, "reset"))
            }
        }

        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let err = copy_and_hash_limited(
            &mut Broken,
            &mut out,
            &mut hasher,
            4,
            |_| {},
            never_cancel(),
        )
        .expect_err("io");
        assert!(matches!(err, CopyError::Io(_)), "{err}");
        assert_eq!(out.len(), 0);
    }

    /// 再試行待ち中に取り消せること
    #[test]
    fn sleep_cancellable_returns_true_when_cancelled() {
        let cancel = AtomicBool::new(true);
        assert!(sleep_cancellable(Duration::from_secs(5), &cancel));
        let stay = AtomicBool::new(false);
        assert!(!sleep_cancellable(Duration::from_millis(10), &stay));
    }

    /// 再試行待ちが試行回数に比例すること
    #[test]
    fn retry_backoff_grows_with_attempt() {
        assert_eq!(retry_backoff(1), Duration::from_millis(400));
        assert_eq!(retry_backoff(2), Duration::from_millis(800));
    }
}
