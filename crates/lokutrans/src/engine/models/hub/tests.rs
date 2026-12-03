//! `hub` のテスト

use serde::Deserialize;

use super::super::spec::{
    EN_JA_REPO, EN_JA_REVISION, JA_EN_REPO, JA_EN_REVISION, MAX_MODEL_FILE_BYTES, ModelFamily,
    PinnedFile, TokenizerSpec,
};
use super::*;

#[derive(Debug, Deserialize)]
struct HubTreeEntry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
}

/// tree / resolve URL が repo と revision を含むこと
#[test]
fn huggingface_urls_include_pinned_revision() {
    assert_eq!(
        huggingface_tree_url(EN_JA_REPO, EN_JA_REVISION),
        format!("https://huggingface.co/api/models/{EN_JA_REPO}/tree/{EN_JA_REVISION}")
    );
    assert_eq!(
        huggingface_file_url(JA_EN_REPO, JA_EN_REVISION, "model.bin"),
        format!("https://huggingface.co/{JA_EN_REPO}/resolve/{JA_EN_REVISION}/model.bin")
    );
}

/// ドットファイルと README をスキップすること
#[test]
fn skip_hub_path_drops_git_and_readme() {
    assert!(skip_hub_path(".gitattributes"));
    assert!(skip_hub_path("README.md"));
    assert!(skip_hub_path("docs/README.MD"));
    assert!(!skip_hub_path("model.bin"));
    assert!(!skip_hub_path("config.json"));
}

/// パス区切りと `..` をファイル名として拒否すること
#[test]
fn is_safe_hub_filename_rejects_path_escape() {
    assert!(is_safe_hub_filename("model.bin"));
    assert!(is_safe_hub_filename("config.json"));
    assert!(!is_safe_hub_filename(""));
    assert!(!is_safe_hub_filename("."));
    assert!(!is_safe_hub_filename(".."));
    assert!(!is_safe_hub_filename("../model.bin"));
    assert!(!is_safe_hub_filename("dir/model.bin"));
    assert!(!is_safe_hub_filename("dir\\model.bin"));
}

/// tree JSON のファイルエントリを読むこと
#[test]
fn hub_tree_deserializes_files() {
    let json = r#"[{"type":"file","oid":"abc","size":1,"path":"model.bin"},{"type":"directory","oid":"d","size":0,"path":"unused"}]"#;
    let entries: Vec<HubTreeEntry> = serde_json::from_str(json).expect("json");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, "file");
    assert_eq!(entries[0].path, "model.bin");
    assert_eq!(entries[1].kind, "directory");
}

/// 固定版の各ファイルサイズが絶対上限以内であること
#[test]
fn pinned_model_files_fit_absolute_cap() {
    for direction in [
        crate::detect::TranslationDirection::EnJa,
        crate::detect::TranslationDirection::JaEn,
    ] {
        for file in super::super::spec::spec(ModelFamily::FuguMt, direction).pinned_files() {
            assert!(
                file.size <= MAX_MODEL_FILE_BYTES,
                "{} exceeds max",
                file.name
            );
        }
    }
}

/// コピーの失敗を取り消し・サイズ超過・一時的な失敗に振り分けること
#[test]
fn classify_copy_error_maps_cancel_and_size_cap() {
    assert!(matches!(
        classify_copy_error(CopyError::Cancelled),
        DownloadError::Cancelled
    ));
    assert!(matches!(
        classify_copy_error(CopyError::TooLarge {
            written: 0,
            chunk: 8,
            cap: 4,
        }),
        DownloadError::TooLarge
    ));
    assert!(matches!(
        classify_copy_error(CopyError::Io(std::io::Error::other("connection reset"))),
        DownloadError::Transient(_)
    ));
}

/// Hugging Face 取得に接続と応答ヘッダ待ちの上限があり、本文全体の上限は付かないこと
///
/// 無通信の上限は転送路で測るので、本文全体の上限があると遅い回線で取り切れない
#[test]
fn hub_agent_limits_connect_but_not_whole_body() {
    let timeouts = hub_agent(HF_ENDPOINT).config().timeouts();
    assert_eq!(timeouts.resolve, Some(FETCH_RESOLVE_TIMEOUT));
    assert_eq!(timeouts.connect, Some(FETCH_CONNECT_TIMEOUT));
    assert_eq!(timeouts.send_request, Some(FETCH_SEND_TIMEOUT));
    assert!(timeouts.recv_body.is_none());
    assert_eq!(timeouts.recv_response, Some(FETCH_RECV_RESPONSE_TIMEOUT));
    assert!(timeouts.global.is_none());
}

