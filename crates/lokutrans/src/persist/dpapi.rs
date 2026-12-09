//! DPAPI (`CryptProtectData`) による暗号化・復号
//!
//! 鍵は Windows が現在のユーザーのログオン資格情報から管理する。同じユーザー以外は、
//! ファイルを持ち出しても復号できない。アプリ側で鍵を保存しない

use std::io;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;
use zeroize::{Zeroize, Zeroizing};

// ======================================================================
// パブリック関数
// ======================================================================

/// 現在の Windows ユーザーだけが復号できる形へ暗号化する
///
/// # Arguments
/// * `plain` - 暗号化する本文
///
/// # Returns
/// * `io::Result<Vec<u8>>` - 暗号化済みの本文
///
/// # Errors
/// 本文が 4 GiB 以上の場合、または DPAPI の呼び出しに失敗した場合
#[expect(
    unsafe_code,
    reason = "DPAPI (`CryptProtectData` / `CryptUnprotectData`) の呼び出し。docs/dev/quality.md の Lint 方針で許可"
)]
pub(crate) fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    let input = blob_of(plain)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` は `plain` を指し、この呼び出しのあいだ生きている。
    // `output` は DPAPI が `LocalAlloc` で確保し、`take_output` が解放する
    unsafe {
        CryptProtectData(
            &raw const input,
            w!("lokutrans"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )
    }
    .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(take_output(&output))
}

/// `protect` で暗号化した本文を復号する
///
/// 復号した平文は、呼び出し側で手放すときに消去される
///
/// # Arguments
/// * `sealed` - `protect` が返した本文
///
/// # Returns
/// * `io::Result<Zeroizing<Vec<u8>>>` - 復号した本文
///
/// # Errors
/// 別のユーザー / 別の PC で暗号化された場合、本文が壊れている場合、または DPAPI の呼び出しに失敗した場合
#[expect(
    unsafe_code,
    reason = "DPAPI (`CryptProtectData` / `CryptUnprotectData`) の呼び出し。docs/dev/quality.md の Lint 方針で許可"
)]
pub(crate) fn unprotect(sealed: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let input = blob_of(sealed)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` は `sealed` を指し、この呼び出しのあいだ生きている。
    // `output` は DPAPI が `LocalAlloc` で確保し、`take_output` が解放する
    unsafe {
        CryptUnprotectData(
            &raw const input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )
    }
    .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(Zeroizing::new(take_output(&output)))
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 読み取り専用のバイト列を DPAPI の入力形式にする
///
/// # Arguments
/// * `bytes` - 入力にするバイト列
///
/// # Returns
/// * `io::Result<CRYPT_INTEGER_BLOB>` - `bytes` を指す入力。DPAPI は書き換えない
///
/// # Errors
/// 長さが `u32` に収まらない場合
fn blob_of(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| io::Error::other("DPAPI に渡せる大きさを超えています"))?;
    Ok(CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// DPAPI が確保した出力をコピーし、元の領域を消去して解放する
///
/// # Arguments
/// * `blob` - DPAPI が埋めた出力
///
/// # Returns
/// * `Vec<u8>` - 出力のコピー
#[expect(
    unsafe_code,
    reason = "DPAPI が確保した出力の読み取りと解放 (`LocalFree`)。docs/dev/quality.md の Lint 方針で許可"
)]
fn take_output(blob: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if blob.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY: DPAPI が成功したとき `pbData` は `cbData` バイトの `LocalAlloc` 領域を指す。
    // コピー後に消去して一度だけ解放し、以後は触らない
    unsafe {
        let data = std::slice::from_raw_parts_mut(blob.pbData, blob.cbData as usize);
        let copied = data.to_vec();
        data.zeroize();
        let _ = LocalFree(Some(HLOCAL(blob.pbData.cast())));
        copied
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 暗号化して復号すると元の本文に戻り、暗号文に平文が残らないこと
    #[test]
    fn protect_roundtrip_hides_plaintext() {
        let plain = "秘密の原文 secret sentence".as_bytes();
        let sealed = protect(plain).expect("protect");
        assert!(!sealed.windows(plain.len()).any(|window| window == plain));
        assert_eq!(unprotect(&sealed).expect("unprotect").as_slice(), plain);
    }

    /// 壊れた暗号文は復号を拒否すること
    #[test]
    fn unprotect_rejects_garbage() {
        assert!(unprotect(b"not a dpapi blob").is_err());
    }

    /// 暗号文を 1 バイト書き換えると復号を拒否すること
    #[test]
    fn unprotect_rejects_tampered_blob() {
        let mut sealed = protect(b"history body").expect("protect");
        let last = sealed.len() - 1;
        sealed[last] ^= 0xff;
        assert!(unprotect(&sealed).is_err());
    }
}
