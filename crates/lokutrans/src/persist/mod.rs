//! 設定・用語集・履歴向けの永続化
//!
//! 一時ファイルへ書いて同期してから本ファイルを置き換える。本ファイルは先に消さない
//! TOML の読み書きと壊れたファイルの退避は `toml` 側にまとめる

mod dpapi;
mod sealed_log;
mod toml;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::paths;

pub(crate) use sealed_log::{open_record, seal_record, split_records};
pub(crate) use toml::{
    HISTORY_LOG_MAGIC, TomlKind, adopt_installed_file, load_recovering, read_toml,
    read_toml_lenient, recover_corrupt, write_toml,
};

#[cfg(test)]
pub(crate) use toml::sibling_backup_path;

/// 後始末としてファイルを消す。失敗しても処理は続けるが、`NotFound` 以外はログに残す
pub(crate) fn remove_file_best_effort(path: impl AsRef<Path>) {
    let path = path.as_ref();
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("ファイルを消せません: {}: {error}", path.display());
    }
}

/// 後始末としてフォルダを消す。失敗しても処理は続けるが、`NotFound` 以外はログに残す
pub(crate) fn remove_dir_best_effort(path: impl AsRef<Path>) {
    let path = path.as_ref();
    if let Err(error) = fs::remove_dir_all(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("フォルダを消せません: {}: {error}", path.display());
    }
}

// ======================================================================
// 定数
// ======================================================================

/// 一時ファイルを異常終了の残骸とみなすまでの経過時間
///
/// 書き込みは数秒で終わるため、他プロセスが書いている最中のものとは十分に離す
const STALE_TMP_AGE: Duration = Duration::from_hours(1);

/// 書き込み中の一時ファイルのパスを記録するフォルダ名 (データフォルダ直下)
const JOURNAL_DIR_NAME: &str = "pending-tmp";

/// 書き込み記録ファイルの拡張子
const JOURNAL_EXT: &str = "pending";

/// 本ファイルが開かれていて差し替えられなかったときの、やり直しまでの待ち時間 (合計 0.75 秒)
const REPLACE_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];

/// フォルダ内のファイルが開かれていて改名できなかったときの、やり直しまでの待ち時間 (合計 6.3 秒)
///
/// ウイルス対策が取得直後の大きな重みを走査し終えるまで待つため、ファイルの差し替えより長くする
const DIR_RENAME_RETRY_DELAYS: [Duration; 6] = [
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1600),
    Duration::from_millis(3200),
];

/// 書き込み記録を置くフォルダ。`cleanup_stale_tmp_files` を呼ぶまでは記録しない
static JOURNAL_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 書き込み先のフォルダごとに、走査で見つけた古い一時ファイルのうち、まだ消していないもの
static STALE_CANDIDATES: Mutex<BTreeMap<PathBuf, Vec<PathBuf>>> = Mutex::new(BTreeMap::new());

// ======================================================================
// 公開関数
// ======================================================================

/// 指定パスへ本文を原子的に書く
///
/// 親ディレクトリが無ければ作る。一時ファイルへ書いて同期してから差し替える
///
/// # Arguments
/// * `path` - 本ファイルのパス
/// * `bytes` - 書き込む本文
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// ディレクトリ作成、書き込み、または差し替えに失敗した場合
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_with(path, bytes, true)
}

/// 指定パスが無いときだけ本文を原子的に書く
///
/// 既存のファイルは置き換えず `io::ErrorKind::AlreadyExists` で失敗する。出力先を決めてから
/// 書き出すまでに時間が空く利用者のファイルへの新規出力で、同名のファイルを上書きしないために使う
/// 本文を一時ファイルへ書き終えたあとで、ハードリンクにより宛先の名前を 1 回の操作で確保する
/// ハードリンクを持たないファイルシステムでは、空のファイルで名前を確保してから差し替える
///
/// # Arguments
/// * `path` - 本ファイルのパス
/// * `bytes` - 書き込む本文
///
/// # Returns
/// * `io::Result<()>` - 成功時は `()`
///
/// # Errors
/// 宛先が既にある場合、または `write_atomic` と同じ理由で失敗した場合
pub fn write_new_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_with(path, bytes, false)
}

