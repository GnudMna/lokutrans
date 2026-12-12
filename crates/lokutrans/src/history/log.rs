//! 履歴ファイルへの追記と書き直し
//!
//! 書き込みスレッドへ渡す変更 (`HistoryChange`) と、追記・書き直しを使い分ける書き込み先 (`HistoryLog`) を持つ

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{History, HistoryEntry, HistoryLoad};
use crate::error::Error;
use crate::paths;

// ======================================================================
// 定数
// ======================================================================

/// ファイルの記録がこの数に達したら、次の書き込みで全体を 1 つの記録に書き直す
///
/// 上限を超えて押し出された古い履歴は、書き直すまでファイルに (暗号化したまま) 残る
pub(super) const MAX_LOG_RECORDS: usize = 64;

// ======================================================================
// 型
// ======================================================================

/// 履歴の保存すべき変更
///
/// 書き込みスレッドへ渡す単位。溜まった変更は `merge` で 1 つにまとめる
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryChange {
    /// 履歴の全体を書き直す (消した内容をファイルに残さないために使う)
    Replace(History),
    /// 足した履歴を末尾へ追記する (古い順)
    Append(Vec<HistoryEntry>),
}

/// 履歴ファイルの先頭より後ろに追記する、足した履歴のまとまり
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Chunk {
    /// 足した履歴 (古い順)
    #[serde(default)]
    pub(super) entries: Vec<HistoryEntry>,
}

/// 履歴ファイルへの書き込み
///
/// 書き込み先と同じ内容を内部に持ち、足した履歴の追記と全体の書き直しを使い分ける
/// 書き込みスレッドだけが持つ
#[derive(Debug)]
pub struct HistoryLog {
    /// 書き込み先
    path: PathBuf,
    /// ファイルと同じ内容の履歴
    mirror: History,
    /// ファイルにある記録の数
    records: usize,
    /// 次の書き込みで追記せずに全体を書き直すか
    needs_rewrite: bool,
}

impl HistoryChange {
    /// 後から来た変更を重ねて 1 つにまとめる
    ///
    /// 書き込み中に溜まった変更を 1 回の書き込みにするために使う
    ///
    /// # Arguments
    /// * `self` - 先に来た変更
    /// * `next` - 後から来た変更
    ///
    /// # Returns
    /// * `Self` - 2 つを順に適用した結果と同じになる変更
    #[must_use]
    pub fn merge(self, next: Self) -> Self {
        match (self, next) {
            (_, replace @ Self::Replace(_)) => replace,
            (Self::Replace(mut history), Self::Append(added)) => {
                for entry in added {
                    history.insert_entry(entry);
                }
                Self::Replace(history)
            }
            (Self::Append(mut pending), Self::Append(added)) => {
                pending.extend(added);
                Self::Append(pending)
            }
        }
    }
}

impl HistoryLog {
    /// 既定パスの履歴ファイルへ書く用意をする
    ///
    /// # Arguments
    /// * `loaded` - 起動時に読んだ履歴
    ///
    /// # Returns
    /// * `Self` - 読んだ履歴を内容として持つ書き込み先
    #[must_use]
    pub fn for_default_path(loaded: &HistoryLoad) -> Self {
        Self::for_loaded(&paths::history_file(), loaded)
    }

    /// 読んだ履歴を内容として持つ書き込み先を作る
    ///
    /// # Arguments
    /// * `path` - 履歴ファイルのパス
    /// * `loaded` - そのファイルから読んだ履歴
    ///
    /// # Returns
    /// * `Self` - 書き込み先
    pub(super) fn for_loaded(path: &Path, loaded: &HistoryLoad) -> Self {
        Self::new(
            path.to_path_buf(),
            loaded.history.clone(),
            loaded.appendable_records,
        )
    }

    /// 書き込み先を作る
    ///
    /// # Arguments
    /// * `path` - 履歴ファイルのパス
    /// * `history` - ファイルにある履歴
    /// * `appendable_records` - そのまま追記できるときのファイルの記録の数。`None` なら最初の書き込みで書き直す
    ///
    /// # Returns
    /// * `Self` - 書き込み先
    #[must_use]
    pub fn new(path: PathBuf, history: History, appendable_records: Option<usize>) -> Self {
        Self {
            path,
            mirror: history,
            records: appendable_records.unwrap_or(0),
            needs_rewrite: appendable_records.is_none(),
        }
    }

    /// 変更をファイルへ書く
    ///
    /// 足しただけなら暗号化するのは足した分だけ。全体の置き換え、前回の失敗の後、記録が増えすぎたときは全体を書き直す
    ///
    /// # Arguments
    /// * `self` - 書き込み先
    /// * `change` - 書く変更
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 暗号化、書き込み、または差し替えに失敗した場合。次の書き込みは全体を書き直す
    pub fn write(&mut self, change: HistoryChange) -> Result<(), Error> {
        let entries = match change {
            HistoryChange::Replace(history) => {
                self.mirror = history;
                return self.rewrite();
            }
            HistoryChange::Append(entries) => entries,
        };
        if entries.is_empty() {
            return Ok(());
        }
        for entry in &entries {
            self.mirror.insert_entry(entry.clone());
        }
        if self.needs_rewrite || self.records >= MAX_LOG_RECORDS {
            return self.rewrite();
        }
        let result = crate::persist::seal_record(&Chunk { entries })
            .and_then(|record| Ok(crate::persist::append_synced(&self.path, &record)?));
        match result {
            Ok(()) => self.records += 1,
            // どこまで書けたか分からないため、次は全体を書き直す
            Err(_) => self.needs_rewrite = true,
        }
        result
    }

    /// 内容の全体を 1 つの記録にして書き直す
    ///
    /// # Errors
    /// 暗号化、書き込み、または差し替えに失敗した場合
    fn rewrite(&mut self) -> Result<(), Error> {
        let result = self.mirror.save_to(&self.path);
        self.needs_rewrite = result.is_err();
        if result.is_ok() {
            self.records = 1;
        }
        result
    }
}
