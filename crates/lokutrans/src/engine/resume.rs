//! ファイル翻訳の途中経過の保存と再開
//!
//! 訳し終えた文 (用語集を退避・分割したあとの断片) を方向と原文で引けるよう覚え、取り消し・失敗・終了のあとも続きから訳せるようにする
//! 履歴と同じく DPAPI で暗号化して `persist` 経由で保存する。前の書き出しから増えた訳だけを暗号化した記録として末尾へ追記し、
//! 全件の書き直しは最初・読み直しの後・記録が増えすぎたときに限る。入力ファイル・方向モード・用語集・beam 幅 (Hy-MT3 では問わない)・モデルの版が変わったら使わない

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lokutrans_updater::digest::to_hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::detect::{DirectionMode, TranslationDirection};
use crate::error::{ConfigError, Error};
use crate::glossary::Glossary;
use crate::history::format_age;
use crate::models::{ModelFamily, spec};
use crate::paths;
use crate::source::SourceFile;

// ======================================================================
// 定数
// ======================================================================

/// 途中経過を置く、データディレクトリ配下のフォルダ名
const RESUME_DIR_NAME: &str = "resume";
/// 途中経過ファイルの拡張子
const RESUME_EXTENSION: &str = "dat";
/// 途中経過の中身の形式の版。変えたら前の版の途中経過は使わない
const RESUME_FORMAT_VERSION: u32 = 1;
/// 途中経過の先頭に置く識別子。無いファイルは読まない
const LOG_MAGIC: &[u8] = b"LTRSLOG1";
/// ファイルの記録がこの数に達したら、次の書き出しで全件を 1 つの記録に書き直す
const MAX_LOG_RECORDS: usize = 256;
/// 翻訳中に途中経過を書き出す間隔
const SAVE_INTERVAL: Duration = Duration::from_secs(10);
/// 再開されないまま残った途中経過を消すまでの経過時間
const STALE_RESUME_AGE: Duration = Duration::from_hours(24 * 30);

// ======================================================================
// 型
// ======================================================================

/// (方向, 原文の断片) から訳への対応
type Entries = HashMap<(TranslationDirection, String), String>;

/// 途中経過の扱い方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumePolicy {
    /// 前回の途中経過を捨てて最初から訳す
    Fresh,
    /// 前回の途中経過があれば続きから訳す
    Resume,
}

/// 途中経過を開いた結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeStart {
    /// 最初から訳す (再開を求めなかった、または途中経過が無かった)
    Fresh,
    /// 前回の途中経過から再開する。値は使える訳の数
    Resumed(usize),
    /// 前回と条件が違う、または読めないため、途中経過を使わずに最初から訳す
    ///
    /// 条件が違うだけの途中経過は、新しい訳を書き出すまで残す
    Restarted,
}

/// 途中経過を使える条件 (入力ファイル以外)
#[derive(Debug, Clone, Copy)]
pub struct ResumeConditions<'a> {
    /// 方向モード
    pub mode: DirectionMode,
    /// 適用する用語集
    pub glossary: &'a Glossary,
    /// beam 幅。beam 探索を使わない Hy-MT3 では問わない
    pub beam_size: usize,
    /// モデルの系統
    pub family: ModelFamily,
}

/// 残っている途中経過 1 つの概要
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointInfo {
    /// 途中経過のファイル
    pub path: PathBuf,
    /// 翻訳していたファイル。読めない途中経過では `None`
    pub input: Option<PathBuf>,
    /// 訳し終えた断片の数
    pub sentences: usize,
    /// 最後に書き出した UNIX 秒
    pub saved_unix_secs: u64,
}

/// 1 つのファイルの途中経過
///
/// 複製しても同じ途中経過を指す。推論スレッドが訳を足し、ファイル翻訳のスレッドが書き出す
#[derive(Clone)]
pub struct ResumeStore {
    inner: Arc<Mutex<StoreState>>,
    /// 書き出しと削除を直列にする。`inner` のロックを外してから行うディスク操作の順序を守る
    io: Arc<Mutex<()>>,
}

