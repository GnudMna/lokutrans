//! モデル配置先のディスク空き容量
//!
//! 取得で増える使用量を見て、足りなければ書き込み前に止める

#![expect(
    unsafe_code,
    reason = "配置先の空き容量の取得 (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::io;
use std::path::Path;

use crate::error::{Error, ModelError};

// ======================================================================
// 定数
// ======================================================================

/// ファイルシステム余裕。取得する分に足す
pub const DISK_MARGIN_BYTES: u64 = 64 * 1024 * 1024;

// ======================================================================
// パブリック関数
// ======================================================================

/// 取得と配置に必要なバイト数を返す
///
/// 未取得分に余裕を足す。配置と旧モデルの退避は改名で済むので足さない
///
/// # Arguments
/// * `remaining_download` - これから取るバイト
///
/// # Returns
/// * `u64` - 空きとして必要なバイト
#[must_use]
pub const fn fetch_space_needed(remaining_download: u64) -> u64 {
    remaining_download.saturating_add(DISK_MARGIN_BYTES)
}

/// 空きが必要量以上か
///
/// # Arguments
/// * `available` - 呼び出し元に使える空きバイト
/// * `needed` - 必要なバイト
///
/// # Returns
/// * `bool` - 足りていれば `true`
#[must_use]
pub const fn has_enough_space(available: u64, needed: u64) -> bool {
    available >= needed
}

/// 配置先ボリュームの空きを見て、足りなければ失敗する
///
/// 空きの取得自体に失敗したときも書き込み前に止める
///
/// # Arguments
/// * `path` - 空きを見るディレクトリ (無ければ作る)
/// * `needed` - 必要なバイト
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 空きが `needed` 未満、または空きを確認できない場合
pub fn ensure_space(path: &Path, needed: u64) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if !path.exists() {
        std::fs::create_dir_all(path)?;
    }
    match available_bytes(path) {
        Ok(available) => check_space(path, needed, available),
        Err(error) => Err(space_query_error(path, &error)),
    }
}

/// 空き確認失敗を `DiskQueryFailed` にする
///
/// # Arguments
/// * `path` - 空きを見ようとした配置先
/// * `error` - API の失敗
///
/// # Returns
/// * `Error` - `ModelError::DiskQueryFailed`
fn space_query_error(path: &Path, error: &io::Error) -> Error {
    log::warn!(
        "ディスクの空き容量を取得できません: {error}。配置先: {}",
        path.display()
    );
    ModelError::DiskQueryFailed {
        path: path.to_path_buf(),
        detail: error.to_string(),
    }
    .into()
}

/// 空きと必要量を比較する
///
/// # Arguments
/// * `path` - 配置先 (エラー表示用)
/// * `needed` - 必要なバイト
/// * `available` - 呼び出し元に使える空きバイト
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 空きが `needed` 未満の場合
pub fn check_space(path: &Path, needed: u64, available: u64) -> Result<(), Error> {
    if has_enough_space(available, needed) {
        return Ok(());
    }
    Err(ModelError::InsufficientDisk {
        needed,
        available,
        path: path.to_path_buf(),
    }
    .into())
}

/// 指定パスがあるボリュームの、呼び出し元に使える空きバイトを返す
///
/// # Arguments
/// * `path` - 既存のディレクトリ
///
/// # Returns
/// * `io::Result<u64>` - `GetDiskFreeSpaceExW` の空き
///
/// # Errors
/// API 呼び出しに失敗した場合
pub fn available_bytes(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    // SAFETY: `wide` は NUL 終端で、この呼び出しのあいだ生きている
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&raw mut available), None, None) }
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(available)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 必要量は未取得分 + 余裕であること
    #[test]
    fn fetch_space_needed_adds_only_margin() {
        assert_eq!(fetch_space_needed(40), 40 + DISK_MARGIN_BYTES);
    }

    /// 空きが必要量以上なら通すこと
    #[test]
    fn check_space_accepts_enough() {
        check_space(Path::new(r"C:\models"), 100, 100).expect("enough");
        check_space(Path::new(r"C:\models"), 100, 101).expect("more");
    }

    /// 空き確認失敗は `DiskQueryFailed` になり取得を止めること
    #[test]
    fn space_query_error_is_disk_blocked() {
        let error = space_query_error(
            Path::new(r"D:\usb\data\models"),
            &io::Error::other("access denied"),
        );
        assert!(error.is_disk_blocked());
        assert!(!error.is_insufficient_disk());
        assert!(error.to_string().contains(r"D:\usb\data\models"));
        assert!(error.to_string().contains("access denied"));
    }

    /// 空きが足りなければ `InsufficientDisk` になること
    #[test]
    fn check_space_rejects_short() {
        let error = check_space(Path::new(r"D:\usb\data\models"), 200, 50).expect_err("short");
        assert!(error.is_insufficient_disk());
        match error {
            Error::Model(ModelError::InsufficientDisk {
                needed,
                available,
                path,
            }) => {
                assert_eq!(needed, 200);
                assert_eq!(available, 50);
                assert_eq!(path, Path::new(r"D:\usb\data\models"));
            }
            other => panic!("unexpected {other}"),
        }
    }

    /// 一時ディレクトリの空きを取得できること
    #[test]
    fn available_bytes_reads_temp_volume() {
        let dir = std::env::temp_dir();
        let available = available_bytes(&dir).expect("query");
        assert!(available > 0);
    }
}
