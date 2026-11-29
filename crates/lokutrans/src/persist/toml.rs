//! 設定・用語集・履歴向けの TOML 読み書き
//!
//! 壊れているときは隣の `.bak` へ退避する。書き戻しの有無は呼び出し側で選ぶ
//! 読めなかっただけ (共有違反など) のときは退避せず、本ファイルを守るため保存しない
//! 履歴のように中身を残したくないファイルは、退避するときも DPAPI で暗号化する
//! 設定のように項目が独立している TOML は、不正な項目だけを既定へ戻して読める

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use toml::{Table, Value};
use zeroize::Zeroizing;

use super::{dpapi, write_atomic};
use crate::error::{ConfigError, Error};
use crate::paths;

// ======================================================================
// 定数
// ======================================================================

/// 暗号化した TOML の先頭に置く識別子
///
/// 平文の TOML は NUL を含まないため、この先頭とは取り違えない
const SEALED_MAGIC: &[u8] = b"LTSEAL1\0";

/// 記録ごとに暗号化した履歴の追記形式の先頭に置く識別子
///
/// 中身は記録ごとに暗号化済みなので、退避するときに重ねて暗号化しない
pub(crate) const HISTORY_LOG_MAGIC: &[u8] = b"LTHLOG1\0";

/// 退避ファイルの世代数の上限 (`.bak` と `.bak.1` から `.bak.99`)
const MAX_BACKUP_GENERATIONS: u32 = 99;

// ======================================================================
// 型
// ======================================================================

/// TOML 読み込みの結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TomlLoad<T> {
    /// 使う値
    pub value: T,
    /// 以後保存してよいか
    pub persistable: bool,
    /// 壊れて退避したときなどの説明
    pub warning: Option<String>,
}

/// 壊れた TOML の退避メッセージ
#[derive(Debug, Clone, Copy)]
pub(crate) struct TomlKind {
    /// ログの主語 (`設定` / `用語集` / `履歴`)
    pub noun: &'static str,
    /// ユーザー向けのファイル呼称
    pub file_noun: &'static str,
    /// 退避後に使う値の説明 (`既定値` / `空`)
    pub recovered_as: &'static str,
    /// 暗号化されていない内容を、暗号化して退避するか
    pub seal_backup: bool,
}

/// 退避後に既定値を本ファイルへ書き戻す関数
type TomlRewrite<T> = fn(&T, &Path) -> Result<(), Error>;

impl TomlKind {
    /// 設定ファイル
    pub const CONFIG: Self = Self {
        noun: "設定",
        file_noun: "設定ファイル",
        recovered_as: "既定値",
        seal_backup: false,
    };
    /// 用語集
    pub const GLOSSARY: Self = Self {
        noun: "用語集",
        file_noun: "用語集",
        recovered_as: "空",
        seal_backup: false,
    };
    /// 翻訳履歴
    pub const HISTORY: Self = Self {
        noun: "履歴",
        file_noun: "履歴",
        recovered_as: "空",
        seal_backup: true,
    };
}

// ======================================================================
// 読み書き
// ======================================================================

/// 指定パスから TOML を読み、sanitize して返す
///
/// ファイルが無ければ既定値。UTF-8 でない内容は I/O エラーでなく解析エラーとして返す
///
/// # Arguments
/// * `path` - 読み込み元
/// * `sanitize` - 読み込み後の補正
///
/// # Returns
/// * `Result<T, Error>` - 読み込んだ値
///
/// # Errors
/// 読み込みに失敗した場合 (`Error::Io`)、または内容が不正な場合 (`ConfigError::Parse`)
pub(crate) fn read_toml<T>(path: &Path, sanitize: impl FnOnce(&mut T)) -> Result<T, Error>
where
    T: Default + DeserializeOwned,
{
    if !path.is_file() {
        return Ok(T::default());
    }
    let bytes = fs::read(path)?;
    parse_toml(&bytes, sanitize)
}