/// 途中経過の中身
struct StoreState {
    /// 書き出し先
    path: PathBuf,
    /// 翻訳しているファイル (絶対パス)
    input: PathBuf,
    /// 入力ファイルと条件から求めた識別子
    fingerprint: String,
    /// (方向, 原文の断片) から訳への対応
    entries: Entries,
    /// まだ書き出していない訳 (覚えた順)
    pending: Vec<SnapshotEntry>,
    /// ファイルにある記録の数
    records: usize,
    /// 次の書き出しで追記せずに全件を書き直すか
    rewrite: bool,
    /// まだ書き出していない訳があるか
    dirty: bool,
    /// 最後に書き出した時刻
    last_saved: Instant,
    /// 条件が違って使わなかった前回の途中経過を、まだ上書きせずに残しているか
    kept_previous: bool,
}

/// 保存する途中経過
///
/// 追記形式ではファイルの先頭の記録で、以降の `Chunk` が訳を足す
#[derive(Debug, Default, Serialize, Deserialize)]
struct Snapshot {
    /// 形式の版
    version: u32,
    /// 入力ファイルと条件から求めた識別子
    fingerprint: String,
    /// 翻訳していたファイル (設定の一覧に出す)
    #[serde(default)]
    input: PathBuf,
    /// 書き出した UNIX 秒
    #[serde(default)]
    saved_unix_secs: u64,
    /// 訳し終えた断片
    entries: Vec<SnapshotEntry>,
}

/// 先頭より後ろに追記する訳のまとまり
#[derive(Debug, Default, Serialize, Deserialize)]
struct Chunk {
    /// 書き出した UNIX 秒
    #[serde(default)]
    saved_unix_secs: u64,
    /// 前の書き出しから増えた訳
    entries: Vec<SnapshotEntry>,
}

/// 保存する 1 つの訳
#[derive(Debug, Serialize, Deserialize)]
struct SnapshotEntry {
    /// 訳した方向
    direction: TranslationDirection,
    /// 原文の断片 (用語集を退避したあと)
    source: String,
    /// 訳
    translated: String,
}

/// 読み込んだ途中経過
struct Loaded {
    /// 先頭の記録。訳は `entries` へ移して空にしてある
    header: Snapshot,
    /// すべての記録の訳。同じ原文は後の記録を使う
    entries: Entries,
    /// 最後に書き出した UNIX 秒
    saved_unix_secs: u64,
    /// 読めた記録の数
    records: usize,
    /// このまま追記してよいか (追記形式で、末尾まで欠けなく読めた)
    appendable: bool,
}

/// 1 回の書き出しで行うこと
enum SaveAction {
    /// 途中経過を消す
    Remove(PathBuf),
    /// 全件を書き直す
    Rewrite(PathBuf, Snapshot),
    /// 増えた訳を追記する
    Append(PathBuf, Chunk),
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 途中経過を置く既定のフォルダ
///
/// # Returns
/// * `PathBuf` - データディレクトリ配下の `resume`
#[must_use]
pub fn default_dir() -> PathBuf {
    paths::data_dir().join(RESUME_DIR_NAME)
}

/// 入力ファイルに途中経過が残っているか
///
/// 条件が今と同じかは見ない。続きから使えるかは `ResumeStore::open` で決まる
///
/// # Arguments
/// * `dir` - 途中経過を置くフォルダ
/// * `input` - 翻訳するファイル
///
/// # Returns
/// * `bool` - 残っていれば `true`
#[must_use]
pub fn has_checkpoint(dir: &Path, input: &Path) -> bool {
    checkpoint_path(dir, input).is_file()
}

/// 残っている途中経過を、新しく書き出した順に返す
///
/// 中身を復号して翻訳していたファイルと文の数を読む。読めないものも、消せるよう一覧に含める
///
/// # Arguments
/// * `dir` - 途中経過を置くフォルダ
///
/// # Returns
/// * `Vec<CheckpointInfo>` - 途中経過の概要。フォルダが無ければ空
#[must_use]
pub fn list_checkpoints(dir: &Path) -> Vec<CheckpointInfo> {
    let mut list: Vec<CheckpointInfo> = checkpoint_files(dir)
        .into_iter()
        .map(|path| {
            let modified = fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_secs());
            match read_checkpoint(&path) {
                Ok(loaded) => CheckpointInfo {
                    input: (!loaded.header.input.as_os_str().is_empty())
                        .then_some(loaded.header.input),
                    sentences: loaded.entries.len(),
                    saved_unix_secs: if loaded.saved_unix_secs > 0 {
                        loaded.saved_unix_secs
                    } else {
                        modified
                    },
                    path,
                },
                Err(error) => {
                    log::warn!("ファイル翻訳の途中経過を読めませんでした: {error}");
                    CheckpointInfo {
                        path,
                        input: None,
                        sentences: 0,
                        saved_unix_secs: modified,
                    }
                }
            }
        })
        .collect();
    list.sort_by_key(|info| std::cmp::Reverse(info.saved_unix_secs));
    list
}

