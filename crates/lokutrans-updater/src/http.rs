//! 更新確認・ダウンロード用の HTTP クライアント
//!
//! 名前解決・接続・送信・応答待ち・無通信に上限を付け、サーバが応答しないときに止まり続けないようにする
//! 本体全体の上限は付けない (アセットは最大 512 MiB)。無通信は読み取りごとに測り直す
//! HTTPS の URL から始めた通信は、リダイレクト先も HTTPS に限る

use std::time::Duration;

use crate::net::agent_with_stall_timeout;

// ======================================================================
// 定数
// ======================================================================

/// 更新通信の User-Agent
const UPDATE_USER_AGENT: &str = concat!("lokutrans/", env!("CARGO_PKG_VERSION"));
/// 名前解決の上限
const UPDATE_RESOLVE_TIMEOUT: Duration = Duration::from_secs(15);
/// TCP / TLS 接続の上限
const UPDATE_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// リクエスト送信の上限
const UPDATE_SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// 送信後に応答ヘッダが届くまでの上限
const UPDATE_RECV_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// 本文受信の無通信上限 (読み取りごとに測り直す)
const UPDATE_STALL_TIMEOUT: Duration = Duration::from_mins(1);

// ======================================================================
// 型
// ======================================================================

/// 更新通信の各段階のタイムアウト
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UpdateTimeouts {
    /// 名前解決
    pub resolve: Duration,
    /// TCP / TLS 接続
    pub connect: Duration,
    /// リクエスト送信
    pub send: Duration,
    /// 応答ヘッダ待ち
    pub recv_response: Duration,
    /// 本文受信の無通信
    pub stall: Duration,
}

impl UpdateTimeouts {
    /// 本番の上限
    pub(crate) const PRODUCTION: Self = Self {
        resolve: UPDATE_RESOLVE_TIMEOUT,
        connect: UPDATE_CONNECT_TIMEOUT,
        send: UPDATE_SEND_TIMEOUT,
        recv_response: UPDATE_RECV_RESPONSE_TIMEOUT,
        stall: UPDATE_STALL_TIMEOUT,
    };
}

// ======================================================================
// 公開関数
// ======================================================================

/// 更新通信用の `Agent` を返す
///
/// # Arguments
/// * `url` - 要求する URL (HTTPS ならリダイレクト先も HTTPS に限る)
///
/// # Returns
/// * `ureq::Agent` - 本番のタイムアウトを付けた `Agent`
pub(crate) fn update_agent(url: &str) -> ureq::Agent {
    build_agent(url, UpdateTimeouts::PRODUCTION)
}

/// 指定したタイムアウトで `Agent` を作る
///
/// HTTP ステータスのエラー化は既定のまま (4xx / 5xx は `ureq::Error::StatusCode`)
///
/// # Arguments
/// * `url` - 要求する URL (HTTPS ならリダイレクト先も HTTPS に限る)
/// * `timeouts` - 各段階の上限
///
/// # Returns
/// * `ureq::Agent` - 新しい `Agent`
pub(crate) fn build_agent(url: &str, timeouts: UpdateTimeouts) -> ureq::Agent {
    // ureq の `timeout_recv_body` は本文全体の上限なので使わない
    let config = ureq::Agent::config_builder()
        .https_only(is_https(url))
        .timeout_resolve(Some(timeouts.resolve))
        .timeout_connect(Some(timeouts.connect))
        .timeout_send_request(Some(timeouts.send))
        .timeout_recv_response(Some(timeouts.recv_response))
        .user_agent(UPDATE_USER_AGENT)
        .build();
    agent_with_stall_timeout(config, timeouts.stall)
}

// ======================================================================
// 内部関数
// ======================================================================

/// HTTPS の URL か判定する
///
/// 本番の URL は常に HTTPS で、テストのローカル HTTP サーバだけが HTTPS 以外になる
fn is_https(url: &str) -> bool {
    url.starts_with("https://")
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::net::is_io_timeout;

    /// 本番の `Agent` に本文受信以外の各段階の上限が付き、本文全体と通信全体の上限は付かないこと
    #[test]
    fn update_agent_sets_all_phase_timeouts() {
        let agent = update_agent("https://github.com/");
        let timeouts = agent.config().timeouts();
        assert_eq!(timeouts.resolve, Some(UPDATE_RESOLVE_TIMEOUT));
        assert_eq!(timeouts.connect, Some(UPDATE_CONNECT_TIMEOUT));
        assert_eq!(timeouts.send_request, Some(UPDATE_SEND_TIMEOUT));
        assert_eq!(timeouts.recv_response, Some(UPDATE_RECV_RESPONSE_TIMEOUT));
        // 無通信の上限は転送路で測るので、本文全体の上限は付けない
        assert!(timeouts.recv_body.is_none());
        assert!(timeouts.global.is_none());
    }

    /// HTTPS の URL 用の `Agent` が HTTP への要求を拒否すること
    ///
    /// リダイレクト先にも同じ検査がかかるため、HTTP への格下げを防げる
    #[test]
    fn agent_for_https_url_refuses_http() {
        for url in ["https://api.github.com/", "https://github.com/"] {
            // 検査は接続より先に行われるため、ネットワークへは出ない
            let result = update_agent(url).get("http://127.0.0.1:9/").call();
            assert!(
                matches!(result, Err(ureq::Error::RequireHttpsOnly(_))),
                "想定外: {result:?}"
            );
        }
    }

    /// 応答を返さないサーバには応答待ちの上限で打ち切ること
    #[test]
    fn agent_times_out_when_server_never_responds() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = thread::spawn(move || {
            // 接続を受けてリクエストを読むだけで、応答は返さない
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                thread::sleep(Duration::from_secs(1));
            }
        });

        let url = format!("http://127.0.0.1:{port}/");
        let agent = build_agent(
            &url,
            UpdateTimeouts {
                recv_response: Duration::from_millis(300),
                ..UpdateTimeouts::PRODUCTION
            },
        );
        let started = Instant::now();
        let result = agent.get(&url).call();
        let elapsed = started.elapsed();

        assert!(
            matches!(result, Err(ureq::Error::Timeout(_))),
            "想定外: {result:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "打ち切りが遅い: {elapsed:?}"
        );
        let _ = server.join();
    }

    /// ヘッダの後で本文が止まったときは無通信の上限で打ち切り、タイムアウトと判定できること
    #[test]
    fn body_read_times_out_when_server_stalls() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                // 宣言長より短い本文を返して止まる
                let _ = std::io::Write::write_all(
                    &mut stream,
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\npartial",
                );
                thread::sleep(Duration::from_secs(1));
            }
        });

        let url = format!("http://127.0.0.1:{port}/");
        let agent = build_agent(
            &url,
            UpdateTimeouts {
                stall: Duration::from_millis(300),
                ..UpdateTimeouts::PRODUCTION
            },
        );
        let mut response = agent.get(&url).call().expect("headers");
        let started = Instant::now();
        let mut body = Vec::new();
        let err = response
            .body_mut()
            .as_reader()
            .read_to_end(&mut body)
            .expect_err("stall");
        let elapsed = started.elapsed();

        assert!(is_io_timeout(&err), "タイムアウトと判定できない: {err:?}");
        assert!(
            elapsed < Duration::from_secs(2),
            "打ち切りが遅い: {elapsed:?}"
        );
        let _ = server.join();
    }
}
