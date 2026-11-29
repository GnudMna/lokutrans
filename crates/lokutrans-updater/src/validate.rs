//! サーバー由来のタグ・バージョン・アセット名の検証
//!
//! これらはファイルパスと URL にそのまま埋め込まれるため、署名検証より前に
//! 単一のパス要素として安全な文字列だけを通す

use std::ffi::OsStr;
use std::path::Path;

use super::error::UpdateError;

// ======================================================================
// 定数
// ======================================================================

/// Windows が拡張子付きでもデバイスとして扱う予約名 (大文字小文字は問わない)
///
/// 番号付きの `COM1` / `LPT1` などは別途判定する
const RESERVED_DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

// ======================================================================
// パブリック関数
// ======================================================================

/// アセット名が単一のファイル名として安全か検証する
///
/// # Arguments
/// * `name` - GitHub API が返したアセット名
///
/// # Returns
/// * `Result<(), UpdateError>` - 安全なら `Ok`
///
/// # Errors
/// 区切り文字・`..`・`?`・`#` などを含み、パスや URL を壊し得る場合
pub(crate) fn validate_asset_name(name: &str) -> Result<(), UpdateError> {
    if is_safe_path_component(name) {
        Ok(())
    } else {
        Err(UpdateError::AssetNameInvalid {
            name: name.to_owned(),
        })
    }
}

/// タグまたはバージョンが単一のパス要素・URL 要素として安全か検証する
///
/// # Arguments
/// * `value` - GitHub API が返したタグ、またはそこから導いたバージョン
///
/// # Returns
/// * `Result<(), UpdateError>` - 安全なら `Ok`
///
/// # Errors
/// 区切り文字・`..`・`?`・`#` などを含み、パスや URL を壊し得る場合
pub(crate) fn validate_release_ref(value: &str) -> Result<(), UpdateError> {
    if is_safe_path_component(value) {
        Ok(())
    } else {
        Err(UpdateError::LatestVersionInvalid {
            tag: value.to_owned(),
        })
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 英数字と `.` `-` `_` `+` だけで、単一のパス要素として解釈される文字列か判定する
fn is_safe_path_component(value: &str) -> bool {
    if value.is_empty() || value.ends_with('.') {
        return false;
    }
    // 区切り文字・ドライブ指定・URL の特殊文字・空白・制御文字は文字種で除く
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
    {
        return false;
    }
    if Path::new(value).file_name() != Some(OsStr::new(value)) {
        return false;
    }
    !is_reserved_device_name(value)
}

/// 最初の `.` より前が Windows の予約デバイス名 (`NUL`, `COM1` など) か判定する
fn is_reserved_device_name(value: &str) -> bool {
    let stem = value.split('.').next().unwrap_or(value);
    let upper = stem.to_ascii_uppercase();
    if RESERVED_DEVICE_NAMES.contains(&upper.as_str()) {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|rest| matches!(rest.as_bytes(), [b'1'..=b'9']))
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際のアセット名・タグ・バージョンを通すこと
    #[test]
    fn accepts_release_names() {
        for name in [
            "lokutrans-1.2.1-x86_64.msi",
            "lokutrans-1.2.1-x86_64-pc-windows-msvc-portable.zip",
            "lokutrans-1.2.1-aarch64.MSI",
        ] {
            assert!(validate_asset_name(name).is_ok(), "{name}");
        }
        for value in ["v1.2.1", "1.2.1", "v1.0.0-rc.1+build.5"] {
            assert!(validate_release_ref(value).is_ok(), "{value}");
        }
    }

    /// パス区切り・親ディレクトリ・絶対パスを含むアセット名を拒否すること
    #[test]
    fn rejects_path_traversal_asset_names() {
        for name in [
            "",
            ".",
            "..",
            "..\\evil-x86_64.msi",
            "../evil-x86_64.msi",
            "sub/evil-x86_64.msi",
            "sub\\evil-x86_64.msi",
            "C:\\evil-x86_64.msi",
            "C:evil-x86_64.msi",
            "\\\\server\\share\\x86_64.msi",
            "/etc/x86_64.msi",
            "evil-x86_64.msi:stream",
        ] {
            assert_eq!(
                validate_asset_name(name),
                Err(UpdateError::AssetNameInvalid {
                    name: name.to_owned()
                }),
                "{name:?}"
            );
        }
    }

    /// URL を壊す文字・空白・制御文字・末尾のドットを拒否すること
    #[test]
    fn rejects_url_breaking_and_odd_characters() {
        for name in [
            "a-x86_64.msi?x=1",
            "a-x86_64.msi#frag",
            "a-x86_64%2e.msi",
            "a x86_64.msi",
            "a-x86_64.msi\n",
            "a-x86_64.msi\0",
            "a-x86_64.msi.",
            "日本語-x86_64.msi",
        ] {
            assert!(validate_asset_name(name).is_err(), "{name:?}");
        }
    }

    /// Windows の予約デバイス名を拡張子付きでも拒否すること
    #[test]
    fn rejects_reserved_device_names() {
        for name in [
            "NUL.x86_64.msi",
            "con.x86_64.msi",
            "COM1.x86_64.msi",
            "lpt9.msi",
        ] {
            assert!(validate_asset_name(name).is_err(), "{name}");
        }
        // 予約名に似ているだけの名前は通す
        for name in ["COM10.x86_64.msi", "console-x86_64.msi", "COM-x86_64.msi"] {
            assert!(validate_asset_name(name).is_ok(), "{name}");
        }
    }

    /// 不正なタグ・バージョンを `LatestVersionInvalid` で拒否すること
    #[test]
    fn rejects_unsafe_release_refs() {
        for value in [
            "",
            "..",
            "v1/../../x",
            "v1\\x",
            "v1?x",
            "v1#x",
            " v1.0.0",
            "v1.0.0\n",
        ] {
            assert_eq!(
                validate_release_ref(value),
                Err(UpdateError::LatestVersionInvalid {
                    tag: value.to_owned()
                }),
                "{value:?}"
            );
        }
    }
}
