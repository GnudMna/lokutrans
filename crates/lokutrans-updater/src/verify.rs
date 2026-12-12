use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::digest::{self, CopyLimitedError, to_hex};
use super::error::UpdateError;
use super::http::update_agent;
use crate::net::is_io_timeout;

// ======================================================================
// 定数
// ======================================================================

/// SHA-256 ダイジェストの16進文字列長
const SHA256_HEX_LEN: usize = 64;
/// 更新アセットダウンロードの絶対サイズ上限 (512 MiB)
pub(crate) const MAX_UPDATE_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

// ======================================================================
// 公開関数
// ======================================================================

/// アセットの完全性文字列を正規化した SHA-256 16進へ変換する
///
/// GitHub の `digest` の形式 (`sha256:<hex>`) だけを受け付ける
///
/// # Arguments
/// * `raw` - `digest` フィールドの生文字列
///
/// # Returns
/// * `Result<String, UpdateError>` - 小文字16進 64 桁
///
/// # Errors
/// digest が空、または `sha256:` に 64 桁の16進が続く形でない場合
pub(crate) fn parse_asset_digest(raw: &str) -> Result<String, UpdateError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UpdateError::DigestEmpty);
    }

    trimmed
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == SHA256_HEX_LEN && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| UpdateError::DigestInvalid {
            raw: trimmed.to_string(),
        })
}

/// アセットの宣言サイズがダウンロード可能な範囲か検証する
///
/// # Arguments
/// * `expected_size` - GitHub API の宣言サイズ
///
/// # Errors
/// サイズが 0、または絶対上限を超える場合
pub(crate) fn validate_declared_download_size(expected_size: u64) -> Result<(), UpdateError> {
    if expected_size == 0 {
        return Err(UpdateError::SizeZero);
    }
    if expected_size > MAX_UPDATE_DOWNLOAD_BYTES {
        log::warn!(
            "更新アセットサイズが絶対上限を超過: size={expected_size} max={MAX_UPDATE_DOWNLOAD_BYTES}"
        );
        return Err(UpdateError::SizeExceedsMax {
            max: MAX_UPDATE_DOWNLOAD_BYTES,
        });
    }
    Ok(())
}

/// URL からダウンロードし、サイズと SHA-256 を検証する
///
/// # Arguments
/// * `url` - ダウンロード URL
/// * `dest` - 保存先
/// * `expected_size` - 宣言サイズ (バイト)
/// * `expected_sha256` - 期待する SHA-256 (小文字16進)
/// * `on_progress` - 受信済みバイト数の通知先
///
/// # Errors
/// 通信・保存・サイズ・ハッシュのいずれかが失敗した場合
pub(crate) fn download_and_verify(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), UpdateError> {
    let result = download_and_verify_inner(url, dest, expected_size, expected_sha256, on_progress);
    if result.is_err() {
        crate::paths::remove_file_best_effort(dest);
    }
    result
}

// ======================================================================
// 内部関数
// ======================================================================

fn download_and_verify_inner(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), UpdateError> {
    validate_declared_download_size(expected_size)?;

    let mut response = update_agent(url).get(url).call().map_err(|err| {
        log::warn!("更新ダウンロード HTTP 失敗: {err}");
        match err {
            ureq::Error::StatusCode(status) => UpdateError::DownloadHttp { status },
            ureq::Error::Timeout(_) => UpdateError::Timeout,
            _ => UpdateError::DownloadFailed,
        }
    })?;

    let mut reader = response.body_mut().as_reader();
    let mut file = File::create(dest).map_err(|err| {
        log::warn!("更新ファイルの作成に失敗: {err}");
        UpdateError::SaveFailed
    })?;

    let mut hasher = Sha256::new();
    let written = copy_and_hash_limited(
        &mut reader,
        &mut file,
        &mut hasher,
        expected_size,
        on_progress,
    )?;
    file.flush().map_err(|err| {
        log::warn!("更新ファイルの flush に失敗: {err}");
        UpdateError::SaveFailed
    })?;
    drop(file);

    if written != expected_size {
        log::warn!("更新ファイルサイズ不一致: expected={expected_size} actual={written}");
        return Err(UpdateError::SizeMismatch {
            expected: expected_size,
            actual: written,
        });
    }

    let actual_sha256 = to_hex(&hasher.finalize());
    if actual_sha256 != expected_sha256 {
        log::warn!(
            "更新ファイル SHA-256 不一致: expected={expected_sha256} actual={actual_sha256}"
        );
        return Err(UpdateError::IntegrityFailed);
    }

    Ok(())
}

