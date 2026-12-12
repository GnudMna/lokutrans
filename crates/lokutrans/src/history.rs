//! 翻訳履歴
//!
//! 成功した翻訳の原文・訳文・方向・時刻を残し、件数が上限を超えたら古いものから捨てる
//! 保存は記録ごとに DPAPI で暗号化した追記形式。翻訳を足すたびに全体を書き直さず、足した 1 件だけを末尾へ追記する。
//! 消す操作や記録が増えすぎたときは、消した内容が残らないよう全体を書き直す
//! 一覧向けの表示は `entry`、書き込みは `log`、読み込みは `storage` に置く

mod entry;
mod log;
mod storage;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::detect::TranslationDirection;
use crate::error::Error;
use crate::paths;
use crate::persist::HISTORY_LOG_MAGIC;
use storage::{Stored, read_stored};

pub(crate) use entry::format_age;
pub use log::{HistoryChange, HistoryLog};

// ======================================================================
// 定数
// ======================================================================

/// 残す履歴の上限 (新しい方から)
pub const MAX_HISTORY_ENTRIES: usize = 80;
/// 1 件あたりの原文 / 訳文の最大文字数
const MAX_TEXT_CHARS: usize = 16_000;

// ======================================================================
// 型
// ======================================================================

/// 1 件の翻訳履歴
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// 翻訳した原文
    pub input: String,
    /// 翻訳結果
    pub output: String,
    /// 使った方向
    pub direction: TranslationDirection,
    /// UNIX 秒 (記録時刻)
    pub unix_secs: u64,
}

/// 履歴の読み込み結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLoad {
    /// 使う履歴
    pub history: History,
    /// 以後保存してよいか
    pub persistable: bool,
    /// 壊れて退避したときなどの説明
    pub warning: Option<String>,
    /// ファイルへそのまま追記できるときの記録の数。`None` なら最初の保存で全体を書き直す
    pub appendable_records: Option<usize>,
}

/// 翻訳履歴
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// 新しいものが先頭
    #[serde(default)]
    pub entries: Vec<HistoryEntry>,
}

impl History {
    /// 既定パスから履歴を読む
    ///
    /// ファイルが無いときは空。壊れているときは退避して空にする
    ///
    /// # Returns
    /// * `HistoryLoad` - 使う履歴と、以後保存してよいか
    #[must_use]
    pub fn load() -> HistoryLoad {
        let path = paths::history_file();
        crate::persist::adopt_installed_file(&paths::installed_history_file(), &path, "履歴");
        Self::load_recovering(&path)
    }

    /// 指定パスから読み、壊れていれば退避する
    ///
    /// # Arguments
    /// * `path` - 読み込み元
    ///
    /// # Returns
    /// * `HistoryLoad` - 使う履歴
    #[must_use]
    pub fn load_recovering(path: &Path) -> HistoryLoad {
        let loaded = crate::persist::load_recovering(path, read_stored, |path, error| {
            crate::persist::recover_corrupt(
                path,
                error,
                crate::persist::TomlKind::HISTORY,
                Some(|stored: &Stored, path| stored.history.save_to(path)),
            )
        });
        HistoryLoad {
            history: loaded.value.history,
            persistable: loaded.persistable,
            warning: loaded.warning,
            appendable_records: loaded.value.appendable_records,
        }
    }

    /// 指定パスから読む
    ///
    /// 記録ごとに暗号化した追記形式を復号して読む。追記形式でないファイルは不正として扱う
    ///
    /// # Arguments
    /// * `path` - 履歴ファイルのパス
    ///
    /// # Returns
    /// * `Result<Self, Error>` - 読み込んだ履歴
    ///
    /// # Errors
    /// ファイルはあるが復号できない、または内容が不正な場合
    pub fn load_from(path: &Path) -> Result<Self, Error> {
        read_stored(path).map(|stored| stored.history)
    }

    /// 既定パスへ保存する
    ///
    /// # Arguments
    /// * `self` - 保存する履歴
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 書き込みまたは差し替えに失敗した場合
    pub fn save(&self) -> Result<(), Error> {
        self.save_to(&paths::history_file())
    }

    /// 指定パスへ全体を暗号化して原子的に保存する
    ///
    /// 現在の Windows ユーザーだけが復号できる (DPAPI)。追記形式の先頭の記録になる
    ///
    /// # Arguments
    /// * `self` - 保存する履歴
    /// * `path` - 書き込み先
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 暗号化、書き込み、または差し替えに失敗した場合
    pub fn save_to(&self, path: &Path) -> Result<(), Error> {
        let record = crate::persist::seal_record(self)?;
        let mut bytes = Vec::with_capacity(HISTORY_LOG_MAGIC.len() + record.len());
        bytes.extend_from_slice(HISTORY_LOG_MAGIC);
        bytes.extend_from_slice(&record);
        crate::persist::write_atomic(path, &bytes)?;
        Ok(())
    }

    fn sanitize(&mut self) {
        self.entries.retain(entry_usable);
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
    }

    /// 成功した翻訳を先頭へ足す
    ///
    /// 直前と同じ原文・訳文・方向なら時刻だけ更新する
    ///
    /// # Arguments
    /// * `self` - 履歴
    /// * `input` - 原文
    /// * `output` - 訳文
    /// * `direction` - 使った方向
    ///
    /// # Returns
    /// * `bool` - 追加または更新したら `true`
    pub fn record(&mut self, input: &str, output: &str, direction: TranslationDirection) -> bool {
        let input = clip_text(input.trim());
        let output = clip_text(output.trim());
        if input.is_empty() || output.is_empty() {
            return false;
        }
        self.insert_entry(HistoryEntry {
            input,
            output,
            direction,
            unix_secs: now_unix(),
        });
        true
    }

    /// 履歴を 1 件足す
    ///
    /// 直前と同じ原文・訳文・方向なら時刻だけ更新し、上限を超えたら古いものを捨てる
    /// 保存した記録を読み戻すときも同じ処理を通すので、足した順に再生すれば同じ履歴になる
    ///
    /// # Arguments
    /// * `self` - 履歴
    /// * `entry` - 足す履歴
    fn insert_entry(&mut self, entry: HistoryEntry) {
        if let Some(first) = self.entries.first_mut()
            && first.input == entry.input
            && first.output == entry.output
            && first.direction == entry.direction
        {
            first.unix_secs = entry.unix_secs;
            return;
        }
        self.entries.insert(0, entry);
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
    }

    /// 指定位置の履歴を消す
    ///
    /// # Arguments
    /// * `self` - 履歴
    /// * `index` - 消す位置
    ///
    /// # Returns
    /// * `bool` - 消したら `true`
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.entries.remove(index);
            true
        } else {
            false
        }
    }

    /// すべて消す
    ///
    /// # Arguments
    /// * `self` - 履歴
    ///
    /// # Returns
    /// * `bool` - 1 件以上消したら `true`
    pub fn clear(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.entries.clear();
        true
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

fn entry_usable(entry: &HistoryEntry) -> bool {
    !entry.input.trim().is_empty() && !entry.output.trim().is_empty()
}

fn clip_text(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_TEXT_CHARS {
        return text.to_owned();
    }
    let mut clipped: String = text
        .chars()
        .take(MAX_TEXT_CHARS.saturating_sub(1))
        .collect();
    clipped.push('…');
    clipped
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// 現在の UNIX 秒を返す
///
/// 履歴の画面の経過表示に使う
///
/// # Returns
/// * `u64` - UNIX 秒
#[must_use]
pub fn current_unix_secs() -> u64 {
    now_unix()
}