/// 途中経過を 1 つ消す
///
/// `dir` の直下にある途中経過のファイルだけを消す。無ければ何もしない
///
/// # Arguments
/// * `dir` - 途中経過を置くフォルダ
/// * `path` - 消す途中経過 (`CheckpointInfo::path`)
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// 途中経過のファイルでない、または削除に失敗した場合
pub fn remove_checkpoint(dir: &Path, path: &Path) -> io::Result<()> {
    if path.parent() != Some(dir) || !has_checkpoint_extension(path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "途中経過のファイルではありません",
        ));
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// 途中経過をすべて消す
///
/// # Arguments
/// * `dir` - 途中経過を置くフォルダ
///
/// # Returns
/// * `io::Result<usize>` - 消した数
///
/// # Errors
/// 消せないファイルがあった場合 (消せたものは消したまま)
pub fn remove_all_checkpoints(dir: &Path) -> io::Result<usize> {
    let mut removed = 0_usize;
    let mut failure = None;
    for path in checkpoint_files(dir) {
        match fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => failure = Some(error),
        }
    }
    failure.map_or(Ok(removed), Err)
}

impl CheckpointInfo {
    /// 一覧向けの経過表示を返す
    ///
    /// # Arguments
    /// * `self` - 途中経過の概要
    /// * `now_unix` - 現在の UNIX 秒
    ///
    /// # Returns
    /// * `String` - `たった今` / `N分前` など
    #[must_use]
    pub fn age_label(&self, now_unix: u64) -> String {
        format_age(now_unix.saturating_sub(self.saved_unix_secs))
    }
}

/// 再開されないまま古くなった途中経過を消す
///
/// 最終更新から 30 日以上経ったものが対象。書き込み途中の異常終了で残った
/// 一時ファイル (`<名前>.dat.<プロセスID>-<連番>.tmp`) も、1 時間以上経ったものを消す。失敗は無視する
///
/// # Arguments
/// * `dir` - 途中経過を置くフォルダ
pub fn cleanup_stale_checkpoints(dir: &Path) {
    crate::persist::cleanup_stale_tmp_files_in(dir);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_checkpoint_file(&path) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_RESUME_AGE);
        if stale {
            remove_quietly(&path);
        }
    }
}

impl ResumeStore {
    /// 入力ファイルの途中経過を開く
    ///
    /// `Fresh` なら前回の途中経過を消して空で始める。`Resume` でも条件が違う・読めないときは空で始める
    /// 条件が違うだけの途中経過は消さずに残し、新しい訳を書き出すときに置き換える
    /// (条件を戻して再開し直せるよう、押しただけでは失わない)
    ///
    /// # Arguments
    /// * `dir` - 途中経過を置くフォルダ
    /// * `input` - 翻訳するファイル (読み込み済み。識別子は翻訳に渡すのと同じ内容から求める)
    /// * `conditions` - 方向モード・用語集・beam 幅
    /// * `policy` - 前回の途中経過を使うか
    ///
    /// # Returns
    /// * `Result<(Self, ResumeStart), Error>` - 途中経過と、再開したかどうか
    ///
    /// # Errors
    /// 用語集を識別子に含められない (TOML にできない) 場合
    pub fn open(
        dir: &Path,
        input: &SourceFile,
        conditions: ResumeConditions<'_>,
        policy: ResumePolicy,
    ) -> Result<(Self, ResumeStart), Error> {
        let path = checkpoint_path(dir, input.path());
        let fingerprint = fingerprint(input.bytes(), conditions)?;
        let input =
            std::path::absolute(input.path()).unwrap_or_else(|_| input.path().to_path_buf());
        let (entries, start, appendable_records) = match policy {
            ResumePolicy::Fresh => {
                remove_quietly(&path);
                (HashMap::new(), ResumeStart::Fresh, None)
            }
            ResumePolicy::Resume => load_entries(&path, &fingerprint),
        };
        // 読めない途中経過は読み込みで消えているため、ファイルが残るのは条件が違うときだけ
        let kept_previous = start == ResumeStart::Restarted && path.is_file();
        let store = Self {
            inner: Arc::new(Mutex::new(StoreState {
                path,
                input,
                fingerprint,
                entries,
                pending: Vec::new(),
                records: appendable_records.unwrap_or(0),
                rewrite: appendable_records.is_none(),
                dirty: false,
                last_saved: Instant::now(),
                kept_previous,
            })),
            io: Arc::new(Mutex::new(())),
        };
        Ok((store, start))
    }

