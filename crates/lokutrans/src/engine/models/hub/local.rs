//! ローカルにある取得途中のファイルの判定と再開
//!
//! ピンしたサイズ・SHA-256 と照らして完了 / 途中 / 使えないを決め、途中なら続きから書く

use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use sha2::{Digest, Sha256};

use super::super::spec::{ModelSpec, PinnedFile, sha256_hex_of_file};
use super::DownloadError;
use super::transfer::is_cancel_requested;

// ======================================================================
// 型
// ======================================================================

/// ローカルにあるピンファイルの状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PinnedLocal {
    /// ファイルが無い
    Absent,
    /// サイズと SHA-256 が一致する
    Complete,
    /// サイズが不足している (続きから取れる)
    Partial { len: u64 },
    /// サイズ超過またはハッシュ不一致
    Unusable,
}

// ======================================================================
// 関数
// ======================================================================

/// 書き込み先を開き、既存部分を含めたハッシュの途中状態を返す
///
/// `resume_from` が 0 なら空にして開き直す。それ以外は既存内容をハッシュしてから末尾へ追記する
/// ハッシュ中はチャンクの合間で取り消し印を見る
///
/// # Arguments
/// * `dest` - 書き込み先
/// * `resume_from` - 再開位置 (既存ファイルの長さ)
/// * `cancel` - 取り消し印
///
/// # Returns
/// * `Result<(fs::File, Sha256), DownloadError>` - 書き込み用ファイルとハッシュ
///
/// # Errors
/// ファイルを開けない、既存内容を読めない、または取り消し
pub(super) fn open_dest_for_download(
    dest: &Path,
    resume_from: u64,
    cancel: &AtomicBool,
) -> Result<(fs::File, Sha256), DownloadError> {
    if resume_from == 0 {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(dest)
            .map_err(|error| DownloadError::Transient(error.to_string()))?;
        return Ok((file, Sha256::new()));
    }

    let hasher = hash_existing_file(dest, cancel)?;
    let mut file = OpenOptions::new()
        .write(true)
        .open(dest)
        .map_err(|error| DownloadError::Transient(error.to_string()))?;
    file.seek(SeekFrom::End(0))
        .map_err(|error| DownloadError::Transient(error.to_string()))?;
    Ok((file, hasher))
}

