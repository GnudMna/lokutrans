//! Windows 標準コマンドのフルパス解決
//!
//! `PATH` やアプリと同じフォルダに置かれた同名ファイルを起動しないよう、
//! `msiexec` などはシステムフォルダ配下のフルパスで呼ぶ

#![expect(
    unsafe_code,
    reason = "システムフォルダの取得 (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::MAX_PATH;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};

// ======================================================================
// パブリック関数
// ======================================================================

/// システムフォルダ (`System32`) 配下の実行ファイルのフルパスを返す
///
/// # Arguments
/// * `file_name` - 実行ファイル名 (例: `cmd.exe`)
///
/// # Returns
/// * `io::Result<PathBuf>` - 実行ファイルのフルパス
///
/// # Errors
/// システムフォルダを取得できない場合
pub fn system32_exe(file_name: &str) -> io::Result<PathBuf> {
    // SAFETY: 渡すのは長さ付きの書き込み可能なスライスで、API は長さ以内にしか書かない
    let dir = query_dir(|buf| unsafe { GetSystemDirectoryW(Some(buf)) })?;
    Ok(dir.join(file_name))
}

/// Windows フォルダ配下の実行ファイルのフルパスを返す
///
/// ターミナルサービス環境でもユーザー別ではなく共有の Windows フォルダを使う
///
/// # Arguments
/// * `file_name` - 実行ファイル名 (例: `explorer.exe`)
///
/// # Returns
/// * `io::Result<PathBuf>` - 実行ファイルのフルパス
///
/// # Errors
/// Windows フォルダを取得できない場合
pub fn windows_dir_exe(file_name: &str) -> io::Result<PathBuf> {
    // SAFETY: 渡すのは長さ付きの書き込み可能なスライスで、API は長さ以内にしか書かない
    let dir = query_dir(|buf| unsafe { GetSystemWindowsDirectoryW(Some(buf)) })?;
    Ok(dir.join(file_name))
}

// ======================================================================
// プライベート関数
// ======================================================================

/// ディレクトリ取得 API を呼び、足りなければバッファを広げて取り直す
///
/// # Arguments
/// * `query` - バッファを受け取り、成功時は書き込んだ文字数、不足時は必要な文字数 (終端込み) を返す関数
///
/// # Errors
/// API が `0` を返した場合
fn query_dir(mut query: impl FnMut(&mut [u16]) -> u32) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; MAX_PATH as usize];
    loop {
        let len = query(&mut buf) as usize;
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len < buf.len() {
            buf.truncate(len);
            return Ok(PathBuf::from(OsString::from_wide(&buf)));
        }
        buf.resize(len, 0);
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// `System32` 配下の既存の `cmd.exe` を絶対パスで返すこと
    #[test]
    fn system32_exe_resolves_existing_cmd() {
        let path = system32_exe("cmd.exe").expect("system dir");
        assert!(path.is_absolute());
        assert!(path.is_file(), "{}", path.display());
    }

    /// Windows フォルダ配下の既存の `explorer.exe` を絶対パスで返すこと
    #[test]
    fn windows_dir_exe_resolves_existing_explorer() {
        let path = windows_dir_exe("explorer.exe").expect("windows dir");
        assert!(path.is_absolute());
        assert!(path.is_file(), "{}", path.display());
    }

    /// バッファ不足時は必要な長さへ広げて取り直すこと
    #[test]
    fn query_dir_grows_buffer_when_too_small() {
        let long = "C:\\".to_owned() + &"a".repeat(400);
        let wide: Vec<u16> = long.encode_utf16().collect();
        let path = query_dir(|buf| {
            if buf.len() <= wide.len() {
                // 不足時は終端込みの必要文字数を返す
                u32::try_from(wide.len() + 1).unwrap()
            } else {
                buf[..wide.len()].copy_from_slice(&wide);
                u32::try_from(wide.len()).unwrap()
            }
        })
        .expect("query");
        assert_eq!(path, PathBuf::from(long));
    }
}