/// HTTPS の URL では HTTPS 限定の `Agent` を使い、ローカル HTTP では使わないこと
#[test]
fn hub_agent_is_https_only_for_https_urls() {
    assert!(hub_agent(HF_ENDPOINT).config().https_only());
    assert!(!hub_agent("http://127.0.0.1:1").config().https_only());
}

// ------------------------------------------------------------------
// ローカル HTTP での取得
// ------------------------------------------------------------------

use std::collections::HashMap;
use std::io::Read;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::test_support::TempDir;

const TEST_REPO: &str = "owner/model";
const TEST_REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

/// モックが受けた 1 リクエスト
#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenRequest {
    path: String,
    range_from: Option<u64>,
}

#[derive(Default)]
struct HubRoutes {
    files: HashMap<String, Vec<u8>>,
    honor_range: bool,
    /// Range 付きの要求に 416 を返す
    range_unsatisfiable: bool,
    /// 206 の `Content-Range` 開始位置を要求とずらす
    shift_content_range: bool,
    failures_left: usize,
    seen: Vec<SeenRequest>,
}

/// Hugging Face の resolve パスを返すローカル HTTP サーバ
///
/// `Range` 対応の有無と、先頭 N 回の 503 を切り替えられる
struct HubServer {
    base_url: String,
    routes: Arc<Mutex<HubRoutes>>,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl HubServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("addr").port();
        let routes = Arc::new(Mutex::new(HubRoutes {
            honor_range: true,
            ..HubRoutes::default()
        }));
        let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let routes_thread = Arc::clone(&routes);
        let shutdown_thread = Arc::clone(&shutdown);
        let join = thread::spawn(move || {
            while !shutdown_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = serve(&mut stream, &routes_thread);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            routes,
            shutdown,
            join: Some(join),
        }
    }

    fn routes(&self) -> std::sync::MutexGuard<'_, HubRoutes> {
        self.routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn put(&self, name: &str, body: &[u8]) {
        self.routes().files.insert(name.to_owned(), body.to_vec());
    }

    fn seen(&self) -> Vec<SeenRequest> {
        self.routes().seen.clone()
    }
}

impl Drop for HubServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Ok(stream) = TcpStream::connect(self.base_url.trim_start_matches("http://")) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn serve(stream: &mut TcpStream, routes: &Mutex<HubRoutes>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let request = String::from_utf8_lossy(&buffer).into_owned();
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_owned();
    let range_from = request.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.trim().eq_ignore_ascii_case("range") {
            return None;
        }
        value
            .trim()
            .strip_prefix("bytes=")?
            .trim_end_matches('-')
            .parse::<u64>()
            .ok()
    });

    let response = {
        let mut guard = routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.seen.push(SeenRequest {
            path: path.clone(),
            range_from,
        });
        let name = path.rsplit('/').next().unwrap_or_default();
        if guard.failures_left > 0 {
            guard.failures_left -= 1;
            http_response("503 Service Unavailable", &[], b"busy")
        } else if let Some(body) = guard.files.get(name) {
            match range_from {
                Some(_) if guard.range_unsatisfiable => http_response(
                    "416 Range Not Satisfiable",
                    &[&format!("Content-Range: bytes */{}", body.len())],
                    b"",
                ),
                Some(from) if guard.honor_range => {
                    let from = usize::try_from(from).unwrap_or(usize::MAX).min(body.len());
                    let reported = if guard.shift_content_range {
                        from.saturating_sub(1)
                    } else {
                        from
                    };
                    let content_range = format!(
                        "Content-Range: bytes {reported}-{}/{}",
                        body.len() - 1,
                        body.len()
                    );
                    http_response("206 Partial Content", &[&content_range], &body[from..])
                }
                _ => http_response("200 OK", &[], body),
            }
        } else {
            http_response("404 Not Found", &[], b"missing")
        }
    };
    std::io::Write::write_all(stream, &response)?;
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}