/// `write_atomic` と `write_new_atomic` の共通処理
///
/// # Arguments
/// * `path` - 本ファイルのパス
/// * `bytes` - 書き込む本文
/// * `replace` - 既存の本ファイルを置き換えてよいか
///
/// # Errors
/// `replace` が偽で宛先が既にある場合、または書き込みか差し替えに失敗した場合
fn write_with(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        // 過去に異常終了で残った同名の一時ファイルを片づける (利用者の出力先にも残り得る)
        if let Some(base) = path.file_name() {
            sweep_stale_tmp_of(parent, base);
        }
    }
    // 差し替えか削除まで記録を持ち、強制終了で残った一時ファイルを次の起動で消せるようにする
    let (tmp, file, _pending) = create_tmp_file(path, JOURNAL_DIR.get().map(PathBuf::as_path))?;
    let result = write_tmp_file(file, bytes).and_then(|()| {
        if replace {
            return replace_file(&tmp, path);
        }
        // ハードリンクは宛先が無いときだけ 1 回の操作で成功するため、途中で落ちても空のファイルが残らない
        match fs::hard_link(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error),
            // ハードリンクを持たないファイルシステムでは、名前を空のファイルで確保してから差し替える
            Err(_) => {}
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        replace_file(&tmp, path).inspect_err(|_| {
            remove_file_best_effort(path);
        })
    });
    if result.is_err() || !replace {
        // 書き込み途中 (ディスク満杯など) でも差し替え失敗でも一時ファイルを残さない
        // 新規出力は成功時もリンク元の一時ファイルが残るため消す
        remove_file_best_effort(&tmp);
    }
    result
}

/// 既存の内容と同じなら何もせず、違うときだけ原子的に書く
///
/// 他のプロセスや OS が読んでいるファイルを、毎回差し替えないために使う
///
/// # Arguments
/// * `path` - 本ファイルのパス
/// * `bytes` - 書き込む本文
///
/// # Returns
/// * `io::Result<bool>` - 書き込んだら `true`、同じ内容で省略したら `false`
///
/// # Errors
/// `write_atomic` と同じ
pub fn write_atomic_if_changed(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    if fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(false);
    }
    write_atomic(path, bytes)?;
    Ok(true)
}

/// 既存のファイルの末尾へ追記し、ディスクへ同期する
///
/// ファイルが無ければ作らずに失敗する。途中で落ちると末尾が欠けるため、読む側で欠けを見分けられる形で使う
///
/// # Arguments
/// * `path` - 追記先
/// * `bytes` - 追記する本文
///
/// # Errors
/// ファイルが無い、または書き込みか同期に失敗した場合
pub(crate) fn append_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().append(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// 設定・用語集・履歴・データの各ディレクトリに残った古い一時ファイルを消す
///
/// 書き込み途中の異常終了で残った `<名前>.<プロセスID>-<連番>.tmp` が対象。失敗は無視する
///
/// 前回の書き込み記録 (`pending-tmp/`) に残った一時ファイルは、出力先など任意のフォルダにあっても
/// 経過時間を問わず消す。以後の `write_atomic` は、一時ファイルを作る前にこの記録を残す。
/// 多重起動を排除したあとで、プロセスにつき 1 回だけ呼ぶこと
pub fn cleanup_stale_tmp_files() {
    let journal = paths::data_dir().join(JOURNAL_DIR_NAME);
    recover_journal(&journal);
    let _ = JOURNAL_DIR.set(journal);

    let mut dirs: Vec<PathBuf> = [
        paths::config_file(),
        paths::glossary_file(),
        paths::history_file(),
    ]
    .iter()
    .filter_map(|file| file.parent().map(Path::to_path_buf))
    .collect();
    dirs.push(paths::data_dir());
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        sweep_stale_tmp_files(&dir, None, STALE_TMP_AGE);
    }
}

