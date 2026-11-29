//! 翻訳履歴
//!
//! 成功した翻訳の原文・訳文・方向・時刻を残し、件数が上限を超えたら古いものから捨てる
//! 保存は記録ごとに DPAPI で暗号化した追記形式。翻訳を足すたびに全体を書き直さず、足した 1 件だけを末尾へ追記する。
//! 消す操作や記録が増えすぎたときは、消した内容が残らないよう全体を書き直す

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::detect::TranslationDirection;
use crate::error::{ConfigError, Error};
use crate::paths;
use crate::persist::HISTORY_LOG_MAGIC;

// ======================================================================
// 定数
// ======================================================================

/// 残す履歴の上限 (新しい方から)
pub const MAX_HISTORY_ENTRIES: usize = 80;
/// 1 件あたりの原文 / 訳文の最大文字数
const MAX_TEXT_CHARS: usize = 16_000;
/// ファイルの記録がこの数に達したら、次の書き込みで全体を 1 つの記録に書き直す
///
/// 上限を超えて押し出された古い履歴は、書き直すまでファイルに (暗号化したまま) 残る
const MAX_LOG_RECORDS: usize = 64;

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

/// ファイルから読んだ履歴と、追記できるかどうか
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Stored {
    /// 読んだ履歴
    history: History,
    /// そのまま追記できるときの記録の数
    appendable_records: Option<usize>,
}

/// 履歴ファイルの先頭より後ろに追記する、足した履歴のまとまり
#[derive(Debug, Default, Serialize, Deserialize)]
struct Chunk {
    /// 足した履歴 (古い順)
    #[serde(default)]
    entries: Vec<HistoryEntry>,
}

