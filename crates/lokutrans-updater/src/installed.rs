//! インストール済みの実行ファイルの版
//!
//! インストーラーやコピーが成功を返しても、実際に新しい版へ置き換わったかをここで確かめる

#![expect(
    unsafe_code,
    reason = "実行ファイルの版情報の読み取り (`GetFileVersionInfoW`)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::ffi::c_void;
use std::path::Path;

use semver::Version;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::core::{HSTRING, w};

use super::paths::portable_exe_name;

// ======================================================================
// 版
// ======================================================================

/// インストール先の `lokutrans.exe` の版を返す
///
/// プレリリースの識別子はファイルの版情報に含まれないため、数値部分だけになる
///
/// # Arguments
/// * `install_dir` - `lokutrans.exe` のあるフォルダ
///
/// # Returns
/// * `Option<Version>` - 版情報を読めない場合は `None`
pub(crate) fn installed_version(install_dir: &Path) -> Option<Version> {
    file_version(&install_dir.join(portable_exe_name()))
}

/// 数値部分 (メジャー・マイナー・パッチ) が一致するか
///
/// # Arguments
/// * `installed` - インストール済みの版
/// * `expected` - 更新先の版 (`SemVer` 文字列)
///
/// # Returns
/// * `bool` - `expected` を解釈でき、数値部分が一致する場合は `true`
pub(crate) fn matches_version(installed: &Version, expected: &str) -> bool {
    Version::parse(expected).is_ok_and(|expected| {
        (installed.major, installed.minor, installed.patch)
            == (expected.major, expected.minor, expected.patch)
    })
}

/// 実行ファイルの版情報を読む
fn file_version(path: &Path) -> Option<Version> {
    let path = HSTRING::from(path.as_os_str());
    // SAFETY: `path` は NUL 終端の UTF-16 で、呼び出し完了まで生存する
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; usize::try_from(size).ok()?];
    // SAFETY: `data` は `size` バイトの書き込み可能な領域で、`path` は呼び出し完了まで生存する
    unsafe { GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast::<c_void>()) }.ok()?;

    let mut info: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` は `GetFileVersionInfoW` が書き込んだ版情報で、`info` は `data` の内部を指す
    let found = unsafe {
        VerQueryValueW(
            data.as_ptr().cast::<c_void>(),
            w!("\\"),
            &raw mut info,
            &raw mut len,
        )
    };
    if !found.as_bool() || usize::try_from(len).ok()? < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: `info` は `data` 内の `VS_FIXEDFILEINFO` を指し、長さは直前に確かめた
    // `data` のアラインメントは保証されないため、参照を作らずに読み取る
    let fixed = unsafe { info.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    Some(Version::new(
        u64::from(fixed.dwFileVersionMS >> 16),
        u64::from(fixed.dwFileVersionMS & 0xFFFF),
        u64::from(fixed.dwFileVersionLS >> 16),
    ))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_exe::system32_exe;

    /// 版情報を持つ実行ファイルの版を読めること
    #[test]
    fn file_version_reads_system_exe() {
        let path = system32_exe("msiexec.exe").expect("path");
        let version = file_version(&path).expect("version");
        assert!(version.major >= 5, "{version}");
    }

    /// 実行ファイルが無いときは版を返さないこと
    #[test]
    fn installed_version_is_none_without_exe() {
        assert!(installed_version(Path::new("missing-install-dir")).is_none());
    }

    /// 版の数値部分だけを比べること
    #[test]
    fn matches_version_compares_numeric_parts() {
        let installed = Version::new(1, 4, 0);
        assert!(matches_version(&installed, "1.4.0"));
        assert!(matches_version(&installed, "1.4.0-rc.1"));
        assert!(!matches_version(&installed, "1.4.1"));
        assert!(!matches_version(&installed, "不正"));
    }
}