/// 指定ディレクトリ直下に残った古い一時ファイルを消す
///
/// 対象と失敗の扱いは `cleanup_stale_tmp_files` と同じ。サブフォルダに本ファイルを置く機能が、
/// 自分のフォルダを掃除するために使う
///
/// # Arguments
/// * `dir` - 走査するディレクトリ
pub(crate) fn cleanup_stale_tmp_files_in(dir: &Path) {
    sweep_stale_tmp_files(dir, None, STALE_TMP_AGE);
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 書き込む本ファイルと同名の、古い一時ファイルを消す
///
/// フォルダの走査はプロセスにつき 1 回だけ行い、見つけた候補を覚える。以降は覚えた候補のうち
/// 書き込む本ファイルと同名のものだけを消すため、書き込みごとにフォルダを走査しない
/// 他の名前の一時ファイルは、利用者のファイルと区別できないので消さない
///
/// # Arguments
/// * `dir` - 書き込み先のフォルダ
/// * `base` - 書き込む本ファイル名
fn sweep_stale_tmp_of(dir: &Path, base: &OsStr) {
    let mine: Vec<PathBuf> = {
        let mut scanned = STALE_CANDIDATES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let candidates = scanned
            .entry(dir.to_path_buf())
            .or_insert_with(|| collect_stale_tmp_files(dir, None, STALE_TMP_AGE));
        candidates
            .extract_if(.., |path| {
                path.file_name()
                    .is_some_and(|name| is_tmp_name(name, Some(base)))
            })
            .collect()
    };
    for path in mine {
        remove_file_best_effort(path);
    }
}

/// ディレクトリ直下の古い一時ファイルを消す
///
/// `<名前>.<数字>-<数字>.tmp` の形で、最終更新から `max_age` 以上経ったファイルだけを消す
/// 利用者が自分で付けた `.tmp` は形が合わないため触らない。失敗は無視する
///
/// # Arguments
/// * `dir` - 走査するディレクトリ
/// * `base` - 指定した場合は、この本ファイル名に対する一時ファイルだけを対象にする
/// * `max_age` - 残骸とみなす経過時間
fn sweep_stale_tmp_files(dir: &Path, base: Option<&OsStr>, max_age: Duration) {
    for path in collect_stale_tmp_files(dir, base, max_age) {
        remove_file_best_effort(path);
    }
}

/// ディレクトリ直下の古い一時ファイルを列挙する
///
/// 対象は `sweep_stale_tmp_files` と同じ。失敗した項目は飛ばす
///
/// # Arguments
/// * `dir` - 走査するディレクトリ
/// * `base` - 指定した場合は、この本ファイル名に対する一時ファイルだけを対象にする
/// * `max_age` - 残骸とみなす経過時間
///
/// # Returns
/// * `Vec<PathBuf>` - 残骸とみなした一時ファイルのパス
fn collect_stale_tmp_files(dir: &Path, base: Option<&OsStr>, max_age: Duration) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !is_tmp_name(&name, base) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok());
        if meta.is_file() && age.is_some_and(|age| age >= max_age) {
            found.push(entry.path());
        }
    }
    found
}

/// `create_tmp_file` が付ける名前の形か判定する
///
/// # Arguments
/// * `name` - ファイル名
/// * `base` - 指定した場合は、本ファイル名がこれと一致するものだけ真にする
///
/// # Returns
/// * `bool` - `<名前>.<数字>-<数字>.tmp` なら真
fn is_tmp_name(name: &OsStr, base: Option<&OsStr>) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let Some(rest) = name.strip_suffix(".tmp") else {
        return false;
    };
    let Some((stem, suffix)) = rest.rsplit_once('.') else {
        return false;
    };
    let Some((pid, seq)) = suffix.split_once('-') else {
        return false;
    };
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    is_digits(pid)
        && is_digits(seq)
        && !stem.is_empty()
        && base.is_none_or(|base| base.to_str() == Some(stem))
}

/// 本ファイル隣に、まだ存在しない名前の一時ファイルを作る
///
/// `name.toml` なら `name.toml.<プロセスID>-<連番>.tmp`。`create_new` で作るため、
/// 利用者が同名のファイルを持っていても上書きせず、名前を変えて作り直す
///
/// `journal` を渡すと、作る前に一時ファイルのパスをそこへ記録する
///
/// # Arguments
/// * `path` - 本ファイル
/// * `journal` - 書き込み記録を置くフォルダ (`None` なら記録しない)
///
/// # Returns
/// * `io::Result<(PathBuf, fs::File, Option<PendingRecord>)>` - 一時ファイルのパス、書き込み用ハンドル、
///   書き込み記録 (破棄すると記録を消す)
///
/// # Errors
/// 作成に失敗した場合、または空き名が見つからなかった場合
fn create_tmp_file(
    path: &Path,
    journal: Option<&Path>,
) -> io::Result<(PathBuf, fs::File, Option<PendingRecord>)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const MAX_ATTEMPTS: u32 = 32;

    let base = path
        .file_name()
        .map_or_else(|| "file".into(), std::ffi::OsStr::to_os_string);
    for _ in 0..MAX_ATTEMPTS {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = base.clone();
        name.push(format!(".{}-{seq}.tmp", std::process::id()));
        let tmp = path.with_file_name(name);
        // 作る前に記録する。作成の前後どちらで落ちても、次の起動で拾える
        let record = journal.and_then(|dir| PendingRecord::create(dir, &tmp, seq));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file, record)),
            // 利用者の同名ファイルがあった。記録は破棄して名前を変える
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "一時ファイルの名前を決められなかった",
    ))
}

