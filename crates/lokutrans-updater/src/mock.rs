//! ローカル HTTP で GitHub API と GitHub Releases の互換パスを返すモックサーバ
//!
//! 統合テストから最新リリースの照会とアセットダウンロードを再現する

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{RELEASE_OWNER, RELEASE_REPO};

// ======================================================================
// 定数
// ======================================================================

/// アセット本体を返すパスの接頭辞 (ダウンロード URL のリダイレクト先)
const ASSET_STORAGE_PREFIX: &str = "/asset-storage";

// ======================================================================
// モックサーバ
// ======================================================================

/// ローカル HTTP で GitHub API と GitHub Releases の互換パスを返すモックサーバ
///
/// アセットは GitHub と同様に、別パスへのリダイレクトを経由して返す
pub(crate) struct MockReleaseServer {
    base_url: String,
    routes: Arc<Mutex<ReleaseRoutes>>,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

#[derive(Debug, Default, Clone)]
struct ReleaseRoutes {
    /// 最新リリースの照会に返すステータスと本文 (`None` なら 404)
    latest_release: Option<(u16, Vec<u8>)>,
    /// ダウンロードパス → 本文
    assets: HashMap<String, Vec<u8>>,
}

impl MockReleaseServer {
    pub(crate) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener
            .set_nonblocking(true)
            .expect("nonblocking mock server");
        let port = listener.local_addr().expect("local addr").port();
        let base_url = format!("http://127.0.0.1:{port}");
        let routes = Arc::new(Mutex::new(ReleaseRoutes::default()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let routes_thread = Arc::clone(&routes);
        let shutdown_thread = Arc::clone(&shutdown);
        let join = thread::spawn(move || {
            while !shutdown_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Err(err) = stream.set_nonblocking(false) {
                            log::warn!("モックサーバの blocking 設定失敗: {err}");
                            continue;
                        }
                        if let Err(err) = handle_client(&mut stream, &routes_thread) {
                            log::warn!("モックサーバの応答失敗: {err}");
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url,
            routes,
            shutdown,
            join: Some(join),
        }
    }

    pub(crate) fn base_url(&self) -> &str {
        &self.base_url
    }

    /// 最新リリースの JSON 本文を設定する
    pub(crate) fn set_release_json(&self, body: impl Into<Vec<u8>>) {
        self.routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .latest_release = Some((200, body.into()));
    }

    /// 最新リリースの照会を指定ステータスのエラーにする
    pub(crate) fn set_release_error(&self, status: u16) {
        self.routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .latest_release = Some((status, Vec::new()));
    }

    pub(crate) fn set_asset(&self, tag: &str, asset_name: &str, body: impl Into<Vec<u8>>) {
        let path = format!("/{RELEASE_OWNER}/{RELEASE_REPO}/releases/download/{tag}/{asset_name}");
        self.routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .assets
            .insert(path, body.into());
    }
}

impl Drop for MockReleaseServer {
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

// ======================================================================
// 内部関数
// ======================================================================

fn handle_client(stream: &mut TcpStream, routes: &Mutex<ReleaseRoutes>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut buffer = Vec::with_capacity(4096);
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
                if buffer.len() > 64 * 1024 {
                    break;
                }
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(err) => return Err(err),
        }
    }

    if buffer.is_empty() {
        return Ok(());
    }

    let request = String::from_utf8_lossy(&buffer);
    let path = request
        .lines()
        .next()
        .and_then(|line| {
            let mut parts = line.split_whitespace();
            let method = parts.next()?;
            let path = parts.next()?;
            if method == "GET" {
                Some(path.split('?').next().unwrap_or(path).to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();
    if path.is_empty() {
        return Ok(());
    }

    let release_path = format!("/repos/{RELEASE_OWNER}/{RELEASE_REPO}/releases/latest");
    let response = {
        let guard = routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if path == release_path {
            match &guard.latest_release {
                Some((status, body)) => http_response(*status, "application/json", body),
                None => http_response(404, "text/plain", b"not found"),
            }
        } else if guard.assets.contains_key(&path) {
            redirect_response(&format!("{ASSET_STORAGE_PREFIX}{path}"))
        } else if let Some(body) = path
            .strip_prefix(ASSET_STORAGE_PREFIX)
            .and_then(|asset_path| guard.assets.get(asset_path))
        {
            http_response(200, "application/octet-stream", body)
        } else {
            http_response(404, "text/plain", b"not found")
        }
    };

    stream.write_all(&response)?;
    stream.flush()?;
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}

fn http_response(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut out = header.into_bytes();
    out.extend_from_slice(body);
    out
}

/// 指定パスへの 302 リダイレクトを組み立てる
fn redirect_response(location: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .into_bytes()
}
