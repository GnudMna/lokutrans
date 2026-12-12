//! 配置したファイルの検証
//!
//! 推論に必要なファイルの有無と、固定したサイズ・SHA-256 との照合

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use lokutrans_updater::digest::to_hex;
use sha2::{Digest, Sha256};

use super::{
    CONFIG_JSON_FILE, MAX_MODEL_FILE_BYTES, ModelSpec, PinnedFile, SOURCE_SPM_FILE, SPM_MODEL_FILE,
    TARGET_SPM_FILE, TokenizerSpec,
};

// ======================================================================
// 必須ファイルとサイズ
// ======================================================================

/// 固定サイズがダウンロード可能な範囲か
///
/// # Arguments
/// * `size` - ピンしたバイトサイズ
///
/// # Returns
/// * `bool` - 1 以上かつ絶対上限以下なら `true`
#[must_use]
pub const fn pinned_file_size_allowed(size: u64) -> bool {
    size > 0 && size <= MAX_MODEL_FILE_BYTES
}

/// 推論に必要なファイルが揃っているか
///
/// 重みファイル (`model.bin` など) に加え、`tokenizer` が読むファイルが要る
/// `CTranslate2` の系統は `config.json` も要る
/// `TokenizerSpec::Auto` は `source.spm`+`target.spm` か `spm.model`
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 固定版 (重みのファイル名とトークナイザの読み込み方)
///
/// # Returns
/// * `bool` - 必要ファイルがあれば `true`
#[must_use]
pub fn has_required_files(dir: &Path, spec: &ModelSpec) -> bool {
    if !dir.join(spec.model_bin.name).is_file() {
        return false;
    }
    match spec.tokenizer {
        TokenizerSpec::Embedded => true,
        tokenizer => dir.join(CONFIG_JSON_FILE).is_file() && has_tokenizer(dir, tokenizer),
    }
}

fn has_tokenizer(dir: &Path, tokenizer: TokenizerSpec) -> bool {
    match tokenizer {
        TokenizerSpec::Embedded => true,
        TokenizerSpec::Auto => {
            let dual = dir.join(SOURCE_SPM_FILE).is_file() && dir.join(TARGET_SPM_FILE).is_file();
            dual || dir.join(SPM_MODEL_FILE).is_file()
        }
        TokenizerSpec::SentencePiece { source, target } => {
            dir.join(source).is_file() && dir.join(target).is_file()
        }
    }
}

/// `model.bin` のサイズが固定値と一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `bool` - ファイルがありサイズが一致すれば `true`
#[must_use]
pub fn model_bin_size_matches(dir: &Path, spec: &ModelSpec) -> bool {
    fs::metadata(dir.join(spec.model_bin.name)).is_ok_and(|meta| meta.len() == spec.model_bin.size)
}

// ======================================================================
// ハッシュの検証
// ======================================================================

/// ファイルの SHA-256 を小文字16進で返す
///
/// # Arguments
/// * `path` - ハッシュするファイル
///
/// # Returns
/// * `io::Result<String>` - 64 桁の16進
///
/// # Errors
/// 読み取りに失敗した場合
pub fn sha256_hex_of_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// `model.bin` の SHA-256 が固定値と一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `io::Result<bool>` - 一致すれば `true`
///
/// # Errors
/// ファイルを読めない場合
pub fn model_bin_sha256_matches(dir: &Path, spec: &ModelSpec) -> io::Result<bool> {
    pinned_file_sha256_matches(dir, &spec.model_bin)
}

// ======================================================================
// 固定ファイルの検証
// ======================================================================

/// 固定ファイルのサイズが一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `file` - 期待するファイル
///
/// # Returns
/// * `bool` - ファイルがありサイズが一致すれば `true`
#[must_use]
pub fn pinned_file_size_matches(dir: &Path, file: &PinnedFile) -> bool {
    fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.len() == file.size)
}

/// 固定ファイルの SHA-256 が一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `file` - 期待するファイル
///
/// # Returns
/// * `io::Result<bool>` - 一致すれば `true`
///
/// # Errors
/// ファイルを読めない場合
pub fn pinned_file_sha256_matches(dir: &Path, file: &PinnedFile) -> io::Result<bool> {
    let actual = sha256_hex_of_file(&dir.join(file.name))?;
    Ok(actual == file.sha256)
}

/// `model.bin` 以外の固定ファイルがサイズ・ハッシュとも一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `bool` - すべて一致すれば `true`
#[must_use]
pub fn pinned_sidecars_match(dir: &Path, spec: &ModelSpec) -> bool {
    spec.sidecars.iter().all(|file| {
        pinned_file_size_matches(dir, file)
            && pinned_file_sha256_matches(dir, file).unwrap_or(false)
    })
}

/// 固定ファイルすべてのサイズと SHA-256 を照合する
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `Result<(), Error>` - すべて一致すれば `Ok`
///
/// # Errors
/// 不足・サイズ不一致・ハッシュ不一致のいずれか
pub fn verify_pinned_files(dir: &Path, spec: &ModelSpec) -> Result<(), crate::error::Error> {
    use crate::error::ModelError;

    for file in spec.pinned_files() {
        let actual = fs::metadata(dir.join(file.name))
            .map(|meta| meta.len())
            .ok();
        if actual != Some(file.size) {
            return Err(ModelError::SizeMismatch {
                name: file.name,
                expected: file.size,
                actual: actual.unwrap_or(0),
            }
            .into());
        }
        if !pinned_file_sha256_matches(dir, &file)? {
            return Err(ModelError::Integrity { name: file.name }.into());
        }
    }
    Ok(())
}