/// 書き込み中の一時ファイルのパスを書いた記録ファイル
///
/// 差し替えか削除が済んで破棄されると記録を消す。強制終了で破棄されなかった記録は、
/// 次の起動の `recover_journal` が指す一時ファイルごと消す
struct PendingRecord(PathBuf);

impl PendingRecord {
    /// 一時ファイルのパスを `dir` へ記録する
    ///
    /// 記録は補助のため、パスが UTF-8 でない場合や書けない場合は `None` を返して諦める
    ///
    /// # Arguments
    /// * `dir` - 書き込み記録を置くフォルダ (無ければ作る)
    /// * `tmp` - これから作る一時ファイル
    /// * `seq` - 一時ファイル名と同じ連番 (記録の名前を一意にする)
    ///
    /// # Returns
    /// * `Option<Self>` - 記録できたとき
    fn create(dir: &Path, tmp: &Path, seq: u64) -> Option<Self> {
        // 次の起動では作業ディレクトリが違い得るため、絶対パスで残す
        let absolute = std::path::absolute(tmp).ok()?;
        let text = absolute.to_str()?;
        fs::create_dir_all(dir).ok()?;
        let record = dir.join(format!("{}-{seq}.{JOURNAL_EXT}", std::process::id()));
        fs::File::create(&record)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .ok()?;
        Some(Self(record))
    }
}

impl Drop for PendingRecord {
    fn drop(&mut self) {
        remove_file_best_effort(&self.0);
    }
}

/// 前回の強制終了で残った書き込み記録をたどり、指す一時ファイルと記録を消す
///
/// 失敗は無視する
///
/// # Arguments
/// * `dir` - 書き込み記録を置くフォルダ
fn recover_journal(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let record = entry.path();
        if record.extension() != Some(OsStr::new(JOURNAL_EXT)) {
            continue;
        }
        remove_recorded_tmp(&record);
        remove_file_best_effort(&record);
    }
}

/// 書き込み記録が指す一時ファイルを消す
///
/// 一時ファイルの名前の形で、記録より後に作られたものだけを消す。記録を書いたあとで
/// 作成に失敗した場合に、利用者の同名ファイルを巻き込まないため
///
/// # Arguments
/// * `record` - 書き込み記録ファイル
fn remove_recorded_tmp(record: &Path) {
    let Ok(text) = fs::read_to_string(record) else {
        return;
    };
    let tmp = Path::new(&text);
    if !tmp.file_name().is_some_and(|name| is_tmp_name(name, None)) {
        return;
    }
    let modified = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    if let (Some(tmp_time), Some(record_time)) = (modified(tmp), modified(record))
        && tmp.is_file()
        && tmp_time >= record_time
    {
        remove_file_best_effort(tmp);
    }
}

/// 一時ファイルへ本文を書き、ディスクへ同期する
///
/// # Arguments
/// * `file` - 一時ファイルの書き込み用ハンドル
/// * `bytes` - 書き込む本文
///
/// # Errors
/// 書き込みまたは同期に失敗した場合
fn write_tmp_file(mut file: fs::File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// 同じディレクトリの一時ファイルを本ファイルへ差し替える
///
/// `fs::rename` は Windows でも既存の本ファイルを残したまま置き換える。先に消すと本ファイルが空くため消さない
/// ウイルス対策や検索インデクサが本ファイルを一瞬開いているだけの失敗は、間を空けて数回やり直す
///
/// # Arguments
/// * `from` - 書き込み済みの一時ファイル
/// * `to` - 本ファイルのパス
///
/// # Errors
/// 差し替えに失敗した場合 (やり直しても開かれたままのときを含む。OS のエラーコードは保つ)
pub(crate) fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    rename_with_retry(from, to, &REPLACE_RETRY_DELAYS)
}