/// サイズ上限付きで読み取りながらハッシュする
///
/// 書き込むたびに、それまでに書き込んだバイト数を `on_progress` へ渡す
///
/// # Errors
/// 読み取り・書き込み失敗、またはサイズ上限超過
fn copy_and_hash_limited<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    hasher: &mut Sha256,
    cap: u64,
    on_progress: &mut dyn FnMut(u64),
) -> Result<u64, UpdateError> {
    digest::copy_and_hash_limited(reader, writer, hasher, cap, on_progress, || false).map_err(
        |err| match err {
            CopyLimitedError::Read(err) => {
                log::warn!("更新ファイルの読み取りに失敗: {err}");
                if is_io_timeout(&err) {
                    UpdateError::Timeout
                } else {
                    UpdateError::DownloadFailed
                }
            }
            CopyLimitedError::Write(err) => {
                log::warn!("更新ファイルの書き込みに失敗: {err}");
                UpdateError::SaveFailed
            }
            CopyLimitedError::TooLarge {
                written,
                chunk,
                cap,
            } => {
                log::warn!(
                    "更新ダウンロードをサイズ上限で打ち切り: written={written} chunk={chunk} cap={cap}"
                );
                UpdateError::SizeMismatchTruncated { expected: cap }
            }
            // 中断の判定は常に偽
            CopyLimitedError::Cancelled => UpdateError::DownloadFailed,
        },
    )
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use super::*;
    use crate::mock::MockReleaseServer;
    use crate::test_support::TempDir;
    use crate::{RELEASE_OWNER, RELEASE_REPO};

    const TAG: &str = "v9.9.9";
    const ASSET: &str = "payload.bin";

    /// モックサーバへアセットを載せ、ダウンロード URL を返す
    fn publish(server: &MockReleaseServer, body: &[u8]) -> String {
        server.set_asset(TAG, ASSET, body.to_vec());
        format!(
            "{}/{RELEASE_OWNER}/{RELEASE_REPO}/releases/download/{TAG}/{ASSET}",
            server.base_url()
        )
    }

    fn sha256_hex(body: &[u8]) -> String {
        to_hex(&Sha256::digest(body))
    }

    /// GitHub 形式の `sha256:` 付き digest を正規化できるようにすること
    #[test]
    fn parse_asset_digest_accepts_github_prefix() {
        let hex = "a".repeat(SHA256_HEX_LEN);
        let parsed = parse_asset_digest(&format!("sha256:{hex}")).expect("digest");
        assert_eq!(parsed, hex);

        // 前後の空白は無視する
        let padded = parse_asset_digest(&format!("  sha256:{hex}  ")).expect("padded");
        assert_eq!(padded, hex);
    }

    /// 大文字の16進を小文字へ正規化できるようにすること
    #[test]
    fn parse_asset_digest_normalizes_hex_case() {
        let upper = "B".repeat(SHA256_HEX_LEN);
        let parsed = parse_asset_digest(&format!("sha256:{upper}")).expect("digest");
        assert_eq!(parsed, "b".repeat(SHA256_HEX_LEN));
    }

    /// 不正な digest は種類ごとのエラーで拒否すること
    #[test]
    fn parse_asset_digest_rejects_invalid() {
        assert_eq!(parse_asset_digest(""), Err(UpdateError::DigestEmpty));
        assert_eq!(parse_asset_digest("   "), Err(UpdateError::DigestEmpty));
        assert_eq!(
            parse_asset_digest("sha256:abcd"),
            Err(UpdateError::DigestInvalid {
                raw: "sha256:abcd".to_owned(),
            })
        );
        let not_hex = format!("sha256:{}", "g".repeat(SHA256_HEX_LEN));
        assert_eq!(
            parse_asset_digest(&not_hex),
            Err(UpdateError::DigestInvalid { raw: not_hex })
        );

        // 接頭辞なし・大文字の接頭辞・別アルゴリズム・途中の空白は受け付けない
        let hex = "a".repeat(SHA256_HEX_LEN);
        for raw in [
            hex.clone(),
            format!("SHA256:{hex}"),
            format!("sha512:{hex}"),
            format!("sha256: {hex}"),
        ] {
            assert_eq!(
                parse_asset_digest(&raw),
                Err(UpdateError::DigestInvalid { raw: raw.clone() })
            );
        }
    }

    /// 宣言サイズ 0 と絶対上限超過を拒否すること
    #[test]
    fn validate_declared_download_size_rejects_zero_and_over_max() {
        assert_eq!(
            validate_declared_download_size(0),
            Err(UpdateError::SizeZero)
        );
        assert!(validate_declared_download_size(1).is_ok());
        assert!(validate_declared_download_size(MAX_UPDATE_DOWNLOAD_BYTES).is_ok());
        assert_eq!(
            validate_declared_download_size(MAX_UPDATE_DOWNLOAD_BYTES + 1),
            Err(UpdateError::SizeExceedsMax {
                max: MAX_UPDATE_DOWNLOAD_BYTES,
            })
        );
    }

    /// 上限ちょうどの入力はコピーし、受信済みのバイト数を知らせること
    #[test]
    fn copy_and_hash_limited_accepts_exact_cap() {
        let payload = b"exact-cap-payload";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let mut reported = Vec::new();
        let written = copy_and_hash_limited(
            &mut reader,
            &mut out,
            &mut hasher,
            payload.len() as u64,
            &mut |received| reported.push(received),
        )
        .expect("copy");
        assert_eq!(written, payload.len() as u64);
        // 書き込んだ分を累計で知らせる
        assert_eq!(reported, [payload.len() as u64]);
        assert_eq!(out, payload);
        assert_eq!(to_hex(&hasher.finalize()), sha256_hex(payload));
    }

    /// 上限を超える応答は書き込み前に打ち切るようにすること
    #[test]
    fn copy_and_hash_limited_aborts_before_writing_overflow() {
        let payload = b"0123456789";
        let mut reader = Cursor::new(payload.as_slice());
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let err = copy_and_hash_limited(&mut reader, &mut out, &mut hasher, 4, &mut |_| {})
            .expect_err("cap");
        assert_eq!(err, UpdateError::SizeMismatchTruncated { expected: 4 });
        assert_eq!(out.len(), 0);
    }

    /// 複数チャンクでも累積が上限を超えた時点で打ち切るようにすること
    #[test]
    fn copy_and_hash_limited_aborts_after_partial_write() {
        struct Chunked<'a> {
            data: &'a [u8],
            pos: usize,
            chunk: usize,
        }

        impl Read for Chunked<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos >= self.data.len() {
                    return Ok(0);
                }
                let remain = self.data.len() - self.pos;
                let n = remain.min(self.chunk).min(buf.len());
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let payload = b"abcdefgh";
        let mut reader = Chunked {
            data: payload,
            pos: 0,
            chunk: 3,
        };
        let mut out = Vec::new();
        let mut hasher = Sha256::new();

        let err = copy_and_hash_limited(&mut reader, &mut out, &mut hasher, 6, &mut |_| {})
            .expect_err("cap");
        assert_eq!(err, UpdateError::SizeMismatchTruncated { expected: 6 });
        assert_eq!(out, b"abcdef");
    }

    /// 読み取り失敗はタイムアウトとそれ以外に振り分けること
    #[test]
    fn copy_and_hash_limited_maps_read_errors() {
        struct Failing(std::io::ErrorKind);

        impl Read for Failing {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from(self.0))
            }
        }

        let mut out = Vec::new();
        let mut hasher = Sha256::new();
        let timeout = copy_and_hash_limited(
            &mut Failing(std::io::ErrorKind::TimedOut),
            &mut out,
            &mut hasher,
            10,
            &mut |_| {},
        );
        assert_eq!(timeout, Err(UpdateError::Timeout));

        let reset = copy_and_hash_limited(
            &mut Failing(std::io::ErrorKind::ConnectionReset),
            &mut out,
            &mut hasher,
            10,
            &mut |_| {},
        );
        assert_eq!(reset, Err(UpdateError::DownloadFailed));
    }

    /// サイズとハッシュが一致すれば保存先に内容を残すこと
    #[test]
    fn download_and_verify_saves_matching_asset() {
        let server = MockReleaseServer::start();
        let body = b"lokutrans-integrity";
        let url = publish(&server, body);
        let dir = TempDir::new("verify-download-ok");
        let dest = dir.join(ASSET);

        download_and_verify(
            &url,
            &dest,
            body.len() as u64,
            &sha256_hex(body),
            &mut |_| {},
        )
        .expect("download");
        assert_eq!(fs::read(&dest).expect("read"), body);
    }

    /// 応答が宣言サイズより短ければサイズ不一致で保存先を消すこと
    #[test]
    fn download_and_verify_rejects_short_body() {
        let server = MockReleaseServer::start();
        let body = b"abc";
        let url = publish(&server, body);
        let dir = TempDir::new("verify-download-short");
        let dest = dir.join(ASSET);

        let result = download_and_verify(&url, &dest, 10, &sha256_hex(body), &mut |_| {});
        assert_eq!(
            result,
            Err(UpdateError::SizeMismatch {
                expected: 10,
                actual: 3,
            })
        );
        assert!(!dest.exists());
    }

    /// 応答が宣言サイズを超えれば途中で打ち切り保存先を消すこと
    #[test]
    fn download_and_verify_rejects_long_body() {
        let server = MockReleaseServer::start();
        let body = b"0123456789";
        let url = publish(&server, body);
        let dir = TempDir::new("verify-download-long");
        let dest = dir.join(ASSET);

        let result = download_and_verify(&url, &dest, 4, &sha256_hex(body), &mut |_| {});
        assert_eq!(
            result,
            Err(UpdateError::SizeMismatchTruncated { expected: 4 })
        );
        assert!(!dest.exists());
    }

    /// SHA-256 が一致しなければ完全性エラーで保存先を消すこと
    #[test]
    fn download_and_verify_rejects_hash_mismatch() {
        let server = MockReleaseServer::start();
        let body = b"abc";
        let url = publish(&server, body);
        let dir = TempDir::new("verify-download-hash");
        let dest = dir.join(ASSET);

        let wrong = "0".repeat(SHA256_HEX_LEN);
        let result = download_and_verify(&url, &dest, 3, &wrong, &mut |_| {});
        assert_eq!(result, Err(UpdateError::IntegrityFailed));
        assert!(!dest.exists());
    }

    /// 宣言サイズが不正なら通信せずに拒否すること
    #[test]
    fn download_and_verify_rejects_zero_declared_size() {
        let dir = TempDir::new("verify-download-zero");
        let dest = dir.join(ASSET);

        // 接続先が無くてもサイズ検証で先に止まる
        let result = download_and_verify("http://127.0.0.1:9/none", &dest, 0, "", &mut |_| {});
        assert_eq!(result, Err(UpdateError::SizeZero));
    }

    /// 載っていないアセットは HTTP ステータス付きのエラーにすること
    #[test]
    fn download_and_verify_maps_http_status() {
        let server = MockReleaseServer::start();
        let dir = TempDir::new("verify-download-status");
        let dest = dir.join(ASSET);

        let missing = format!(
            "{}/{RELEASE_OWNER}/{RELEASE_REPO}/releases/download/{TAG}/missing.bin",
            server.base_url()
        );
        assert_eq!(
            download_and_verify(&missing, &dest, 6, &sha256_hex(b"secret"), &mut |_| {}),
            Err(UpdateError::DownloadHttp { status: 404 })
        );
        assert!(!dest.exists());
    }
}