    /// 覚えている訳を引く
    ///
    /// # Arguments
    /// * `self` - 途中経過
    /// * `direction` - 訳す方向
    /// * `source` - 原文の断片
    ///
    /// # Returns
    /// * `Option<String>` - 訳。覚えていなければ `None`
    #[must_use]
    pub fn lookup(&self, direction: TranslationDirection, source: &str) -> Option<String> {
        self.state()
            .entries
            .get(&(direction, source.to_owned()))
            .cloned()
    }

    /// 訳し終えた断片を覚える
    ///
    /// # Arguments
    /// * `self` - 途中経過
    /// * `direction` - 訳した方向
    /// * `sources` - 原文の断片
    /// * `translations` - `sources` と同じ順の訳
    pub fn record(
        &self,
        direction: TranslationDirection,
        sources: &[&str],
        translations: &[String],
    ) {
        let mut state = self.state();
        for (source, translated) in sources.iter().zip(translations) {
            let previous = state
                .entries
                .insert((direction, (*source).to_owned()), translated.clone());
            // 同じ訳を覚え直しただけなら追記しない
            if previous.as_ref() != Some(translated) {
                state.pending.push(SnapshotEntry {
                    direction,
                    source: (*source).to_owned(),
                    translated: translated.clone(),
                });
            }
        }
        state.dirty = true;
    }

    /// 前に書き出してから一定の時間が経っていれば書き出す
    ///
    /// 失敗はログに残して無視する (翻訳は続ける)
    ///
    /// # Arguments
    /// * `self` - 途中経過
    pub fn save_if_due(&self) {
        let due = {
            let state = self.state();
            state.dirty && state.last_saved.elapsed() >= SAVE_INTERVAL
        };
        if due {
            self.save();
        }
    }

    /// 覚えている訳を書き出す
    ///
    /// 前の書き出しから増えた訳だけを追記する。最初・失敗の後・記録が増えすぎたときは全件を書き直す
    /// 1 つも無ければ途中経過を消す。ただし条件が違って使わなかった前回の途中経過は、
    /// 新しい訳を書き出すまで消さずに残す。失敗はログに残して無視する
    ///
    /// # Arguments
    /// * `self` - 途中経過
    pub fn save(&self) {
        // 書き出す内容を決めてから書き終えるまでを `finish` と競合させない
        let _io = self.io_guard();
        let Some(action) = self.state().next_save_action() else {
            return;
        };
        let result = match action {
            SaveAction::Remove(path) => {
                remove_quietly(&path);
                return;
            }
            SaveAction::Rewrite(path, snapshot) => write_checkpoint(&path, &snapshot),
            SaveAction::Append(path, chunk) => append_chunk(&path, &chunk),
        };
        if let Err(error) = result {
            log::warn!("ファイル翻訳の途中経過を保存できませんでした: {error}");
            // どこまで書けたか分からないため、次は全件を書き直す
            let mut state = self.state();
            state.rewrite = true;
            state.dirty = true;
        }
    }

    /// 訳し終えたので途中経過を消す
    ///
    /// # Arguments
    /// * `self` - 途中経過
    pub fn finish(&self) {
        // 実行中の `save` が書き終えてから消す
        let _io = self.io_guard();
        let path = {
            let mut state = self.state();
            state.entries.clear();
            state.pending.clear();
            state.records = 0;
            state.rewrite = true;
            state.dirty = false;
            state.kept_previous = false;
            state.path.clone()
        };
        remove_quietly(&path);
    }

    /// 条件が違って使わなかった前回の途中経過を、上書きせずに残しているか
    ///
    /// # Arguments
    /// * `self` - 途中経過
    ///
    /// # Returns
    /// * `bool` - 前回の途中経過がそのまま残っていれば `true`
    #[must_use]
    pub fn kept_previous(&self) -> bool {
        self.state().kept_previous
    }

    /// 覚えている訳の数
    ///
    /// # Arguments
    /// * `self` - 途中経過
    ///
    /// # Returns
    /// * `usize` - 訳の数
    #[must_use]
    pub fn len(&self) -> usize {
        self.state().entries.len()
    }