/// 指定パスから TOML を読み、不正な項目だけを既定へ戻して sanitize して返す
///
/// TOML として解釈できない内容や、項目を外しても型に合わない内容は解析エラーにする
/// 配列の中身は項目単位に分けず、配列ごと既定へ戻す
///
/// # Arguments
/// * `path` - 読み込み元
/// * `sanitize` - 読み込み後の補正
///
/// # Returns
/// * `Result<T, Error>` - 読み込んだ値。ファイルが無ければ既定値
///
/// # Errors
/// 読み込みに失敗した場合 (`Error::Io`)、または項目を外しても内容が不正な場合 (`ConfigError::Parse`)
pub(crate) fn read_toml_lenient<T>(path: &Path, sanitize: impl FnOnce(&mut T)) -> Result<T, Error>
where
    T: Default + DeserializeOwned,
{
    if !path.is_file() {
        return Ok(T::default());
    }
    let bytes = fs::read(path)?;
    let raw = std::str::from_utf8(&bytes).map_err(|error| ConfigError::Parse(error.to_string()))?;
    let mut table: Table =
        toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
    let mut value: T = match table.clone().try_into() {
        Ok(value) => value,
        Err(error) => {
            let invalid = invalid_paths::<T>(&table);
            if invalid.is_empty() {
                return Err(ConfigError::Parse(error.to_string()).into());
            }
            for path in &invalid {
                remove_path(&mut table, path);
            }
            let value = table
                .try_into()
                .map_err(|error: toml::de::Error| ConfigError::Parse(error.to_string()))?;
            for path in &invalid {
                log::warn!("設定の項目が不正なため既定値へ戻した: {}", path.join("."));
            }
            value
        }
    };
    sanitize(&mut value);
    Ok(value)
}

/// 単独では `T` として読めない項目のパスを集める
///
/// 各項目は他の項目が無くても既定で補える前提で、項目 1 つだけの TOML を試して調べる
///
/// # Arguments
/// * `table` - 読み込んだ TOML の最上位
///
/// # Returns
/// * `Vec<Vec<String>>` - 既定へ戻す項目のキー列
fn invalid_paths<T: DeserializeOwned>(table: &Table) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    collect_invalid::<T>(&mut Vec::new(), table, &mut found);
    found
}

/// `table` の各項目を調べ、読めないものを `found` へ足す
///
/// # Arguments
/// * `prefix` - `table` までのキー列
/// * `table` - 調べる表
/// * `found` - 読めない項目のキー列の出力先
fn collect_invalid<T: DeserializeOwned>(
    prefix: &mut Vec<String>,
    table: &Table,
    found: &mut Vec<Vec<String>>,
) {
    for (key, value) in table {
        prefix.push(key.clone());
        if !accepts::<T>(prefix, value) {
            found.extend(culprits::<T>(prefix, value));
        }
        prefix.pop();
    }
}

/// 読めない項目の戻し先を決める
///
/// 表の子を外せば読めるようになるときは子だけ、そうでなければ項目ごと戻す
///
/// # Arguments
/// * `prefix` - `value` までのキー列
/// * `value` - 読めなかった項目
///
/// # Returns
/// * `Vec<Vec<String>>` - 既定へ戻す項目のキー列
fn culprits<T: DeserializeOwned>(prefix: &mut Vec<String>, value: &Value) -> Vec<Vec<String>> {
    if let Value::Table(child) = value {
        let mut nested = Vec::new();
        collect_invalid::<T>(prefix, child, &mut nested);
        let mut trimmed = child.clone();
        for path in &nested {
            remove_path(&mut trimmed, &path[prefix.len()..]);
        }
        if !nested.is_empty() && accepts::<T>(prefix, &Value::Table(trimmed)) {
            return nested;
        }
    }
    vec![prefix.clone()]
}

/// `path` の位置に `value` だけを置いた TOML が `T` として読めるか返す
fn accepts<T: DeserializeOwned>(path: &[String], value: &Value) -> bool {
    let mut node = value.clone();
    for key in path.iter().rev() {
        let mut table = Table::new();
        table.insert(key.clone(), node);
        node = Value::Table(table);
    }
    node.try_into::<T>().is_ok()
}

/// `path` の位置の項目を取り除く
fn remove_path(table: &mut Table, path: &[String]) {
    match path {
        [] => {}
        [last] => {
            table.remove(last);
        }
        [first, rest @ ..] => {
            if let Some(Value::Table(child)) = table.get_mut(first) {
                remove_path(child, rest);
            }
        }
    }
}

/// バイト列を TOML として解釈し、sanitize して返す
///
/// # Arguments
/// * `bytes` - TOML の本文
/// * `sanitize` - 読み込み後の補正
///
/// # Returns
/// * `Result<T, Error>` - 読み込んだ値
///
/// # Errors
/// UTF-8 でない、または TOML として不正な場合 (`ConfigError::Parse`)
fn parse_toml<T>(bytes: &[u8], sanitize: impl FnOnce(&mut T)) -> Result<T, Error>
where
    T: DeserializeOwned,
{
    let raw = std::str::from_utf8(bytes).map_err(|error| ConfigError::Parse(error.to_string()))?;
    let mut value: T =
        toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
    sanitize(&mut value);
    Ok(value)
}

