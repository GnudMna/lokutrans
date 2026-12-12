//! Hugging Face から固定 revision の推論用ファイルを取得する
//!
//! 必要ファイルだけを落とし、宣言サイズ超過は書き込み前に打ち切る
//! 各ファイルはサイズと SHA-256 を `ModelSpec` のピンと照合する
//! ローカルの途中ファイルの扱いは `local`、上限付きコピーと取り消しは `transfer` に分ける

mod local;
mod transfer;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use lokutrans_updater::digest::to_hex;
use lokutrans_updater::net::agent_with_stall_timeout;
use sha2::Digest;
use thiserror::Error as ThisError;

use super::spec::{ModelSpec, PinnedFile, pinned_file_size_allowed};
use crate::error::{Error, ModelError};
use local::{PinnedLocal, inspect_pinned_file, open_dest_for_download, resume_offset};
use transfer::{
    CopyError, copy_and_hash_limited, is_cancel_requested, retry_backoff, sleep_cancellable,
};

pub(crate) use local::remaining_download_bytes;

// ======================================================================
// 定数
// ======================================================================

const HF_ENDPOINT: &str = "https://huggingface.co";
const HF_USER_AGENT: &str = "lokutrans";
/// 1 ファイルあたりの通信再試行回数
const FETCH_ATTEMPTS: u32 = 3;
/// UI へ進捗を流す最短間隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// DNS 解決の上限
const FETCH_RESOLVE_TIMEOUT: Duration = Duration::from_secs(15);
/// TCP / TLS 接続の上限
const FETCH_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// リクエスト送信の上限
const FETCH_SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// 応答ヘッダ待ちの上限
const FETCH_RECV_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// 本体受信の無通信上限 (進行中は読み取りごとに延長する)
const FETCH_STALL_TIMEOUT: Duration = Duration::from_mins(1);

// ======================================================================
// 型
// ======================================================================

/// 1 方向の取得進捗 (その方向の合計に対する書き込み済みバイト)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubFileProgress {
    /// いま対象のファイル名
    pub file_name: &'static str,
    /// この方向で確定したバイト (完了ファイル + 書き込み中)
    pub downloaded: u64,
    /// この方向のピン合計バイト
    pub total: u64,
}

/// 取得失敗の種類
#[derive(Debug, ThisError)]
enum DownloadError {
    /// 宣言サイズを超えたので部分ファイルを捨てる
    #[error("宣言サイズを超えました")]
    TooLarge,
    /// 完了後のハッシュ不一致。ファイルを捨てて取り直す
    #[error("{0}")]
    Integrity(String),
    /// 通信など。部分ファイルは残す
    #[error("{0}")]
    Transient(String),
    /// 通信のタイムアウト (種別付き)。部分ファイルは残す
    #[error("タイムアウト ({0})")]
    Timeout(String),
    /// ユーザーが取り消した。部分ファイルは残す
    #[error("取り消しました")]
    Cancelled,
}

/// 1 ファイル取得に渡す固定情報
struct HubFileJob<'a> {
    endpoint: &'a str,
    repo: &'a str,
    revision: &'a str,
    pinned: &'a PinnedFile,
    spec_total: u64,
    completed: u64,
    cancel: &'a AtomicBool,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// Hugging Face の tree API URL を返す
///
/// # Arguments
/// * `repo` - リポジトリ ID
/// * `revision` - git コミット SHA
///
/// # Returns
/// * `String` - `/api/models/{repo}/tree/{revision}`
#[cfg(test)]
#[must_use]
pub(crate) fn huggingface_tree_url(repo: &str, revision: &str) -> String {
    format!("{HF_ENDPOINT}/api/models/{repo}/tree/{revision}")
}

/// 固定 revision のファイル URL を返す
///
/// # Arguments
/// * `repo` - リポジトリ ID
/// * `revision` - git コミット SHA
/// * `filename` - リポジトリ内パス
///
/// # Returns
/// * `String` - `resolve/{revision}/{filename}`
#[cfg(test)]
#[must_use]
pub(crate) fn huggingface_file_url(repo: &str, revision: &str, filename: &str) -> String {
    file_url(HF_ENDPOINT, repo, revision, filename)
}