    /// 覚えている訳が無いか
    ///
    /// # Arguments
    /// * `self` - 途中経過
    ///
    /// # Returns
    /// * `bool` - 無ければ `true`
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.state().entries.is_empty()
    }

    /// 書き出しと削除の順序を守る権利を借りる。毒されていてもそのまま使う
    fn io_guard(&self) -> MutexGuard<'_, ()> {
        self.io.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 中身を借りる。推論スレッドが落ちて毒されていても中身はそのまま使う
    fn state(&self) -> MutexGuard<'_, StoreState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl StoreState {
    /// 今回の書き出しで行うことを決め、書き出した後の状態にする
    ///
    /// # Returns
    /// * `Option<SaveAction>` - 行うこと。書くものが無ければ `None`
    fn next_save_action(&mut self) -> Option<SaveAction> {
        self.dirty = false;
        self.last_saved = Instant::now();
        let path = self.path.clone();
        if self.entries.is_empty() {
            if self.kept_previous {
                return None;
            }
            self.pending.clear();
            self.records = 0;
            self.rewrite = true;
            return Some(SaveAction::Remove(path));
        }
        if self.rewrite || self.records >= MAX_LOG_RECORDS {
            // 前回の途中経過はこの書き出しで置き換わる
            self.kept_previous = false;
            self.pending.clear();
            self.records = 1;
            self.rewrite = false;
            return Some(SaveAction::Rewrite(path, self.snapshot()));
        }
        if self.pending.is_empty() {
            return None;
        }
        self.records += 1;
        let chunk = Chunk {
            saved_unix_secs: now_unix_secs(),
            entries: std::mem::take(&mut self.pending),
        };
        Some(SaveAction::Append(path, chunk))
    }

    /// 保存する形にする
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            version: RESUME_FORMAT_VERSION,
            fingerprint: self.fingerprint.clone(),
            input: self.input.clone(),
            saved_unix_secs: now_unix_secs(),
            entries: self
                .entries
                .iter()
                .map(|((direction, source), translated)| SnapshotEntry {
                    direction: *direction,
                    source: source.clone(),
                    translated: translated.clone(),
                })
                .collect(),
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 入力ファイルの途中経過のパス
///
/// ファイル名は入力パス (大文字小文字を区別しない) の SHA-256 から作り、元のファイル名を残さない
fn checkpoint_path(dir: &Path, input: &Path) -> PathBuf {
    let absolute = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    let key = absolute.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(key.as_bytes());
    dir.join(format!("{}.{RESUME_EXTENSION}", to_hex(&digest[..16])))
}

/// フォルダ直下の途中経過のファイル
fn checkpoint_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_checkpoint_file(path))
        .collect()
}

/// 途中経過のファイルか (拡張子で見分ける)
fn is_checkpoint_file(path: &Path) -> bool {
    has_checkpoint_extension(path) && path.is_file()
}

/// 途中経過の拡張子か
fn has_checkpoint_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == RESUME_EXTENSION)
}

/// 入力ファイルの内容と条件から識別子を求める
///
/// 用語集を TOML にできないときは、用語集の違いを見分けられないため再開を諦める
///
/// # Errors
/// 用語集を TOML にできない場合
fn fingerprint(bytes: &[u8], conditions: ResumeConditions<'_>) -> Result<String, Error> {
    let glossary = toml::to_string(conditions.glossary)
        .map_err(|error| ConfigError::Serialize(error.to_string()))?;
    let mut hasher = Sha256::new();
    hasher.update(RESUME_FORMAT_VERSION.to_le_bytes());
    hasher.update(Sha256::digest(bytes));
    for part in [
        format!("{:?}", conditions.mode),
        glossary,
        // Hy-MT3 (llama-server) は beam 探索を使わず訳が変わらないため、beam 幅を問わない
        if conditions.family.uses_llama() {
            String::new()
        } else {
            conditions.beam_size.to_string()
        },
        format!("{:?}", conditions.family),
        spec(conditions.family, TranslationDirection::EnJa)
            .revision
            .to_owned(),
        spec(conditions.family, TranslationDirection::JaEn)
            .revision
            .to_owned(),
    ] {
        // 区切りを曖昧にしないよう長さを前に置く
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes());
    }
    Ok(to_hex(&hasher.finalize()))
}