/// 指定パスへ TOML を原子的に書く
///
/// # Arguments
/// * `value` - 書き出す値
/// * `path` - 書き込み先
///
/// # Errors
/// 直列化、書き込み、または差し替えに失敗した場合
pub(crate) fn write_toml<T: Serialize>(value: &T, path: &Path) -> Result<(), Error> {
    let raw =
        toml::to_string_pretty(value).map_err(|error| ConfigError::Serialize(error.to_string()))?;
    write_atomic(path, raw.as_bytes())?;
    Ok(())
}

/// 本文を DPAPI で暗号化し、先頭に識別子を付ける
///
/// # Arguments
/// * `plain` - 暗号化する本文
///
/// # Returns
/// * `io::Result<Vec<u8>>` - 識別子と暗号文
///
/// # Errors
/// 暗号化に失敗した場合
fn seal_bytes(plain: &[u8]) -> io::Result<Vec<u8>> {
    let sealed = dpapi::protect(plain)?;
    let mut bytes = Vec::with_capacity(SEALED_MAGIC.len() + sealed.len());
    bytes.extend_from_slice(SEALED_MAGIC);
    bytes.extend_from_slice(&sealed);
    Ok(bytes)
}

/// 指定パスから読み、壊れていれば退避する
///
/// # Arguments
/// * `path` - 読み込み元
/// * `load_from` - 本ファイルの解釈
/// * `recover` - 解釈失敗時の退避
///
/// # Returns
/// * `TomlLoad<T>` - 使う値と、以後保存してよいか
pub(crate) fn load_recovering<T: Default>(
    path: &Path,
    load_from: impl FnOnce(&Path) -> Result<T, Error>,
    recover: impl FnOnce(&Path, &Error) -> TomlLoad<T>,
) -> TomlLoad<T> {
    if !path.is_file() {
        return TomlLoad {
            value: T::default(),
            persistable: true,
            warning: None,
        };
    }
    match load_from(path) {
        Ok(value) => TomlLoad {
            value,
            persistable: true,
            warning: None,
        },
        Err(error) => recover(path, &error),
    }
}

/// 壊れた本ファイルを隣の `.bak` へ退避する
///
/// 既存の退避ファイルは上書きせず、内容が違えば `.bak.1` のように世代を足す
/// `rewrite` があるときは既定値を本ファイルへ書き戻す
/// 読み込み自体の失敗 (`Error::Io`) は壊れていると限らないため、退避も書き戻しもせず保存不可にする
///
/// # Arguments
/// * `path` - 壊れた本ファイル
/// * `error` - 読み込み失敗の理由
/// * `kind` - 警告文の種類
/// * `rewrite` - 退避後に既定値を書く関数。無ければ本ファイルは触らない
///
/// # Returns
/// * `TomlLoad<T>` - 既定値。退避できたときだけ保存可。書き戻し失敗時と読み込み失敗時は保存不可
pub(crate) fn recover_corrupt<T: Default>(
    path: &Path,
    error: &Error,
    kind: TomlKind,
    rewrite: Option<TomlRewrite<T>>,
) -> TomlLoad<T> {
    if matches!(error, Error::Io(_)) {
        return unreadable(path, error, kind);
    }
    match backup_corrupt(path, kind.seal_backup) {
        Ok(backup) => {
            log::warn!(
                "{}が壊れているため退避した: {} -> {} ({error})",
                kind.noun,
                path.display(),
                backup.display()
            );
            let value = T::default();
            let persistable = rewrite.is_none_or(|save| match save(&value, path) {
                Ok(()) => true,
                Err(save_error) => {
                    log::error!("退避後の既定値書き込みに失敗した: {save_error}");
                    false
                }
            });
            TomlLoad {
                value,
                persistable,
                warning: Some(format!(
                    "{}が壊れていたため{}で起動しました。元の内容は {} に残しています",
                    kind.file_noun,
                    kind.recovered_as,
                    backup.display()
                )),
            }
        }
        Err(backup_error) => {
            log::error!(
                "{}が壊れており退避にも失敗した: {error}; {backup_error}",
                kind.noun
            );
            TomlLoad {
                value: T::default(),
                persistable: false,
                warning: Some(format!(
                    "{}が壊れており、退避にも失敗したため保存しません",
                    kind.file_noun
                )),
            }
        }
    }
}