/// 取得対象外のパスか
///
/// `.` で始まるファイルと README は推論に不要なので落とす
///
/// # Arguments
/// * `path` - リポジトリ内パス
///
/// # Returns
/// * `bool` - スキップするなら `true`
#[must_use]
pub fn skip_hub_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with('.') || name.eq_ignore_ascii_case("README.md")
}

/// Hugging Face のファイル名として安全か
///
/// パス区切りと `..` を拒否し、スナップショット外への書き込みを防ぐ
///
/// # Arguments
/// * `name` - ファイル名
///
/// # Returns
/// * `bool` - 単一セグメントなら `true`
#[must_use]
pub fn is_safe_hub_filename(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\\')
}

/// 固定 revision の推論用ファイルを `snapshot` へ落とす
///
/// tree 全体は取らず、ピンしたファイルだけをサイズ上限付きで取得する
/// 完了済みファイルはスキップし、不足分は HTTP Range で続きから取る
/// 取り消し時は部分ファイルを残し、続きから再開できる
///
/// # Arguments
/// * `spec` - 取得する固定版
/// * `snapshot` - 展開先ディレクトリ
/// * `on_progress` - 書き込み進捗
/// * `cancel` - 取り消し印
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 通信・保存・サイズ不一致・ハッシュ不一致・取り消しのいずれか
pub fn download_snapshot(
    spec: &ModelSpec,
    snapshot: &Path,
    on_progress: &mut dyn FnMut(HubFileProgress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    download_snapshot_from(HF_ENDPOINT, spec, snapshot, on_progress, cancel)
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 取得元を指定して `download_snapshot` を行う
///
/// テストからローカル HTTP サーバへ向けて呼び出す
fn download_snapshot_from(
    endpoint: &str,
    spec: &ModelSpec,
    snapshot: &Path,
    on_progress: &mut dyn FnMut(HubFileProgress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let spec_total = spec.pinned_total_size();
    let mut completed = 0u64;
    for file in spec.pinned_files() {
        if is_cancel_requested(cancel) {
            return Err(Error::FetchCancelled);
        }
        if !pinned_file_size_allowed(file.size) {
            return Err(ModelError::PinSizeOutOfRange {
                name: file.name,
                size: file.size,
            }
            .into());
        }
        if !is_safe_hub_filename(file.name) {
            return Err(ModelError::UnsafeFileName { name: file.name }.into());
        }
        if skip_hub_path(file.name) {
            return Err(ModelError::SkippedPath { name: file.name }.into());
        }
        download_hub_file(
            &HubFileJob {
                endpoint,
                repo: spec.repo,
                revision: spec.revision,
                pinned: &file,
                spec_total,
                completed,
                cancel,
            },
            snapshot,
            on_progress,
        )?;
        completed = completed.saturating_add(file.size);
        on_progress(HubFileProgress {
            file_name: file.name,
            downloaded: completed,
            total: spec_total,
        });
    }
    Ok(())
}

/// 取得元・リポジトリ・revision からファイル URL を組み立てる
fn file_url(endpoint: &str, repo: &str, revision: &str, filename: &str) -> String {
    format!("{endpoint}/{repo}/resolve/{revision}/{filename}")
}

fn download_hub_file(
    job: &HubFileJob<'_>,
    snapshot: &Path,
    on_progress: &mut dyn FnMut(HubFileProgress),
) -> Result<(), Error> {
    let dest = snapshot.join(job.pinned.name);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(Error::from)?;
    }

    match inspect_pinned_file(&dest, job.pinned).map_err(ModelError::Transient)? {
        PinnedLocal::Complete => {
            log::info!("{} は取得済みのためスキップします", job.pinned.name);
            return Ok(());
        }
        PinnedLocal::Unusable => {
            crate::persist::remove_file_best_effort(&dest);
        }
        PinnedLocal::Absent | PinnedLocal::Partial { .. } => {}
    }

    let mut last_error: Option<DownloadError> = None;
    for attempt in 1..=FETCH_ATTEMPTS {
        if is_cancel_requested(job.cancel) {
            return Err(Error::FetchCancelled);
        }
        match download_hub_file_inner(job, &dest, on_progress) {
            Ok(()) => return Ok(()),
            Err(DownloadError::Cancelled) => return Err(Error::FetchCancelled),
            Err(DownloadError::TooLarge) => {
                crate::persist::remove_file_best_effort(&dest);
                return Err(ModelError::DownloadTooLarge {
                    name: job.pinned.name,
                }
                .into());
            }
            Err(DownloadError::Integrity(message)) => {
                crate::persist::remove_file_best_effort(&dest);
                if attempt == FETCH_ATTEMPTS {
                    return Err(ModelError::Integrity {
                        name: job.pinned.name,
                    }
                    .into());
                }
                last_error = Some(DownloadError::Integrity(message));
            }
            Err(error @ (DownloadError::Transient(_) | DownloadError::Timeout(_))) => {
                last_error = Some(error);
            }
        }
        if attempt < FETCH_ATTEMPTS {
            if let Some(error) = &last_error {
                log::warn!(
                    "{} の取得を再試行します ({attempt}/{FETCH_ATTEMPTS}): {error}",
                    job.pinned.name
                );
            }
            if sleep_cancellable(retry_backoff(attempt), job.cancel) {
                return Err(Error::FetchCancelled);
            }
        }
    }
    match last_error {
        Some(DownloadError::Timeout(kind)) => Err(ModelError::Timeout { kind }.into()),
        Some(error) => Err(ModelError::Transient(error.to_string()).into()),
        None => Err(ModelError::Transient(String::new()).into()),
    }
}

fn download_hub_file_inner(
    job: &HubFileJob<'_>,
    dest: &Path,
    on_progress: &mut dyn FnMut(HubFileProgress),
) -> Result<(), DownloadError> {
    if is_cancel_requested(job.cancel) {
        return Err(DownloadError::Cancelled);
    }
    let existing_len = fs::metadata(dest).ok().map_or(0, |meta| meta.len());
    let mut resume_from = resume_offset(existing_len, job.pinned.size);

    let url = file_url(job.endpoint, job.repo, job.revision, job.pinned.name);
    let mut response = match send_hub_request(&url, resume_from) {
        Ok(response) => response,
        // 部分ファイルが範囲外 (サーバ側の差し替えなど) のときは最初から取り直す
        Err(ureq::Error::StatusCode(416)) if resume_from > 0 => {
            log::info!(
                "{} の Range が範囲外 (HTTP 416) のため最初から取り直します",
                job.pinned.name
            );
            resume_from = 0;
            send_hub_request(&url, 0).map_err(map_ureq_error)?
        }
        Err(error) => return Err(map_ureq_error(error)),
    };
    if resume_from > 0 {
        let status = response.status().as_u16();
        if status != 206 {
            log::info!(
                "{} は Range に対応しないため最初から取り直します (HTTP {status})",
                job.pinned.name
            );
            resume_from = 0;
        } else if content_range_start(&response) != Some(resume_from) {
            // 要求と違う位置から返ると本文を継ぎ足せないので、Range なしで取り直す
            log::info!(
                "{} の Content-Range が要求位置と一致しないため最初から取り直します",
                job.pinned.name
            );
            resume_from = 0;
            response = send_hub_request(&url, 0).map_err(map_ureq_error)?;
        }
    }

    let (mut file, mut hasher) =
        open_dest_for_download(dest, resume_from).map_err(DownloadError::Transient)?;
    let remaining = job.pinned.size.saturating_sub(resume_from);
    let mut last_emit = Instant::now();
    on_progress(HubFileProgress {
        file_name: job.pinned.name,
        downloaded: job.completed.saturating_add(resume_from),
        total: job.spec_total,
    });
    let mut reader = response.body_mut().as_reader();
    let written = copy_and_hash_limited(
        &mut reader,
        &mut file,
        &mut hasher,
        remaining,
        |chunk| {
            let downloaded = job
                .completed
                .saturating_add(resume_from)
                .saturating_add(chunk);
            let now = Instant::now();
            if chunk == remaining || now.saturating_duration_since(last_emit) >= PROGRESS_INTERVAL {
                last_emit = now;
                on_progress(HubFileProgress {
                    file_name: job.pinned.name,
                    downloaded: downloaded.min(job.completed.saturating_add(job.pinned.size)),
                    total: job.spec_total,
                });
            }
        },
        job.cancel,
    )
    .map_err(classify_copy_error)?;
    file.flush()
        .map_err(|error| DownloadError::Transient(error.to_string()))?;
    drop(file);

    let total_written = resume_from.saturating_add(written);
    if total_written != job.pinned.size {
        return Err(DownloadError::Transient(format!(
            "{} のサイズが固定値 ({}) と一致しません (actual={total_written})",
            job.pinned.name, job.pinned.size
        )));
    }

    let actual = to_hex(&hasher.finalize());
    if actual != job.pinned.sha256 {
        return Err(DownloadError::Integrity(format!(
            "{} の SHA-256 が固定値と一致しません (expected={} actual={actual})",
            job.pinned.name, job.pinned.sha256
        )));
    }
    Ok(())
}

/// Hugging Face へ GET を送る
///
/// # Arguments
/// * `url` - 要求する URL
/// * `resume_from` - `0` なら Range なし、それ以外は `bytes={resume_from}-` を付ける
///
/// # Returns
/// * `Result<ureq::http::Response<ureq::Body>, ureq::Error>` - 応答。HTTP エラーは `ureq::Error::StatusCode`
fn send_hub_request(
    url: &str,
    resume_from: u64,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let mut request = hub_agent(url).get(url).header("User-Agent", HF_USER_AGENT);
    if resume_from > 0 {
        request = request.header("Range", &format!("bytes={resume_from}-"));
    }
    request.call()
}

/// 206 応答の `Content-Range` から開始位置を取り出す
///
/// # Arguments
/// * `response` - 検査する応答
///
/// # Returns
/// * `Option<u64>` - `bytes {start}-{end}/{total}` の `start`。無い・読めない場合は `None`
fn content_range_start(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    let value = response.headers().get("Content-Range")?.to_str().ok()?;
    let range = value.trim().strip_prefix("bytes")?.trim_start();
    range.split('-').next()?.trim().parse().ok()
}

fn classify_copy_error(error: CopyError) -> DownloadError {
    match error {
        CopyError::Cancelled => DownloadError::Cancelled,
        CopyError::TooLarge { .. } => DownloadError::TooLarge,
        CopyError::Io(error) => DownloadError::Transient(error.to_string()),
    }
}

/// Hugging Face 取得用の `Agent` を返す
///
/// 接続・応答ヘッダ待ち・無通信に上限を付ける。本体全体の上限は付けない (最大約 390 MB)
/// ureq の `timeout_recv_body` は本文全体の上限なので使わず、無通信は読み取りごとに測り直す
/// HTTPS の URL から始めた通信は、リダイレクト先も HTTPS に限る (HTTP への格下げを拒否)
/// HTTPS 以外はテストのローカルサーバだけ
///
/// # Arguments
/// * `url` - 要求する URL
///
/// # Returns
/// * `ureq::Agent` - URL の方式に応じた共有の `Agent`
fn hub_agent(url: &str) -> ureq::Agent {
    static HTTPS_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    static PLAIN_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let https_only = url.starts_with("https://");
    let cell = if https_only {
        &HTTPS_AGENT
    } else {
        &PLAIN_AGENT
    };
    cell.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .https_only(https_only)
            .timeout_resolve(Some(FETCH_RESOLVE_TIMEOUT))
            .timeout_connect(Some(FETCH_CONNECT_TIMEOUT))
            .timeout_send_request(Some(FETCH_SEND_TIMEOUT))
            .timeout_recv_response(Some(FETCH_RECV_RESPONSE_TIMEOUT))
            .user_agent(HF_USER_AGENT)
            .build();
        agent_with_stall_timeout(config, FETCH_STALL_TIMEOUT)
    })
    .clone()
}

fn map_ureq_error(error: ureq::Error) -> DownloadError {
    match error {
        ureq::Error::Timeout(kind) => DownloadError::Timeout(kind.to_string()),
        other => DownloadError::Transient(format!("{other}")),
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
