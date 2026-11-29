//! 無通信の上限を読み取りごとに測る HTTP 通信の補助 (更新の確認・ダウンロードと、本体のモデル取得で使う)
//!
//! ureq の `timeout_recv_body` は本文の受信全体にかかる上限で、無通信の上限としては使えない
//! 転送路 (`Transport`) を包み、ソケットを読むたびに無通信の上限を測り直す

use std::time::Duration;

use ureq::Agent;
use ureq::Error;
use ureq::Timeout;
use ureq::config::Config;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::time::Duration as TimeoutDuration;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};

// ======================================================================
// 型
// ======================================================================

/// 転送路を `StallTransport` で包む `Connector`
#[derive(Debug)]
struct StallConnector {
    /// 1 回の読み取りを待つ上限
    stall: Duration,
}

/// 読み取りの待ちを無通信の上限で区切る転送路
///
/// 受信が続く限り、読み取りのたびに上限を測り直す
#[derive(Debug)]
struct StallTransport {
    inner: Box<dyn Transport>,
    /// 1 回の読み取りを待つ上限
    stall: Duration,
}

impl Connector<Box<dyn Transport>> for StallConnector {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        chained: Option<Box<dyn Transport>>,
    ) -> Result<Option<Self::Out>, Error> {
        Ok(chained.map(|inner| {
            Box::new(StallTransport {
                inner,
                stall: self.stall,
            }) as Box<dyn Transport>
        }))
    }
}

impl Transport for StallTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let stall = TimeoutDuration::Exact(self.stall);
        // 残りの持ち時間が無通信の上限より長いときは、1 回の読み取りを上限で区切る
        let timeout = if timeout.after > stall {
            NextTimeout {
                after: stall,
                reason: Timeout::RecvBody,
                ..timeout
            }
        } else {
            timeout
        };
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 無通信の上限付きで `Agent` を作る
///
/// 受信が続く限り打ち切らず、`stall` のあいだ 1 バイトも届かないときだけ
/// `ureq::Error::Timeout` で打ち切る
/// `config` に本文の受信全体の上限 (`timeout_recv_body`) を付けると無通信とは別に効く
///
/// # Arguments
/// * `config` - 各段階の上限などを設定済みの `Config`
/// * `stall` - 1 回の読み取りを待つ上限
///
/// # Returns
/// * `Agent` - 無通信の上限を付けた新しい `Agent`
#[must_use]
pub fn agent_with_stall_timeout(config: Config, stall: Duration) -> Agent {
    let connector = DefaultConnector::default().chain(StallConnector { stall });
    Agent::with_parts(config, connector, DefaultResolver::default())
}

/// 本文読み取りの I/O エラーがタイムアウト由来か判定する
///
/// ureq は本文読み取り中のタイムアウトを `ureq::Error::Timeout` を包んだ I/O エラーで返す
/// ソケット由来の `ErrorKind::TimedOut` もタイムアウトとみなす
///
/// # Arguments
/// * `err` - 読み取りエラー
///
/// # Returns
/// * `bool` - タイムアウトなら `true`
#[must_use]
pub fn is_io_timeout(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::TimedOut
        || err
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<ureq::Error>())
            .is_some_and(|inner| matches!(inner, ureq::Error::Timeout(_)))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Instant;

    use super::*;

    /// 宣言長ぶんの本文を `interval` 間隔の小分けで返すサーバを立てる
    fn spawn_trickle_server(chunks: usize, interval: Duration) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let join = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {chunks}\r\n\r\n");
                let _ = stream.write_all(head.as_bytes());
                for _ in 0..chunks {
                    thread::sleep(interval);
                    if stream.write_all(b"x").is_err() || stream.flush().is_err() {
                        return;
                    }
                }
            }
        });
        (port, join)
    }

    /// 受信が続くなら合計が無通信の上限を超えても打ち切らないこと
    #[test]
    fn steady_body_outlasting_stall_limit_completes() {
        // 上限 400ms に対し、100ms 間隔で 10 回 (合計約 1 秒) 届く
        let (port, server) = spawn_trickle_server(10, Duration::from_millis(100));
        let config = Agent::config_builder().build();
        let agent = agent_with_stall_timeout(config, Duration::from_millis(400));

        let mut response = agent
            .get(&format!("http://127.0.0.1:{port}/"))
            .call()
            .expect("headers");
        let started = Instant::now();
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .read_to_end(&mut body)
            .expect("steady body");

        assert_eq!(body.len(), 10);
        // 合計は上限を超えているが、途中で打ち切られていない
        assert!(started.elapsed() > Duration::from_millis(400));
        let _ = server.join();
    }

    /// 無通信が上限を超えたら本文の読み取りをタイムアウトで打ち切ること
    #[test]
    fn silent_body_times_out_at_stall_limit() {
        // 最初の 1 バイトのあと 1.5 秒黙る
        let (port, server) = spawn_trickle_server(2, Duration::from_millis(1500));
        let config = Agent::config_builder().build();
        let agent = agent_with_stall_timeout(config, Duration::from_millis(300));

        let mut response = agent
            .get(&format!("http://127.0.0.1:{port}/"))
            .call()
            .expect("headers");
        let started = Instant::now();
        let mut body = Vec::new();
        let err = response
            .body_mut()
            .as_reader()
            .read_to_end(&mut body)
            .expect_err("stall");

        assert!(is_io_timeout(&err), "タイムアウトと判定できない: {err:?}");
        assert!(
            started.elapsed() < Duration::from_millis(1200),
            "打ち切りが遅い: {:?}",
            started.elapsed()
        );
        let _ = server.join();
    }

    /// タイムアウト以外の I/O エラーはタイムアウトとみなさないこと
    #[test]
    fn is_io_timeout_rejects_other_errors() {
        let eof = std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "eof");
        assert!(!is_io_timeout(&eof));
        let timed_out = std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out");
        assert!(is_io_timeout(&timed_out));
    }
}
