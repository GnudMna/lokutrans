//! 記録ごとに DPAPI で暗号化して並べる追記形式の共通処理
//!
//! 記録は暗号文の長さ (リトルエンディアンの `u32`) と暗号文を並べたもの。
//! 末尾へ追記しても前の記録は書き直さず、途中で落ちて末尾が欠けても手前までは読める

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::dpapi::{protect, unprotect};
use crate::error::{ConfigError, Error};

// ======================================================================
// 定数
// ======================================================================

/// 記録の前に置く、暗号文の長さ (リトルエンディアンの `u32`) のバイト数
const RECORD_LEN_BYTES: usize = 4;

// ======================================================================
// 公開関数
// ======================================================================

/// 追記形式の本文を記録ごとに切り分ける
///
/// # Arguments
/// * `body` - 先頭の識別子を除いた本文
///
/// # Returns
/// * `(Vec<&[u8]>, bool)` - 長さどおりに読めた記録の暗号文と、末尾まで欠けなく切り分けられたか
pub(crate) fn split_records(body: &[u8]) -> (Vec<&[u8]>, bool) {
    let mut records = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        let Some((len, tail)) = rest.split_first_chunk::<RECORD_LEN_BYTES>() else {
            return (records, false);
        };
        let Some((record, tail)) = usize::try_from(u32::from_le_bytes(*len))
            .ok()
            .and_then(|len| tail.split_at_checked(len))
        else {
            return (records, false);
        };
        records.push(record);
        rest = tail;
    }
    (records, true)
}

/// 記録 1 つを復号して解釈する
///
/// # Arguments
/// * `sealed` - `split_records` が返した記録の暗号文
///
/// # Returns
/// * `Result<T, Error>` - 解釈した値
///
/// # Errors
/// 復号できない、または内容が不正な場合 (`ConfigError::Parse`)
pub(crate) fn open_record<T: DeserializeOwned>(sealed: &[u8]) -> Result<T, Error> {
    let plain = unprotect(sealed)
        .map_err(|error| ConfigError::Parse(format!("復号できませんでした: {error}")))?;
    let raw = std::str::from_utf8(&plain).map_err(|error| ConfigError::Parse(error.to_string()))?;
    Ok(toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?)
}

/// 値を暗号化し、長さを前に付けた記録にする
///
/// # Arguments
/// * `value` - 記録にする値
///
/// # Returns
/// * `Result<Vec<u8>, Error>` - 長さと暗号文
///
/// # Errors
/// 直列化または暗号化に失敗した場合
pub(crate) fn seal_record<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    let raw = toml::to_string(value).map_err(|error| ConfigError::Serialize(error.to_string()))?;
    let sealed = protect(raw.as_bytes())?;
    let len = u32::try_from(sealed.len())
        .map_err(|_| ConfigError::Serialize("記録が大きすぎます".to_owned()))?;
    let mut record = Vec::with_capacity(RECORD_LEN_BYTES + sealed.len());
    record.extend_from_slice(&len.to_le_bytes());
    record.extend_from_slice(&sealed);
    Ok(record)
}