/// 既存ファイル全体をハッシュに流し込む
fn hash_existing_file(path: &Path, cancel: &AtomicBool) -> Result<Sha256, DownloadError> {
    let mut file =
        fs::File::open(path).map_err(|error| DownloadError::Transient(error.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if is_cancel_requested(cancel) {
            return Err(DownloadError::Cancelled);
        }
        let n = file
            .read(&mut buffer)
            .map_err(|error| DownloadError::Transient(error.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher)
}

/// スナップショット上の未取得バイトを返す
///
/// 完了済みは 0、途中までは残り、無いか壊れていればピンサイズ全部
///
/// # Arguments
/// * `spec` - 固定版
/// * `snapshot` - 取得先ディレクトリ
///
/// # Returns
/// * `u64` - これから取るバイト
#[must_use]
pub(crate) fn remaining_download_bytes(spec: &ModelSpec, snapshot: &Path) -> u64 {
    spec.pinned_files()
        .map(
            |file| match inspect_pinned_file(&snapshot.join(file.name), &file) {
                Ok(PinnedLocal::Complete) => 0,
                Ok(PinnedLocal::Partial { len }) => file.size.saturating_sub(len),
                Ok(PinnedLocal::Absent | PinnedLocal::Unusable) | Err(_) => file.size,
            },
        )
        .sum()
}

/// ピンしたファイルのローカル状態を調べる
///
/// # Arguments
/// * `path` - ローカルのパス
/// * `pinned` - ピンしたサイズと SHA-256
///
/// # Returns
/// * `Result<PinnedLocal, String>` - 無い / 完了 / 途中 / 使えない
///
/// # Errors
/// サイズが一致したファイルのハッシュ計算に失敗した場合
pub(super) fn inspect_pinned_file(path: &Path, pinned: &PinnedFile) -> Result<PinnedLocal, String> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(PinnedLocal::Absent);
    };
    if !meta.is_file() {
        return Ok(PinnedLocal::Unusable);
    }
    let len = meta.len();
    match len.cmp(&pinned.size) {
        Ordering::Equal => {
            let actual = sha256_hex_of_file(path).map_err(|error| error.to_string())?;
            if actual == pinned.sha256 {
                Ok(PinnedLocal::Complete)
            } else {
                Ok(PinnedLocal::Unusable)
            }
        }
        Ordering::Less => Ok(PinnedLocal::Partial { len }),
        Ordering::Greater => Ok(PinnedLocal::Unusable),
    }
}

/// 続きから取るオフセットを決める
///
/// # Arguments
/// * `existing_len` - 既存ファイルのバイト数
/// * `expected` - ピンしたサイズ
///
/// # Returns
/// * `u64` - `0` は最初から、`expected` 未満は Range 開始位置
pub(super) fn resume_offset(existing_len: u64, expected: u64) -> u64 {
    if existing_len > 0 && existing_len < expected {
        existing_len
    } else {
        0
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::super::transfer::never_cancel;
    use super::*;
    use crate::models::TokenizerSpec;
    use crate::test_support::TempDir;

    /// 完了済みは残り 0、不足分だけ数えること
    #[test]
    fn remaining_download_bytes_skips_complete_and_counts_partial() {
        let dir_guard = TempDir::new("remaining-bytes");
        let dir = dir_guard.path().to_path_buf();
        let complete = PinnedFile {
            name: "model.bin",
            sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
            size: 7,
        };
        fs::write(dir.join(complete.name), b"weights").expect("write");
        let spec = ModelSpec {
            repo: "owner/name",
            revision: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            model_bin: complete,
            sidecars: &[
                PinnedFile {
                    name: "config.json",
                    sha256: "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
                    size: 2,
                },
                PinnedFile {
                    name: "source.spm",
                    sha256: "043a718774c572bd8a25adbeb1bfcd5c0256ae11cecf9f9c3f925d0e52beaf89",
                    size: 1,
                },
                PinnedFile {
                    name: "target.spm",
                    sha256: "e3b98a4da31a127d4bde6e43033f66ba274cab0eb7eb1c70ec41402bf6273dd8",
                    size: 1,
                },
                PinnedFile {
                    name: "shared_vocabulary.json",
                    sha256: "273e2549599ddf859b4c24385dfb4dcc23e8e66994c2c176b90c602f77a795c0",
                    size: 5,
                },
            ],
            tokenizer: TokenizerSpec::Auto,
        };
        assert_eq!(remaining_download_bytes(&spec, &dir), 2 + 1 + 1 + 5);
        fs::write(dir.join("config.json"), b"{}").expect("config");
        assert_eq!(remaining_download_bytes(&spec, &dir), 1 + 1 + 5);
    }

    /// 不足サイズだけ続きから取ること
    #[test]
    fn resume_offset_uses_partial_length() {
        assert_eq!(resume_offset(0, 100), 0);
        assert_eq!(resume_offset(40, 100), 40);
        assert_eq!(resume_offset(100, 100), 0);
        assert_eq!(resume_offset(120, 100), 0);
    }

    /// サイズとハッシュが一致するピンファイルを完了とみなすこと
    #[test]
    fn inspect_pinned_file_accepts_complete_hash() {
        let dir_guard = TempDir::new("pinned-complete");
        let dir = dir_guard.path().to_path_buf();
        let path = dir.join("model.bin");
        let payload = b"weights";
        fs::write(&path, payload).expect("write");
        let pinned = PinnedFile {
            name: "model.bin",
            sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
            size: payload.len() as u64,
        };
        assert_eq!(
            inspect_pinned_file(&path, &pinned).expect("inspect"),
            PinnedLocal::Complete
        );
    }

    /// 短いファイルは部分取得とみなすこと
    #[test]
    fn inspect_pinned_file_marks_short_file_partial() {
        let dir_guard = TempDir::new("pinned-partial");
        let dir = dir_guard.path().to_path_buf();
        let path = dir.join("model.bin");
        fs::write(&path, b"wei").expect("write");
        let pinned = PinnedFile {
            name: "model.bin",
            sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
            size: 7,
        };
        assert_eq!(
            inspect_pinned_file(&path, &pinned).expect("inspect"),
            PinnedLocal::Partial { len: 3 }
        );
    }

    /// 同じサイズでもハッシュ違い、サイズ超過、ディレクトリは使えないとみなすこと
    #[test]
    fn inspect_pinned_file_marks_unusable_and_absent() {
        let dir = TempDir::new("pinned-unusable");
        let pinned = PinnedFile {
            name: "model.bin",
            sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
            size: 7,
        };
        let path = dir.join("model.bin");

        // 無い
        assert_eq!(
            inspect_pinned_file(&path, &pinned).expect("inspect"),
            PinnedLocal::Absent
        );

        // 同じ長さで内容が違う
        fs::write(&path, b"WEIGHTS").expect("write");
        assert_eq!(
            inspect_pinned_file(&path, &pinned).expect("inspect"),
            PinnedLocal::Unusable
        );

        // ピンより長い
        fs::write(&path, b"weights+extra").expect("write");
        assert_eq!(
            inspect_pinned_file(&path, &pinned).expect("inspect"),
            PinnedLocal::Unusable
        );

        // 同名のディレクトリ
        let as_dir = dir.join("dir.bin");
        fs::create_dir_all(&as_dir).expect("dir");
        assert_eq!(
            inspect_pinned_file(&as_dir, &pinned).expect("inspect"),
            PinnedLocal::Unusable
        );
    }

    /// 再開位置 0 では既存内容を捨てて空から書くこと
    #[test]
    fn open_dest_for_download_truncates_when_starting_over() {
        let dir = TempDir::new("open-dest-fresh");
        let path = dir.join("model.bin");
        fs::write(&path, b"stale").expect("stale");

        let (mut file, hasher) = open_dest_for_download(&path, 0, never_cancel()).expect("open");
        std::io::Write::write_all(&mut file, b"new").expect("write");
        drop(file);

        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(
            hasher.finalize().as_slice(),
            Sha256::new().finalize().as_slice()
        );
    }

    /// 続きから書くときは既存分を含めたハッシュで末尾へ追記すること
    #[test]
    fn open_dest_for_download_appends_and_hashes_existing() {
        let dir = TempDir::new("open-dest-resume");
        let path = dir.join("model.bin");
        fs::write(&path, b"wei").expect("partial");

        let (mut file, mut hasher) =
            open_dest_for_download(&path, 3, never_cancel()).expect("open");
        std::io::Write::write_all(&mut file, b"ghts").expect("write");
        hasher.update(b"ghts");
        drop(file);

        assert_eq!(fs::read(&path).expect("read"), b"weights");
        assert_eq!(
            hasher.finalize().as_slice(),
            Sha256::digest(b"weights").as_slice()
        );
    }

    /// 再開対象のファイルが無ければエラーにすること
    #[test]
    fn open_dest_for_download_fails_when_resume_source_missing() {
        let dir = TempDir::new("open-dest-missing");
        assert!(open_dest_for_download(&dir.join("missing.bin"), 10, never_cancel()).is_err());
    }

    /// 取り消し済みなら既存内容のハッシュを打ち切り、部分ファイルを残すこと
    #[test]
    fn open_dest_for_download_stops_hashing_when_cancelled() {
        let dir = TempDir::new("open-dest-cancel");
        let path = dir.join("model.bin");
        fs::write(&path, b"wei").expect("partial");

        let cancel = AtomicBool::new(true);
        assert!(matches!(
            open_dest_for_download(&path, 3, &cancel),
            Err(DownloadError::Cancelled)
        ));
        assert_eq!(fs::read(&path).expect("read"), b"wei");
    }
}