/// 前回の途中経過を読み、識別子が合えば訳を返す
///
/// # Returns
/// * `(Entries, ResumeStart, Option<usize>)` - 訳、再開したかどうか、
///   そのまま追記できるときはファイルにある記録の数 (`None` なら次の書き出しで書き直す)
fn load_entries(path: &Path, fingerprint: &str) -> (Entries, ResumeStart, Option<usize>) {
    if !path.is_file() {
        return (HashMap::new(), ResumeStart::Fresh, None);
    }
    let loaded = match read_checkpoint(path) {
        Ok(loaded) => loaded,
        Err(error) => {
            log::warn!("ファイル翻訳の途中経過を読めないため最初から訳します: {error}");
            remove_quietly(path);
            return (HashMap::new(), ResumeStart::Restarted, None);
        }
    };
    if loaded.header.version != RESUME_FORMAT_VERSION || loaded.header.fingerprint != fingerprint {
        log::info!("ファイルか翻訳の条件が前回と違うため、途中経過を使わずに最初から訳します");
        return (HashMap::new(), ResumeStart::Restarted, None);
    }
    let count = loaded.entries.len();
    let records = loaded.appendable.then_some(loaded.records);
    (loaded.entries, ResumeStart::Resumed(count), records)
}

/// 途中経過のファイルを読み、すべての記録の訳をまとめる
///
/// 末尾の記録が欠けている・読めないときは、その手前までを使う (追記の途中で落ちた場合)
///
/// # Errors
/// ファイルを読めない、または先頭の記録を復号・解釈できない場合
fn read_checkpoint(path: &Path) -> Result<Loaded, Error> {
    let bytes = fs::read(path)?;
    let body = bytes
        .strip_prefix(LOG_MAGIC)
        .ok_or_else(|| ConfigError::Parse("途中経過の形式ではありません".to_owned()))?;
    let (records, complete) = crate::persist::split_records(body);
    let mut records = records.into_iter();
    let first = records
        .next()
        .ok_or_else(|| ConfigError::Parse("記録がありません".to_owned()))?;
    let mut header: Snapshot = crate::persist::open_record(first)?;
    let mut entries = HashMap::new();
    merge_entries(&mut entries, std::mem::take(&mut header.entries));
    let mut loaded = Loaded {
        saved_unix_secs: header.saved_unix_secs,
        header,
        entries,
        records: 1,
        appendable: complete,
    };
    for record in records {
        match crate::persist::open_record::<Chunk>(record) {
            Ok(chunk) => {
                loaded.saved_unix_secs = loaded.saved_unix_secs.max(chunk.saved_unix_secs);
                merge_entries(&mut loaded.entries, chunk.entries);
                loaded.records += 1;
            }
            Err(error) => {
                log::warn!(
                    "ファイル翻訳の途中経過の末尾を読めないため、その手前までを使います: {error}"
                );
                loaded.appendable = false;
                break;
            }
        }
    }
    Ok(loaded)
}

/// 全件を 1 つの記録にした途中経過を原子的に書く
///
/// # Errors
/// 直列化・暗号化・書き込みに失敗した場合
fn write_checkpoint(path: &Path, snapshot: &Snapshot) -> Result<(), Error> {
    let record = crate::persist::seal_record(snapshot)?;
    let mut bytes = Vec::with_capacity(LOG_MAGIC.len() + record.len());
    bytes.extend_from_slice(LOG_MAGIC);
    bytes.extend_from_slice(&record);
    crate::persist::write_atomic(path, &bytes)?;
    Ok(())
}

/// 増えた訳を途中経過の末尾へ追記する
///
/// # Errors
/// 直列化・暗号化・追記に失敗した場合 (ファイルが無い場合を含む)
fn append_chunk(path: &Path, chunk: &Chunk) -> Result<(), Error> {
    let record = crate::persist::seal_record(chunk)?;
    crate::persist::append_synced(path, &record)?;
    Ok(())
}

/// 記録の訳を対応へ足す。同じ原文は後から足したものを使う
fn merge_entries(entries: &mut Entries, added: Vec<SnapshotEntry>) {
    entries.extend(
        added
            .into_iter()
            .map(|entry| ((entry.direction, entry.source), entry.translated)),
    );
}

/// 現在の UNIX 秒
fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// ファイルを消す。無ければ何もせず、失敗はログに残す
fn remove_quietly(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => log::warn!("ファイル翻訳の途中経過を消せませんでした: {error}"),
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