fn http_response(status: &str, extra: &[&str], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for line in extra {
        head.push_str(line);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

/// テスト用にピン情報を作る (名前と SHA-256 はリークして `'static` にする)
fn pinned(name: &str, body: &[u8]) -> PinnedFile {
    PinnedFile {
        name: Box::leak(name.to_owned().into_boxed_str()),
        sha256: Box::leak(to_hex(&sha2::Sha256::digest(body)).into_boxed_str()),
        size: body.len() as u64,
    }
}

fn job<'a>(server: &'a HubServer, file: &'a PinnedFile, cancel: &'a AtomicBool) -> HubFileJob<'a> {
    HubFileJob {
        endpoint: &server.base_url,
        repo: TEST_REPO,
        revision: TEST_REVISION,
        pinned: file,
        spec_total: file.size,
        completed: 0,
        cancel,
    }
}

/// 位置ごとに異なるバイトでテスト用の本体を作る
fn payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect()
}

/// ローカルに無いファイルを取得し、最終進捗をピンのサイズで終えること
#[test]
fn download_hub_file_fetches_missing_file() {
    let server = HubServer::start();
    let body = payload(4096);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-fetch");
    let cancel = AtomicBool::new(false);

    let mut progress = Vec::new();
    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |p| {
        progress.push(p);
    })
    .expect("download");

    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    // resolve パスへ Range なしで 1 回だけ取りに行く
    assert_eq!(
        server.seen(),
        vec![SeenRequest {
            path: format!("/{TEST_REPO}/resolve/{TEST_REVISION}/model.bin"),
            range_from: None,
        }]
    );
    assert_eq!(progress.first().map(|p| p.downloaded), Some(0));
    assert_eq!(progress.last().map(|p| p.downloaded), Some(file.size));
    assert!(
        progress
            .windows(2)
            .all(|w| w[0].downloaded <= w[1].downloaded)
    );
}

/// 途中までのファイルは Range で続きだけを取ること
#[test]
fn download_hub_file_resumes_partial_file_with_range() {
    let server = HubServer::start();
    let body = payload(1000);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-resume");
    fs::write(dir.join("model.bin"), &body[..400]).expect("partial");
    let cancel = AtomicBool::new(false);

    let mut first = None;
    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |p| {
        first.get_or_insert(p.downloaded);
    })
    .expect("resume");

    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    assert_eq!(server.seen()[0].range_from, Some(400));
    // 再開時の最初の進捗は既存分から始まる
    assert_eq!(first, Some(400));
}

/// Range に応じないサーバでは最初から取り直すこと
#[test]
fn download_hub_file_restarts_when_range_is_ignored() {
    let server = HubServer::start();
    server.routes().honor_range = false;
    let body = payload(1000);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-no-range");
    fs::write(dir.join("model.bin"), &body[..400]).expect("partial");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("restart");

    // 先頭から書き直しているので重複なく一致する
    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    assert_eq!(server.seen().len(), 1);
}

/// Range が 416 になったら部分ファイルを捨てて最初から取り直すこと
#[test]
fn download_hub_file_restarts_on_range_not_satisfiable() {
    let server = HubServer::start();
    server.routes().range_unsatisfiable = true;
    let body = payload(1000);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-416");
    fs::write(dir.join("model.bin"), &body[..400]).expect("partial");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("restart");

    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    // Range 付き (416) の後に Range なしで 1 回取り直す
    let ranges: Vec<_> = server.seen().iter().map(|r| r.range_from).collect();
    assert_eq!(ranges, vec![Some(400), None]);
}

/// Content-Range の開始位置が要求と違えば最初から取り直すこと
#[test]
fn download_hub_file_restarts_on_mismatched_content_range() {
    let server = HubServer::start();
    server.routes().shift_content_range = true;
    let body = payload(1000);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-content-range");
    fs::write(dir.join("model.bin"), &body[..400]).expect("partial");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("restart");

    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    let ranges: Vec<_> = server.seen().iter().map(|r| r.range_from).collect();
    assert_eq!(ranges, vec![Some(400), None]);
}