/// フォルダを改名する
///
/// 中のファイルをウイルス対策などが一時的に開いているための失敗は、間を空けて数回やり直す
///
/// # Arguments
/// * `from` - 改名するフォルダ
/// * `to` - 改名後のパス
///
/// # Errors
/// 改名に失敗した場合 (やり直しても開かれたままのときを含む。OS のエラーコードは保つ)
pub(crate) fn rename_dir(from: &Path, to: &Path) -> io::Result<()> {
    rename_with_retry(from, to, &DIR_RENAME_RETRY_DELAYS)
}

/// 開かれているための一時的な失敗なら、`delays` の間を空けて改名をやり直す
fn rename_with_retry(from: &Path, to: &Path, delays: &[Duration]) -> io::Result<()> {
    let mut delays = delays.iter();
    loop {
        match fs::rename(from, to) {
            Err(error) if is_transient_lock(&error) => {
                let Some(&delay) = delays.next() else {
                    return Err(error);
                };
                std::thread::sleep(delay);
            }
            result => return result,
        }
    }
}

/// ほかのプロセスがファイルを開いているための一時的な失敗か
///
/// 読み取り専用などの一時的でないアクセス拒否も区別せずやり直す。諦めるまでの待ちはファイルが 0.75 秒、フォルダが 6.3 秒
///
/// # Arguments
/// * `error` - 差し替えの失敗
///
/// # Returns
/// * `bool` - 共有違反かアクセス拒否なら `true`
fn is_transient_lock(error: &io::Error) -> bool {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    error
        .raw_os_error()
        .and_then(|code| u32::try_from(code).ok())
        .is_some_and(|code| code == ERROR_SHARING_VIOLATION.0 || code == ERROR_ACCESS_DENIED.0)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// ディレクトリ直下のファイル名を昇順で返す
    fn file_names(dir: &TempDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// 既存のファイルの末尾へ追記し、無いファイルは作らずに失敗すること
    #[test]
    fn append_synced_appends_only_to_existing_file() {
        let dir = TempDir::new("persist-append");
        let path = dir.join("log.dat");
        assert_eq!(
            append_synced(&path, b"x").expect_err("missing file").kind(),
            io::ErrorKind::NotFound
        );
        assert!(!path.exists());

        write_atomic(&path, b"head").expect("write");
        append_synced(&path, b"-tail").expect("append");
        assert_eq!(fs::read(&path).expect("read"), b"head-tail");
    }

    /// 無い宛先へ書いて読み戻せること
    #[test]
    fn write_atomic_creates_file() {
        let dir = TempDir::new("persist-create");
        let path = dir.join("config.toml");
        write_atomic(&path, b"hello").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"hello");
        assert_eq!(file_names(&dir), ["config.toml"]);
    }

    /// 既存ファイルを上書きしても一時ファイルを残さないこと
    #[test]
    fn write_atomic_overwrites_without_leaving_tmp() {
        let dir = TempDir::new("persist-overwrite");
        let path = dir.join("config.toml");
        fs::write(&path, b"old").expect("seed");
        write_atomic(&path, b"new").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(file_names(&dir), ["config.toml"]);
    }

    /// 同じ内容なら書かず、違う内容や無いファイルなら書くこと
    #[test]
    fn write_atomic_if_changed_skips_identical_content() {
        let dir = TempDir::new("persist-if-changed");
        let path = dir.join("icon.png");
        // 無いファイルは書く
        assert!(write_atomic_if_changed(&path, b"one").expect("create"));
        // 同じ内容は書かない (更新日時も変わらない)
        let before = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert!(!write_atomic_if_changed(&path, b"one").expect("skip"));
        let after = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(before, after);
        // 違う内容は書く
        assert!(write_atomic_if_changed(&path, b"two").expect("update"));
        assert_eq!(fs::read(&path).expect("read"), b"two");
        assert_eq!(file_names(&dir), ["icon.png"]);
    }

    /// 無い宛先には書き、既にある宛先は置き換えず一時ファイルも残さないこと
    #[test]
    fn write_new_atomic_never_replaces_existing_file() {
        let dir = TempDir::new("persist-new");
        let path = dir.join("out.md");
        write_new_atomic(&path, b"first").expect("create");
        assert_eq!(fs::read(&path).expect("read"), b"first");
        let error = write_new_atomic(&path, b"second").expect_err("exists");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).expect("read"), b"first");
        assert_eq!(file_names(&dir), ["out.md"]);
    }

    /// 親ディレクトリが無くても作って書くこと
    #[test]
    fn write_atomic_creates_missing_parent() {
        let dir = TempDir::new("persist-parent");
        let path = dir.join("nested").join("config.toml");
        write_atomic(&path, b"nested").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"nested");
        assert_eq!(file_names(&dir), ["nested"]);
        assert_eq!(
            fs::read_dir(dir.join("nested")).expect("read_dir").count(),
            1
        );
    }

    /// 差し替えに失敗したとき一時ファイルを残さないこと
    ///
    /// 宛先がディレクトリだと差し替えが失敗する
    #[test]
    fn write_atomic_removes_tmp_on_failure() {
        let dir = TempDir::new("persist-failure");
        let path = dir.join("config.toml");
        fs::create_dir(&path).expect("dest dir");
        assert!(write_atomic(&path, b"data").is_err());
        assert_eq!(file_names(&dir), ["config.toml"]);
        assert!(path.is_dir());
    }

    /// 既存の本ファイルを消さずに一時ファイルで置き換えること
    #[test]
    fn replace_file_overwrites_destination_and_removes_tmp() {
        let dir = TempDir::new("persist-replace");
        let path = dir.join("config.toml");
        let tmp = dir.join("config.toml.replace");
        fs::write(&path, b"old-config").expect("dest");
        fs::write(&tmp, b"new-config").expect("tmp");
        replace_file(&tmp, &path).expect("replace");
        assert_eq!(fs::read(&path).expect("read"), b"new-config");
        assert!(path.is_file());
        assert!(!tmp.exists());
    }

    /// 共有を許さずに開いたハンドルを返す (ほかのプロセスが掴んでいる状態の代わり)
    fn open_exclusive(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;

        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("open exclusive")
    }

    /// 本ファイルが一瞬開かれているだけなら、閉じられたあとで差し替えること
    #[test]
    fn replace_file_retries_while_destination_is_briefly_locked() {
        let dir = TempDir::new("persist-replace-retry");
        let path = dir.join("config.toml");
        let tmp = dir.join("config.toml.replace");
        fs::write(&path, b"old-config").expect("dest");
        fs::write(&tmp, b"new-config").expect("tmp");
        let lock = open_exclusive(&path);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            drop(lock);
        });
        replace_file(&tmp, &path).expect("replace after release");
        release.join().expect("join");
        assert_eq!(fs::read(&path).expect("read"), b"new-config");
        assert!(!tmp.exists());
    }

    /// 開かれたままなら諦め、OS のエラーコードを保って一時ファイルも本ファイルも残すこと
    #[test]
    fn replace_file_gives_up_with_os_error_while_destination_stays_locked() {
        let dir = TempDir::new("persist-replace-locked");
        let path = dir.join("config.toml");
        let tmp = dir.join("config.toml.replace");
        fs::write(&path, b"old-config").expect("dest");
        fs::write(&tmp, b"new-config").expect("tmp");
        let lock = open_exclusive(&path);
        let error = replace_file(&tmp, &path).expect_err("locked");
        drop(lock);
        assert!(is_transient_lock(&error), "想定外: {error:?}");
        assert_eq!(fs::read(&path).expect("read"), b"old-config");
        assert_eq!(fs::read(&tmp).expect("read tmp"), b"new-config");
    }

    /// フォルダ内のファイルが一瞬開かれているだけなら、閉じられたあとで改名すること
    #[test]
    fn rename_dir_retries_while_file_inside_is_briefly_locked() {
        let dir = TempDir::new("persist-rename-dir");
        let from = dir.join("staging");
        let to = dir.join("model");
        fs::create_dir(&from).expect("mkdir");
        fs::write(from.join("model.bin"), b"weights").expect("seed");
        let lock = open_exclusive(&from.join("model.bin"));
        // 前提: 開かれている間はフォルダを改名できない
        let error = fs::rename(&from, &to).expect_err("locked");
        assert!(is_transient_lock(&error), "想定外: {error:?}");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            drop(lock);
        });
        rename_dir(&from, &to).expect("rename after release");
        release.join().expect("join");
        assert_eq!(fs::read(to.join("model.bin")).expect("read"), b"weights");
        assert!(!from.exists());
    }

    /// 利用者が `<名前>.tmp` を持っていても消さずに書けること
    #[test]
    fn write_atomic_keeps_user_file_named_like_old_tmp() {
        let dir = TempDir::new("persist-user-tmp");
        let path = dir.join("x.ja.md");
        let user_file = dir.join("x.ja.md.tmp");
        fs::write(&user_file, b"user-data").expect("seed user file");
        write_atomic(&path, b"translated").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"translated");
        assert_eq!(fs::read(&user_file).expect("read user"), b"user-data");
        assert_eq!(file_names(&dir), ["x.ja.md", "x.ja.md.tmp"]);
    }

    /// 一時ファイルを `age` 前に更新されたことにする
    fn backdate(path: &Path, age: Duration) {
        let file = fs::OpenOptions::new().write(true).open(path).expect("open");
        file.set_modified(SystemTime::now() - age)
            .expect("set_modified");
    }

    /// 一時ファイルの名前の形だけを対象にすること
    #[test]
    fn is_tmp_name_matches_only_generated_names() {
        let any = |name: &str| is_tmp_name(OsStr::new(name), None);
        assert!(any("config.toml.123-0.tmp"));
        assert!(any("x.ja.md.4567-89.tmp"));
        // 利用者の `.tmp` や形の違う名前は対象外
        assert!(!any("x.ja.md.tmp"));
        assert!(!any("config.toml.123.tmp"));
        assert!(!any("config.toml.a-1.tmp"));
        assert!(!any("config.toml.1-b.tmp"));
        assert!(!any("config.toml.1-2.bak"));
        assert!(!any(".1-2.tmp"));
        // 本ファイル名を指定すると他のファイルの一時ファイルは対象外
        let for_config =
            |name: &str| is_tmp_name(OsStr::new(name), Some(OsStr::new("config.toml")));
        assert!(for_config("config.toml.1-2.tmp"));
        assert!(!for_config("glossary.toml.1-2.tmp"));
    }

    /// 古い一時ファイルだけを消し、新しいものと利用者のファイルは残すこと
    #[test]
    fn sweep_removes_only_stale_tmp_files() {
        let dir = TempDir::new("persist-sweep");
        let stale = dir.join("out.md.99999-0.tmp");
        let fresh = dir.join("out.md.99999-1.tmp");
        let user = dir.join("out.md.tmp");
        let other = dir.join("other.md.99999-0.tmp");
        for file in [&stale, &fresh, &user, &other] {
            fs::write(file, b"x").expect("seed");
        }
        backdate(&stale, Duration::from_hours(2));
        backdate(&user, Duration::from_hours(2));
        backdate(&other, Duration::from_hours(2));

        sweep_stale_tmp_files(dir.path(), Some(OsStr::new("out.md")), STALE_TMP_AGE);
        assert_eq!(
            file_names(&dir),
            ["other.md.99999-0.tmp", "out.md.99999-1.tmp", "out.md.tmp"]
        );

        // 本ファイル名を問わない掃除では他のファイルの残骸も消える
        sweep_stale_tmp_files(dir.path(), None, STALE_TMP_AGE);
        assert_eq!(file_names(&dir), ["out.md.99999-1.tmp", "out.md.tmp"]);
    }

    /// 書き込み時の走査はフォルダにつき 1 回だけとすること
    #[test]
    fn write_atomic_scans_each_folder_once() {
        let dir = TempDir::new("persist-sweep-once");
        write_atomic(&dir.join("a.md"), b"a").expect("first");
        // 2 回目以降は走査しないため、あとから現れた古い一時ファイルは残る
        let stale = dir.join("b.md.99999-0.tmp");
        fs::write(&stale, b"half").expect("seed");
        backdate(&stale, Duration::from_hours(2));
        write_atomic(&dir.join("b.md"), b"b").expect("second");
        assert_eq!(file_names(&dir), ["a.md", "b.md", "b.md.99999-0.tmp"]);
    }

    /// 初回の走査で見つけた別名の一時ファイルも、その名前を書くときに消すこと
    ///
    /// 同名でない一時ファイルと、形の合う利用者のファイルは消さない
    #[test]
    fn write_atomic_sweeps_only_same_name_candidates() {
        let dir = TempDir::new("persist-sweep-names");
        let stale = dir.join("b.md.99999-0.tmp");
        let user = dir.join("backup.2023-12.tmp");
        for file in [&stale, &user] {
            fs::write(file, b"x").expect("seed");
            backdate(file, Duration::from_hours(2));
        }
        write_atomic(&dir.join("a.md"), b"a").expect("first");
        // 別名の候補は a.md の書き込みでは消さない
        assert_eq!(
            file_names(&dir),
            ["a.md", "b.md.99999-0.tmp", "backup.2023-12.tmp"]
        );
        write_atomic(&dir.join("b.md"), b"b").expect("second");
        assert_eq!(file_names(&dir), ["a.md", "b.md", "backup.2023-12.tmp"]);
    }

    /// 書き込み時に古い一時ファイルを掃除すること
    #[test]
    fn write_atomic_sweeps_stale_tmp_of_same_file() {
        let dir = TempDir::new("persist-sweep-write");
        let path = dir.join("out.md");
        let stale = dir.join("out.md.99999-0.tmp");
        fs::write(&stale, b"half").expect("seed");
        backdate(&stale, Duration::from_hours(2));
        write_atomic(&path, b"done").expect("write");
        assert_eq!(file_names(&dir), ["out.md"]);
    }

    /// 一時ファイルの名前が埋まっていたら別の名前で作ること
    #[test]
    fn create_tmp_file_skips_existing_names() {
        let dir = TempDir::new("persist-tmp-collision");
        let path = dir.join("out.txt");
        let (first, _first_file, _) = create_tmp_file(&path, None).expect("first");
        let (second, _second_file, _) = create_tmp_file(&path, None).expect("second");
        assert_ne!(first, second);
        assert!(first.is_file());
        assert!(second.is_file());
    }

    /// 差し替えが済んだら書き込み記録を残さないこと
    #[test]
    fn pending_record_is_removed_when_dropped() {
        let dir = TempDir::new("persist-journal-drop");
        let journal = TempDir::new("persist-journal-drop-log");
        let (tmp, file, record) =
            create_tmp_file(&dir.join("out.md"), Some(journal.path())).expect("create");
        assert_eq!(file_names(&journal).len(), 1);
        drop(file);
        drop(record);
        assert_eq!(file_names(&journal).len(), 0);
        assert!(tmp.is_file());
    }

    /// 強制終了で記録だけ残った場合に、次の起動で一時ファイルと記録を消すこと
    ///
    /// 出力先の一時ファイルは経過時間が足りなくても消し、他のファイルは触らない
    #[test]
    fn recover_journal_removes_tmp_left_by_killed_process() {
        let dir = TempDir::new("persist-journal-recover");
        let journal = TempDir::new("persist-journal-recover-log");
        let user = dir.join("note.md");
        fs::write(&user, b"user").expect("seed user file");
        let (tmp, file, record) =
            create_tmp_file(&dir.join("out.md"), Some(journal.path())).expect("create");
        // プロセスが落ちて記録の後始末が走らなかった状況
        drop(file);
        std::mem::forget(record);
        assert!(tmp.is_file());

        recover_journal(journal.path());
        assert_eq!(file_names(&dir), ["note.md"]);
        assert_eq!(file_names(&journal).len(), 0);
    }

    /// 記録より前からある同じ形のファイルは、利用者のものとして消さないこと
    #[test]
    fn recover_journal_keeps_file_older_than_record() {
        let dir = TempDir::new("persist-journal-older");
        let journal = TempDir::new("persist-journal-older-log");
        let existing = dir.join("out.md.99999-0.tmp");
        fs::write(&existing, b"user").expect("seed");
        backdate(&existing, Duration::from_mins(5));
        let record = PendingRecord::create(journal.path(), &existing, 0).expect("record");
        std::mem::forget(record);

        recover_journal(journal.path());
        assert_eq!(file_names(&dir), ["out.md.99999-0.tmp"]);
        assert_eq!(file_names(&journal).len(), 0);
    }

    /// 一時ファイルの形でないパスを指す記録では何も消さないこと
    #[test]
    fn recover_journal_ignores_non_tmp_target() {
        let dir = TempDir::new("persist-journal-shape");
        let journal = TempDir::new("persist-journal-shape-log");
        let target = dir.join("report.md");
        fs::write(&target, b"user").expect("seed");
        fs::write(journal.join("1-0.pending"), target.to_str().expect("utf-8")).expect("record");

        recover_journal(journal.path());
        assert_eq!(file_names(&dir), ["report.md"]);
        assert_eq!(file_names(&journal).len(), 0);
    }
}