/// 壊れた本ファイルを、既存の退避を消さずに退避する
///
/// 空いている最初の世代 (`.bak`、`.bak.1`、...) へ書く。同じ内容の退避が既にあればそれを使う
/// `seal` のときは、暗号化されていない内容を DPAPI で暗号化して書く
///
/// # Arguments
/// * `path` - 壊れた本ファイル
/// * `seal` - 暗号化されていない内容を暗号化して退避するか
///
/// # Returns
/// * `io::Result<PathBuf>` - 退避先
///
/// # Errors
/// 読み込み、暗号化、書き込みに失敗した場合、または世代の空きが無い場合
fn backup_corrupt(path: &Path, seal: bool) -> io::Result<PathBuf> {
    // 暗号化して退避するときの平文は、使い終えたら消去する
    let source = Zeroizing::new(fs::read(path)?);
    let needs_seal =
        seal && !source.starts_with(SEALED_MAGIC) && !source.starts_with(HISTORY_LOG_MAGIC);
    for generation in 0..=MAX_BACKUP_GENERATIONS {
        let candidate = backup_generation_path(path, generation);
        match fs::read(&candidate) {
            Ok(existing) => {
                if backup_matches(&existing, &source, needs_seal) {
                    return Ok(candidate);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let sealed;
                let body: &[u8] = if needs_seal {
                    sealed = seal_bytes(&source)?;
                    &sealed
                } else {
                    &source
                };
                write_atomic(&candidate, body)?;
                return Ok(candidate);
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "退避ファイルの空きが無い",
    ))
}

/// 既存の退避ファイルが、いま退避したい内容と同じか返す
///
/// 暗号化して退避する場合は暗号文が毎回変わるため、復号して比べる
///
/// # Arguments
/// * `existing` - 既存の退避ファイルの内容
/// * `source` - 壊れた本ファイルの内容
/// * `sealed` - 退避時に暗号化するか
///
/// # Returns
/// * `bool` - 同じ内容なら `true`
fn backup_matches(existing: &[u8], source: &[u8], sealed: bool) -> bool {
    if !sealed {
        return existing == source;
    }
    existing
        .strip_prefix(SEALED_MAGIC)
        .and_then(|body| dpapi::unprotect(body).ok())
        .is_some_and(|plain| plain.as_slice() == source)
}

/// 退避ファイルの世代ごとのパスを返す
///
/// 世代 0 は `config.toml.bak`、世代 1 以降は `config.toml.bak.1` のように番号を足す
///
/// # Arguments
/// * `path` - 本ファイル
/// * `generation` - 世代
///
/// # Returns
/// * `PathBuf` - 退避先
fn backup_generation_path(path: &Path, generation: u32) -> PathBuf {
    let backup = sibling_backup_path(path);
    if generation == 0 {
        return backup;
    }
    let mut name = backup.into_os_string();
    name.push(format!(".{generation}"));
    PathBuf::from(name)
}

/// 読み込めなかった本ファイルを触らず、保存しない既定値を返す
///
/// # Arguments
/// * `path` - 読めなかった本ファイル
/// * `error` - 読み込み失敗の理由
/// * `kind` - 警告文の種類
///
/// # Returns
/// * `TomlLoad<T>` - 既定値。保存不可
fn unreadable<T: Default>(path: &Path, error: &Error, kind: TomlKind) -> TomlLoad<T> {
    log::error!(
        "{}を読み込めなかったため保存しないモードで起動する: {} ({error})",
        kind.noun,
        path.display()
    );
    TomlLoad {
        value: T::default(),
        persistable: false,
        warning: Some(format!(
            "{}を読み込めなかったため{}で起動しました。元のファイルを守るため、再起動するまで保存しません",
            kind.file_noun, kind.recovered_as
        )),
    }
}

/// ポータブル初回で、インストール版のファイルが無くて宛先が空ならコピーする
///
/// # Arguments
/// * `src` - 通常インストール側のファイル
/// * `dest` - ポータブルの `data` 側
/// * `noun` - ログの主語
pub(crate) fn adopt_installed_file(src: &Path, dest: &Path, noun: &str) {
    if !paths::is_portable_mode() {
        return;
    }
    match paths::copy_file_if_absent(src, dest) {
        Ok(true) => {
            log::info!(
                "{noun}をポータブルの data へコピーしました: {} -> {}",
                src.display(),
                dest.display()
            );
        }
        Ok(false) => {}
        Err(error) => {
            log::warn!("{noun}のポータブル移行に失敗しました: {error}");
        }
    }
}

/// 本ファイル隣の退避パスを返す
///
/// `config.toml` なら `config.toml.bak`
///
/// # Arguments
/// * `path` - 本ファイル
///
/// # Returns
/// * `PathBuf` - 退避先
pub(crate) fn sibling_backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map_or_else(|| "file.toml".into(), std::ffi::OsStr::to_os_string);
    name.push(".bak");
    path.with_file_name(name)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