/// 取得済みのファイルは通信せずにスキップすること
#[test]
fn download_hub_file_skips_complete_file() {
    let server = HubServer::start();
    let body = payload(64);
    let file = pinned("config.json", &body);
    let dir = TempDir::new("hub-complete");
    fs::write(dir.join("config.json"), &body).expect("complete");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("skip");
    assert_eq!(server.seen(), []);
}

/// ピンより大きいローカルファイルは捨てて取り直すこと
#[test]
fn download_hub_file_replaces_oversized_local_file() {
    let server = HubServer::start();
    let body = payload(100);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-oversized");
    fs::write(dir.join("model.bin"), payload(300)).expect("oversized");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("refetch");
    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    assert_eq!(server.seen()[0].range_from, None);
}

/// 一時的な失敗は再試行して取得を続けること
#[test]
fn download_hub_file_retries_transient_failure() {
    let server = HubServer::start();
    server.routes().failures_left = 1;
    let body = payload(128);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-retry");
    let cancel = AtomicBool::new(false);

    download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {}).expect("retry");
    assert_eq!(fs::read(dir.join("model.bin")).expect("read"), body);
    assert_eq!(server.seen().len(), 2);
}

/// ハッシュ不一致が続けば部分ファイルを残さず完全性エラーにすること
#[test]
fn download_hub_file_reports_integrity_after_retries() {
    let server = HubServer::start();
    let body = payload(128);
    server.put("model.bin", &body);
    let mut file = pinned("model.bin", &body);
    file.sha256 = Box::leak("0".repeat(64).into_boxed_str());
    let dir = TempDir::new("hub-integrity");
    let cancel = AtomicBool::new(false);

    let error = download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {})
        .expect_err("integrity");
    assert!(
        matches!(
            error,
            Error::Model(ModelError::Integrity { name: "model.bin" })
        ),
        "{error:?}"
    );
    assert!(!dir.join("model.bin").exists());
    assert_eq!(server.seen().len(), FETCH_ATTEMPTS as usize);
}

/// ピンより大きい応答は再試行せず、書きかけを捨てること
#[test]
fn download_hub_file_rejects_oversized_response() {
    let server = HubServer::start();
    let oversized = payload(200_000);
    server.put("model.bin", &oversized);
    let file = pinned("model.bin", &oversized[..1000]);
    let dir = TempDir::new("hub-too-large");
    let cancel = AtomicBool::new(false);

    let error = download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {})
        .expect_err("too large");
    assert!(
        matches!(
            error,
            Error::Model(ModelError::DownloadTooLarge { name: "model.bin" })
        ),
        "{error:?}"
    );
    assert!(!dir.join("model.bin").exists());
    assert_eq!(server.seen().len(), 1);
}

/// 取り消し印があれば通信せずに取り消しで返すこと
#[test]
fn download_hub_file_stops_when_cancelled() {
    let server = HubServer::start();
    let body = payload(16);
    server.put("model.bin", &body);
    let file = pinned("model.bin", &body);
    let dir = TempDir::new("hub-cancel");
    let cancel = AtomicBool::new(true);

    let error = download_hub_file(&job(&server, &file, &cancel), dir.path(), &mut |_| {})
        .expect_err("cancelled");
    assert!(error.is_fetch_cancelled());
    assert_eq!(server.seen(), []);
}

