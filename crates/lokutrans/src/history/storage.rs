//! 履歴ファイルの読み込み
//!
//! 先頭の識別子に続く記録を復号して順に再生し、履歴と追記できるかどうかを求める

use std::fs;
use std::path::Path;

use super::log::Chunk;
use super::{History, entry_usable};
use crate::error::{ConfigError, Error};
use crate::persist::HISTORY_LOG_MAGIC;

// ======================================================================
// 型
// ======================================================================

/// ファイルから読んだ履歴と、追記できるかどうか
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Stored {
    /// 読んだ履歴
    pub(super) history: History,
    /// そのまま追記できるときの記録の数
    pub(super) appendable_records: Option<usize>,
}

// ======================================================================
// 関数
// ======================================================================

/// 履歴ファイルを読み、追記できるかも調べる
///
/// 先頭の識別子に続く記録を順に再生する。末尾の記録が欠けている・読めないときは手前までを使い、追記はしない
///
/// # Arguments
/// * `path` - 履歴ファイルのパス
///
/// # Returns
/// * `Result<Stored, Error>` - 読んだ履歴。ファイルが無ければ空
///
/// # Errors
/// 読み込みに失敗した場合 (`Error::Io`)、または暗号化されていない / 復号できない / 内容が不正な場合 (`ConfigError::Parse`)
pub(super) fn read_stored(path: &Path) -> Result<Stored, Error> {
    if !path.is_file() {
        return Ok(Stored::default());
    }
    let bytes = fs::read(path)?;
    let body = bytes
        .strip_prefix(HISTORY_LOG_MAGIC)
        .ok_or_else(|| ConfigError::Parse("追記形式ではありません".to_owned()))?;
    let (records, complete) = crate::persist::split_records(body);
    let mut records = records.into_iter();
    let first = records
        .next()
        .ok_or_else(|| ConfigError::Parse("記録がありません".to_owned()))?;
    let mut history: History = crate::persist::open_record(first)?;
    history.sanitize();
    let mut count = 1;
    let mut appendable = complete;
    for record in records {
        match crate::persist::open_record::<Chunk>(record) {
            Ok(chunk) => {
                for entry in chunk.entries.into_iter().filter(entry_usable) {
                    history.insert_entry(entry);
                }
                count += 1;
            }
            Err(error) => {
                log::warn!("履歴の末尾の記録を読めないため、その手前までを使う: {error}");
                appendable = false;
                break;
            }
        }
    }
    Ok(Stored {
        history,
        appendable_records: appendable.then_some(count),
    })
}