/// 履歴ファイルへの書き込み
///
/// 書き込み先と同じ内容を内部に持ち、足した履歴の追記と全体の書き直しを使い分ける。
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
    /// 直前と同じ原文・訳文・方向なら時刻だけ更新し、上限を超えたら古いものを捨てる。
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
    fn for_loaded(path: &Path, loaded: &HistoryLoad) -> Self {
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

impl HistoryEntry {
    /// 画面と照合するための識別キーを返す
    ///
    /// 同じ秒に記録された別の履歴を区別できるよう、時刻に原文・訳文のハッシュを足す。
    /// 同じプロセスの中でだけ比べる (永続化しない)
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - `{時刻}-{ハッシュ}` の形のキー
    #[must_use]
    pub fn key(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.input.hash(&mut hasher);
        self.output.hash(&mut hasher);
        format!("{}-{:016x}", self.unix_secs, hasher.finish())
    }

    /// 一覧向けの経過表示を返す
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    /// * `now_unix` - 現在の UNIX 秒
    ///
    /// # Returns
    /// * `String` - `たった今` / `N分前` など
    #[must_use]
    pub fn age_label(&self, now_unix: u64) -> String {
        format_age(now_unix.saturating_sub(self.unix_secs))
    }

    /// 一覧向けに原文を短くする
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - 1 行のプレビュー
    #[must_use]
    pub fn input_preview(&self) -> String {
        preview_line(&self.input, 48)
    }

    /// 一覧向けに訳文を短くする
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - 1 行のプレビュー
    #[must_use]
    pub fn output_preview(&self) -> String {
        preview_line(&self.output, 48)
    }
}

// ======================================================================
// プライベート関数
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
fn read_stored(path: &Path) -> Result<Stored, Error> {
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

/// 経過秒を `たった今` / `N分前` / `N時間前` / `N日前` にする
pub(crate) fn format_age(elapsed: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    if elapsed < MINUTE {
        "たった今".to_owned()
    } else if elapsed < HOUR {
        format!("{}分前", elapsed / MINUTE)
    } else if elapsed < DAY {
        format!("{}時間前", elapsed / HOUR)
    } else {
        format!("{}日前", elapsed / DAY)
    }
}

fn preview_line(text: &str, max_chars: usize) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    let flat = flat.trim();
    let count = flat.chars().count();
    if count <= max_chars {
        return flat.to_owned();
    }
    let mut out: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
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

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// 空の原文や訳文は残さないこと
    #[test]
    fn record_skips_empty() {
        let mut history = History::default();
        assert!(!history.record("  ", "hello", TranslationDirection::EnJa));
        assert!(!history.record("hello", "", TranslationDirection::EnJa));
        assert_eq!(history.entries, []);
    }

    /// 新しい件が先頭になり、同じ内容は時刻だけ更新すること
    #[test]
    fn record_inserts_newest_and_dedups_consecutive() {
        let mut history = History::default();
        assert!(history.record("a", "A", TranslationDirection::EnJa));
        assert!(history.record("b", "B", TranslationDirection::JaEn));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].input, "b");
        assert!(history.record("b", "B", TranslationDirection::JaEn));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].input, "b");
        assert_eq!(history.entries[1].input, "a");
    }

    /// 上限を超えた古い件を捨てること
    #[test]
    fn record_drops_oldest_past_cap() {
        let mut history = History::default();
        for index in 0..(MAX_HISTORY_ENTRIES + 3) {
            let input = format!("in-{index}");
            let output = format!("out-{index}");
            assert!(history.record(&input, &output, TranslationDirection::EnJa));
        }
        assert_eq!(history.entries.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(
            history.entries[0].input,
            format!("in-{}", MAX_HISTORY_ENTRIES + 2)
        );
        assert_eq!(history.entries.last().expect("last").input, "in-3");
    }

    /// 経過表示が分・時間・日に分かれること
    #[test]
    fn age_label_switches_unit() {
        let entry = HistoryEntry {
            input: "a".to_owned(),
            output: "b".to_owned(),
            direction: TranslationDirection::EnJa,
            unix_secs: 1_000,
        };
        assert_eq!(entry.age_label(1_010), "たった今");
        assert_eq!(entry.age_label(1_000 + 120), "2分前");
        assert_eq!(entry.age_label(1_000 + 3 * 3_600), "3時間前");
        assert_eq!(entry.age_label(1_000 + 2 * 86_400), "2日前");
    }

    /// プレビューが改行を空白にし長く切ること
    #[test]
    fn preview_flattens_and_truncates() {
        let entry = HistoryEntry {
            input: "hello\nworld".to_owned(),
            output: "あ".repeat(80),
            direction: TranslationDirection::JaEn,
            unix_secs: 0,
        };
        assert_eq!(entry.input_preview(), "hello world");
        assert!(entry.output_preview().ends_with('…'));
        assert!(entry.output_preview().chars().count() <= 48);
    }

    /// 保存した履歴を読み戻せること
    #[test]
    fn roundtrip_persists_entries() {
        let dir = TempDir::new("history-roundtrip");
        let path = dir.join("history.dat");
        let mut history = History::default();
        history.record("hello", "こんにちは", TranslationDirection::EnJa);
        history.save_to(&path).expect("save");
        let loaded = History::load_from(&path).expect("load");
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].input, "hello");
        assert_eq!(loaded.entries[0].direction, TranslationDirection::EnJa);
    }

    /// 保存した履歴は平文でディスクに残らないこと
    #[test]
    fn saved_file_does_not_contain_plaintext() {
        let dir = TempDir::new("history-sealed");
        let path = dir.join("history.dat");
        let mut history = History::default();
        history.record("secret-input", "秘密の訳文", TranslationDirection::EnJa);
        history.save_to(&path).expect("save");
        let bytes = fs::read(&path).expect("read");
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("secret-input"));
        let needle = "秘密の訳文".as_bytes();
        assert!(!bytes.windows(needle.len()).any(|w| w == needle));
    }

    /// 暗号化されていないファイルや復号できないファイルは退避し、空の履歴で起動できること
    #[test]
    fn unreadable_encrypted_file_is_backed_up_and_ignored() {
        let dir = TempDir::new("history-undecryptable");
        let path = dir.join("history.dat");
        let mut history = History::default();
        history.record("a", "A", TranslationDirection::EnJa);
        history.save_to(&path).expect("save");
        let mut bytes = fs::read(&path).expect("read");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, &bytes).expect("tamper");
        let loaded = History::load_recovering(&path);
        assert_eq!(loaded.history.entries, []);
        assert!(loaded.warning.is_some());
        assert_eq!(
            fs::read(crate::persist::sibling_backup_path(&path)).expect("bak"),
            bytes
        );
    }

    /// 指定位置と全件を消せること
    #[test]
    fn remove_and_clear() {
        let mut history = History::default();
        history.record("a", "A", TranslationDirection::EnJa);
        history.record("b", "B", TranslationDirection::EnJa);
        assert!(history.remove(0));
        assert_eq!(history.entries.len(), 1);
        assert!(!history.remove(3));
        assert!(history.clear());
        assert_eq!(history.entries, []);
        assert!(!history.clear());
    }

    /// 同じ原文でも方向が違えば別件にすること
    #[test]
    fn record_keeps_same_text_when_direction_differs() {
        let mut history = History::default();
        assert!(history.record("a", "A", TranslationDirection::EnJa));
        assert!(history.record("a", "A", TranslationDirection::JaEn));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].direction, TranslationDirection::JaEn);
        assert_eq!(history.entries[1].direction, TranslationDirection::EnJa);
    }

    /// 長すぎる原文は切り詰めて残すこと
    #[test]
    fn record_clips_oversized_text() {
        let mut history = History::default();
        let long = "あ".repeat(MAX_TEXT_CHARS + 20);
        assert!(history.record(&long, "ok", TranslationDirection::JaEn));
        assert_eq!(history.entries[0].input.chars().count(), MAX_TEXT_CHARS);
        assert!(history.entries[0].input.ends_with('…'));
    }

    /// 無いファイルを読むと空になること
    #[test]
    fn missing_file_loads_empty() {
        let dir = TempDir::new("history-missing");
        let path = dir.join("history.dat");
        let loaded = History::load_from(&path).expect("load");
        assert_eq!(loaded.entries, []);
        let recovered = History::load_recovering(&path);
        assert!(recovered.persistable);
        assert!(recovered.warning.is_none());
        assert_eq!(recovered.history.entries, []);
    }

    /// 壊れた TOML は退避し、空の履歴で起動できること
    #[test]
    fn recover_corrupt_toml_backs_up_and_returns_empty() {
        let dir = TempDir::new("history-corrupt");
        let path = dir.join("history.dat");
        fs::write(&path, "entries = [[[[").expect("write");
        let loaded = History::load_recovering(&path);
        assert!(loaded.persistable);
        assert_eq!(loaded.history.entries, []);
        assert!(loaded.warning.is_some());
        // 暗号化されていない内容は、平文のまま退避しない
        let bak = fs::read(crate::persist::sibling_backup_path(&path)).expect("bak");
        assert!(!String::from_utf8_lossy(&bak).contains("entries"));
        // 本ファイルは空の履歴へ書き戻され、次回起動で警告が繰り返されない
        let reloaded = History::load_recovering(&path);
        assert!(reloaded.warning.is_none());
        assert_eq!(reloaded.history.entries, []);
    }

    /// 復号できない履歴を 2 回続けて退避しても、最初の退避を残すこと
    #[test]
    fn repeated_undecryptable_history_keeps_first_backup() {
        let dir = TempDir::new("history-generations");
        let path = dir.join("history.dat");
        let mut first = History::default();
        first.record("first", "最初", TranslationDirection::EnJa);
        first.save_to(&path).expect("save");
        let mut first_bytes = fs::read(&path).expect("read");
        let last = first_bytes.len() - 1;
        first_bytes[last] ^= 0xff;
        fs::write(&path, &first_bytes).expect("tamper");
        assert!(History::load_recovering(&path).warning.is_some());

        let mut second = History::default();
        second.record("second", "二番目", TranslationDirection::EnJa);
        second.save_to(&path).expect("save");
        let mut second_bytes = fs::read(&path).expect("read");
        let last = second_bytes.len() - 1;
        second_bytes[last] ^= 0xff;
        fs::write(&path, &second_bytes).expect("tamper");
        assert!(History::load_recovering(&path).warning.is_some());

        let bak = crate::persist::sibling_backup_path(&path);
        assert_eq!(fs::read(&bak).expect("bak"), first_bytes);
        assert_eq!(
            fs::read(dir.join("history.dat.bak.1")).expect("bak.1"),
            second_bytes
        );
    }

    /// 退避できないときは本ファイルを書き換えず保存不可にすること
    #[test]
    fn recover_without_backup_does_not_overwrite_or_persist() {
        let dir = TempDir::new("history-nobak");
        let path = dir.join("history.dat");
        fs::write(&path, "entries = [[[[not-toml").expect("write");
        let bak = crate::persist::sibling_backup_path(&path);
        fs::create_dir_all(&bak).expect("bak dir");
        let loaded = History::load_recovering(&path);
        assert!(!loaded.persistable);
        assert_eq!(loaded.history.entries, []);
        assert_eq!(
            fs::read_to_string(&path).expect("original"),
            "entries = [[[[not-toml"
        );
    }

    /// 空の原文や訳文は読み込み時に落とすこと
    #[test]
    fn load_sanitizes_empty_entries() {
        let dir = TempDir::new("history-sanitize");
        let path = dir.join("history.dat");
        // `save_to` は補正しないので、空の原文を含むまま書き出せる
        let stored = History {
            entries: vec![
                HistoryEntry {
                    input: String::new(),
                    ..entry("x")
                },
                entry("hello"),
            ],
        };
        stored.save_to(&path).expect("save");
        let loaded = History::load_recovering(&path);
        assert_eq!(loaded.history.entries.len(), 1);
        assert_eq!(loaded.history.entries[0].input, "hello");
    }

    /// 1 件の履歴を作る
    fn entry(input: &str) -> HistoryEntry {
        HistoryEntry {
            input: input.to_owned(),
            output: format!("訳-{input}"),
            direction: TranslationDirection::EnJa,
            unix_secs: 10,
        }
    }

    /// 追記した履歴を読み戻すと、メモリ上で足した履歴と同じになること
    #[test]
    fn appended_entries_load_back_identically() {
        let dir = TempDir::new("history-append");
        let path = dir.join("history.dat");
        let mut log = HistoryLog::new(path.clone(), History::default(), None);
        let mut expected = History::default();
        for index in 0..5 {
            let added = entry(&format!("in-{index}"));
            expected.insert_entry(added.clone());
            log.write(HistoryChange::Append(vec![added]))
                .expect("append");
        }
        // 同じ内容の再翻訳は時刻だけ更新する
        let mut again = entry("in-4");
        again.unix_secs = 99;
        expected.insert_entry(again.clone());
        log.write(HistoryChange::Append(vec![again]))
            .expect("append");

        let loaded = History::load_recovering(&path);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.history, expected);
        assert_eq!(loaded.history.entries[0].unix_secs, 99);
        assert_eq!(loaded.history.entries.len(), 5);
        // 最初の 1 件は全体の書き直しで、以降の 5 回は追記
        assert_eq!(loaded.appendable_records, Some(6));
    }

    /// 追記では既存の記録を書き換えず、ファイルの先頭がそのまま残ること
    #[test]
    fn append_keeps_existing_bytes() {
        let dir = TempDir::new("history-append-prefix");
        let path = dir.join("history.dat");
        let mut base = History::default();
        base.record("base", "基", TranslationDirection::EnJa);
        base.save_to(&path).expect("save");
        let before = fs::read(&path).expect("read");

        let loaded = History::load_recovering(&path);
        let mut log = HistoryLog::for_loaded(&path, &loaded);
        log.write(HistoryChange::Append(vec![entry("next")]))
            .expect("append");

        let after = fs::read(&path).expect("read");
        assert!(after.len() > before.len());
        assert_eq!(&after[..before.len()], before.as_slice());
        assert_eq!(History::load_from(&path).expect("load").entries.len(), 2);
    }

    /// 全体の置き換えは、消した履歴をファイルに残さないこと
    #[test]
    fn replace_drops_removed_entries_from_file() {
        let dir = TempDir::new("history-replace");
        let path = dir.join("history.dat");
        let mut log = HistoryLog::new(path.clone(), History::default(), None);
        for index in 0..3 {
            log.write(HistoryChange::Append(vec![entry(&format!("in-{index}"))]))
                .expect("append");
        }
        let mut kept = History::load_from(&path).expect("load");
        assert!(kept.remove(0));
        log.write(HistoryChange::Replace(kept.clone()))
            .expect("replace");

        let loaded = History::load_recovering(&path);
        assert_eq!(loaded.history, kept);
        // 全体を 1 つの記録に書き直した
        assert_eq!(loaded.appendable_records, Some(1));
    }

    /// 記録が増えすぎたら全体を書き直して 1 つの記録に戻すこと
    #[test]
    fn log_is_compacted_after_many_records() {
        let dir = TempDir::new("history-compact");
        let path = dir.join("history.dat");
        let mut log = HistoryLog::new(path.clone(), History::default(), None);
        let total = MAX_LOG_RECORDS + 2;
        for index in 0..total {
            log.write(HistoryChange::Append(vec![entry(&format!("in-{index}"))]))
                .expect("append");
        }
        let loaded = History::load_recovering(&path);
        let records = loaded.appendable_records.expect("appendable");
        assert!(records <= MAX_LOG_RECORDS, "{records}");
        assert_eq!(loaded.history.entries.len(), MAX_HISTORY_ENTRIES.min(total));
        assert_eq!(loaded.history.entries[0].input, format!("in-{}", total - 1));
    }

    /// 末尾の記録が欠けていたら手前までを使い、次の書き込みで全体を書き直すこと
    #[test]
    fn torn_tail_is_dropped_and_repaired_by_rewrite() {
        let dir = TempDir::new("history-torn");
        let path = dir.join("history.dat");
        let mut log = HistoryLog::new(path.clone(), History::default(), None);
        log.write(HistoryChange::Append(vec![entry("kept")]))
            .expect("append");
        log.write(HistoryChange::Append(vec![entry("lost")]))
            .expect("append");
        let bytes = fs::read(&path).expect("read");
        fs::write(&path, &bytes[..bytes.len() - 3]).expect("truncate");

        let loaded = History::load_recovering(&path);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.history.entries.len(), 1);
        assert_eq!(loaded.history.entries[0].input, "kept");
        assert_eq!(loaded.appendable_records, None);

        let mut log = HistoryLog::for_loaded(&path, &loaded);
        log.write(HistoryChange::Append(vec![entry("after")]))
            .expect("append");
        let repaired = History::load_recovering(&path);
        assert_eq!(repaired.history.entries.len(), 2);
        assert_eq!(repaired.appendable_records, Some(1));
    }

    /// 追記に失敗したら、次の書き込みで全体を書き直して取り戻すこと
    #[test]
    fn failed_append_is_recovered_by_next_rewrite() {
        let dir = TempDir::new("history-append-failure");
        let path = dir.join("history.dat");
        // ファイルが無いのに追記できる前提で始め、追記を失敗させる
        let mut log = HistoryLog::new(path.clone(), History::default(), Some(1));
        assert!(log.write(HistoryChange::Append(vec![entry("a")])).is_err());
        assert!(!path.exists());

        log.write(HistoryChange::Append(vec![entry("b")]))
            .expect("rewrite");
        let loaded = History::load_from(&path).expect("load");
        // 失敗した分も内容には入っているので、全体を書き直すと戻る
        let inputs: Vec<_> = loaded.entries.iter().map(|e| e.input.as_str()).collect();
        assert_eq!(inputs, ["b", "a"]);
    }

    /// 変更を重ねると、順に適用した結果と同じになること
    #[test]
    fn merge_matches_sequential_application() {
        let mut base = History::default();
        base.record("base", "基", TranslationDirection::EnJa);

        let appended =
            HistoryChange::Append(vec![entry("a")]).merge(HistoryChange::Append(vec![entry("b")]));
        assert_eq!(
            appended,
            HistoryChange::Append(vec![entry("a"), entry("b")])
        );

        let replaced = HistoryChange::Replace(base.clone()).merge(appended);
        let mut expected = base;
        expected.insert_entry(entry("a"));
        expected.insert_entry(entry("b"));
        assert_eq!(replaced, HistoryChange::Replace(expected));

        // 後ろの置き換えは、前の変更をすべて覆う
        let overwritten = HistoryChange::Append(vec![entry("x")])
            .merge(HistoryChange::Replace(History::default()));
        assert_eq!(overwritten, HistoryChange::Replace(History::default()));
    }
}