/// 固定版の全ファイルを順に取り、進捗を方向の合計で積み上げること
#[test]
fn download_snapshot_from_fetches_all_pinned_files() {
    let server = HubServer::start();
    let bodies: Vec<(&str, Vec<u8>)> = vec![
        ("model.bin", payload(300)),
        ("config.json", payload(20)),
        ("source.spm", payload(30)),
        ("target.spm", payload(40)),
        ("shared_vocabulary.json", payload(50)),
    ];
    for (name, body) in &bodies {
        server.put(name, body);
    }
    let sha = |index: usize| -> &'static str {
        Box::leak(to_hex(&sha2::Sha256::digest(&bodies[index].1)).into_boxed_str())
    };
    let pinned = |index: usize| PinnedFile {
        name: bodies[index].0,
        sha256: sha(index),
        size: bodies[index].1.len() as u64,
    };
    let sidecars: &'static [PinnedFile] =
        Box::leak(vec![pinned(1), pinned(2), pinned(3), pinned(4)].into_boxed_slice());
    let spec = ModelSpec {
        repo: TEST_REPO,
        revision: TEST_REVISION,
        model_bin: pinned(0),
        sidecars,
        tokenizer: TokenizerSpec::Auto,
    };
    let dir = TempDir::new("hub-snapshot");
    let cancel = AtomicBool::new(false);

    let mut progress = Vec::new();
    download_snapshot_from(
        &server.base_url,
        &spec,
        dir.path(),
        &mut |p| progress.push(p),
        &cancel,
    )
    .expect("snapshot");

    for (name, body) in &bodies {
        assert_eq!(&fs::read(dir.join(name)).expect("read"), body, "{name}");
    }
    // 進捗は単調増加で、合計は全ファイルの和
    assert!(progress.iter().all(|p| p.total == 440));
    assert!(
        progress
            .windows(2)
            .all(|w| w[0].downloaded <= w[1].downloaded)
    );
    assert_eq!(progress.last().map(|p| p.downloaded), Some(440));

    // 2 回目は全ファイル取得済みなので通信しない
    let before = server.seen().len();
    download_snapshot_from(&server.base_url, &spec, dir.path(), &mut |_| {}, &cancel)
        .expect("second run");
    assert_eq!(server.seen().len(), before);
}

/// ピンのファイル名やサイズが不正なら通信前に止めること
#[test]
fn download_snapshot_from_rejects_bad_pins_before_fetch() {
    let server = HubServer::start();
    let dir = TempDir::new("hub-bad-pin");
    let cancel = AtomicBool::new(false);
    let pinned = |name: &'static str, size: u64| PinnedFile {
        name,
        sha256: "",
        size,
    };
    let base = ModelSpec {
        repo: TEST_REPO,
        revision: TEST_REVISION,
        model_bin: pinned("model.bin", 0),
        sidecars: &[
            PinnedFile {
                name: "config.json",
                sha256: "",
                size: 1,
            },
            PinnedFile {
                name: "source.spm",
                sha256: "",
                size: 1,
            },
            PinnedFile {
                name: "target.spm",
                sha256: "",
                size: 1,
            },
            PinnedFile {
                name: "shared_vocabulary.json",
                sha256: "",
                size: 1,
            },
        ],
        tokenizer: TokenizerSpec::Auto,
    };

    let error = download_snapshot_from(&server.base_url, &base, dir.path(), &mut |_| {}, &cancel)
        .expect_err("zero size");
    assert!(
        matches!(
            error,
            Error::Model(ModelError::PinSizeOutOfRange {
                name: "model.bin",
                size: 0
            })
        ),
        "{error:?}"
    );

    // 取り消し済みなら最初のファイルの前で止める
    let cancelled = AtomicBool::new(true);
    let error =
        download_snapshot_from(&server.base_url, &base, dir.path(), &mut |_| {}, &cancelled)
            .expect_err("cancelled");
    assert!(error.is_fetch_cancelled());
    assert_eq!(server.seen(), []);
}

/// 通信のタイムアウトを種類付きの失敗にし、それ以外は一時的な失敗にすること
#[test]
fn map_ureq_error_tags_timeouts() {
    let DownloadError::Timeout(kind) = map_ureq_error(ureq::Error::Timeout(ureq::Timeout::Connect))
    else {
        panic!("expected Timeout");
    };
    assert_eq!(kind, ureq::Timeout::Connect.to_string());

    assert!(matches!(
        map_ureq_error(ureq::Error::StatusCode(500)),
        DownloadError::Transient(_)
    ));
}

/// resolve URL が取得元を差し替えても同じ形になること
#[test]
fn file_url_uses_given_endpoint() {
    assert_eq!(
        file_url("http://127.0.0.1:1", "a/b", "rev", "model.bin"),
        "http://127.0.0.1:1/a/b/resolve/rev/model.bin"
    );
    assert_eq!(
        huggingface_file_url("a/b", "rev", "model.bin"),
        file_url(HF_ENDPOINT, "a/b", "rev", "model.bin")
    );
}
