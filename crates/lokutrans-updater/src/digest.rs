//! SHA-256 を計算しながらのサイズ上限付きコピーと 16 進化 (更新のダウンロードと、本体のモデル取得で使う)

use std::io::{self, Read, Write};

use sha2::{Digest, Sha256};

// ======================================================================
// 型
// ======================================================================

/// `copy_and_hash_limited` の失敗の種類
#[derive(Debug)]
pub enum CopyLimitedError {
    /// 中断の判定が真になった
    Cancelled,
    /// 次のチャンクで上限を超える。累積オーバーフローも上限超過として扱う
    TooLarge { written: u64, chunk: u64, cap: u64 },
    /// 読み取りの失敗
    Read(io::Error),
    /// 書き込みの失敗
    Write(io::Error),
}

// ======================================================================
// 関数
// ======================================================================

/// サイズ上限付きで読み取りながらハッシュする
///
/// 次のチャンクで上限を超えるときは、そのチャンクを書かずに打ち切る
/// 中断の判定はチャンクを読む前と、読み終えた後に呼ぶ
///
/// # Arguments
/// * `reader` - 入力
/// * `writer` - 出力
/// * `hasher` - SHA-256
/// * `cap` - 許容する最大バイト数
/// * `on_written` - 書き込み済みの累計バイト数の通知
/// * `is_cancelled` - 中断するかの判定
///
/// # Returns
/// * `Result<u64, CopyLimitedError>` - 書き込んだバイト数
///
/// # Errors
/// 読み取り・書き込み失敗、サイズ上限超過、または中断
pub fn copy_and_hash_limited<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    hasher: &mut Sha256,
    cap: u64,
    mut on_written: impl FnMut(u64),
    mut is_cancelled: impl FnMut() -> bool,
) -> Result<u64, CopyLimitedError> {
    let mut written = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if is_cancelled() {
            return Err(CopyLimitedError::Cancelled);
        }
        let n = reader.read(&mut buffer).map_err(CopyLimitedError::Read)?;
        if n == 0 {
            break;
        }

        let n_u64 = u64::try_from(n).unwrap_or(u64::MAX);
        let next = match written.checked_add(n_u64) {
            Some(next) if next <= cap => next,
            _ => {
                return Err(CopyLimitedError::TooLarge {
                    written,
                    chunk: n_u64,
                    cap,
                });
            }
        };

        writer
            .write_all(&buffer[..n])
            .map_err(CopyLimitedError::Write)?;
        hasher.update(&buffer[..n]);
        written = next;
        on_written(written);
    }
    if is_cancelled() {
        return Err(CopyLimitedError::Cancelled);
    }
    Ok(written)
}

/// バイト列を小文字16進文字列にする
///
/// # Arguments
/// * `bytes` - ダイジェストなどのバイト列
///
/// # Returns
/// * `String` - 小文字16進
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 小文字の 2 桁ずつで 16 進化すること
    #[test]
    fn to_hex_writes_lowercase_pairs() {
        assert_eq!(to_hex(&[]), "");
        assert_eq!(to_hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    }

    /// 上限を超えるチャンクは書かずに打ち切ること
    #[test]
    fn copy_rejects_over_cap_without_writing() {
        let mut reader = io::Cursor::new(b"12345".as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let err = copy_and_hash_limited(&mut reader, &mut out, &mut hasher, 4, |_| {}, || false)
            .expect_err("over cap");
        assert!(matches!(err, CopyLimitedError::TooLarge { cap: 4, .. }));
        assert_eq!(out, Vec::<u8>::new());
    }

    /// 中断の判定が真なら読む前に打ち切ること
    #[test]
    fn copy_stops_when_cancelled() {
        let mut reader = io::Cursor::new(b"1".as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let err = copy_and_hash_limited(&mut reader, &mut out, &mut hasher, 4, |_| {}, || true)
            .expect_err("cancelled");
        assert!(matches!(err, CopyLimitedError::Cancelled));
    }
}
