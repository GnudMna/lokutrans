//! `llama-server` (llama.cpp) を子プロセスで動かし、Hy-MT3 で訳す
//!
//! 空いているループバックのポートと起動ごとの API キーで起動し、HTTP で 1 件ずつ訳させる
//! `CTranslate2` と同じプロセスへ別の OpenMP を読み込まないよう、推論は別プロセスに分ける

mod job;
mod prompt;

use std::fmt::Write as _;
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::detect::TranslationDirection;
use job::KillOnCloseJob;
use prompt::{Reply, parse_reply, request_body};

// ======================================================================
// 定数
// ======================================================================

/// 同梱する llama.cpp を置く、実行ファイルの隣のフォルダ名
///
/// `ggml` や OpenMP の DLL を `CTranslate2` の DLL と同じフォルダに並べないため分ける
pub const LLAMA_DIR: &str = "llama";
/// 推論に使う llama.cpp のサーバー
pub const LLAMA_SERVER_EXE: &str = "llama-server.exe";
/// 開発時に `llama-server.exe` の場所を上書きする環境変数 (デバッグビルドのみ)
#[cfg(debug_assertions)]
const LLAMA_ENV: &str = "LOKUTRANS_LLAMA";
/// 1 件の依頼に使える文脈の長さ (モデルカードの `max_context`)
const CONTEXT_TOKENS: &str = "8192";
/// 同時に処理する依頼の数。1 件ずつ訳し、文脈の分だけのメモリで済ませる
const PARALLEL_SLOTS: &str = "1";
/// 起動してからモデルを読み終えるまで待つ上限
const START_TIMEOUT: Duration = Duration::from_mins(2);
/// 起動を待つあいだ準備の完了を問い合わせる間隔
const HEALTH_POLL: Duration = Duration::from_millis(200);
/// 接続を待つ上限。同じ PC のサーバーなので短くする
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// 1 件の依頼の上限。長い段落を遅い CPU で訳しても収まる長さ
const REQUEST_TIMEOUT: Duration = Duration::from_mins(10);
/// ポートの取り合いで起動に失敗したときに試す回数
const START_ATTEMPTS: usize = 2;
/// 子プロセスにコンソールの窓を出さない (`CREATE_NO_WINDOW`)
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// `llama-server` が API キーを受け取る環境変数名
const API_KEY_ENV: &str = "LLAMA_API_KEY";
/// API キーに使う乱数のバイト数 (256 bit)
const API_KEY_BYTES: usize = 32;

// ======================================================================
// 型
// ======================================================================

/// 起動の失敗
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StartError {
    /// 準備を待つあいだに取り消された
    Cancelled,
    /// 起動できなかった。説明は原文を含まない
    Failed(String),
}

/// 起動済みの `llama-server`
///
/// 落とすと子プロセスを止める。本体が異常終了したときはジョブオブジェクトが止める
pub(super) struct LlamaServer {
    child: Child,
    /// 子プロセスを本体と道連れにする。`child` より後に落とす
    _job: KillOnCloseJob,
    /// `http://127.0.0.1:{port}`
    base_url: String,
    /// `Authorization` ヘッダーの値
    authorization: String,
    agent: ureq::Agent,
}

impl LlamaServer {
    /// モデルを読み込ませて起動し、依頼を受けられるまで待つ
    ///
    /// # Arguments
    /// * `model` - GGUF のパス
    /// * `threads` - 推論スレッド数。`0` は llama.cpp の自動選択
    /// * `cancel` - 取り消し印
    ///
    /// # Returns
    /// * `Result<Self, StartError>` - 依頼を受けられるサーバー
    ///
    /// # Errors
    /// 実行ファイルが無い、起動中に終了した、時間内に準備が終わらない、または取り消された場合
    pub(super) fn start(
        model: &Path,
        threads: usize,
        cancel: &AtomicBool,
    ) -> Result<Self, StartError> {
        Self::start_with(&server_path(), model, threads, cancel)
    }

    /// 指定の実行ファイルで起動し、依頼を受けられるまで待つ
    fn start_with(
        exe: &Path,
        model: &Path,
        threads: usize,
        cancel: &AtomicBool,
    ) -> Result<Self, StartError> {
        if !exe.is_file() {
            return Err(StartError::Failed(format!(
                "{LLAMA_SERVER_EXE} が見つかりません: {}",
                exe.display()
            )));
        }
        let mut last = StartError::Failed(format!("{LLAMA_SERVER_EXE} を起動できませんでした"));
        for _ in 0..START_ATTEMPTS {
            match Self::spawn_and_wait(exe, model, threads, cancel) {
                Ok(server) => return Ok(server),
                Err(StartError::Cancelled) => return Err(StartError::Cancelled),
                Err(error) => {
                    log::warn!("{LLAMA_SERVER_EXE} の起動に失敗しました: {error:?}");
                    last = error;
                }
            }
        }
        Err(last)
    }

    /// 1 回起動し、準備の完了を待つ
    fn spawn_and_wait(
        exe: &Path,
        model: &Path,
        threads: usize,
        cancel: &AtomicBool,
    ) -> Result<Self, StartError> {
        let port = free_port().map_err(|error| {
            StartError::Failed(format!("空いているポートを探せませんでした: {error}"))
        })?;
        let api_key = random_api_key().map_err(|error| {
            StartError::Failed(format!("API キー用の乱数を取得できませんでした: {error}"))
        })?;
        let job = KillOnCloseJob::new().map_err(|error| {
            StartError::Failed(format!("ジョブオブジェクトを作れませんでした: {error}"))
        })?;
        let mut command = Command::new(exe);
        // コマンドラインは同じ PC のほかのプロセスから見えるため、API キーは環境変数で渡す
        command.args(server_args(model, port, threads));
        command.env(API_KEY_ENV, &api_key);
        if let Some(dir) = exe.parent() {
            command.current_dir(dir);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| {
                StartError::Failed(format!(
                    "{LLAMA_SERVER_EXE} を起動できませんでした: {error}"
                ))
            })?;
        if let Err(error) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(StartError::Failed(format!(
                "{LLAMA_SERVER_EXE} をジョブオブジェクトへ入れられませんでした: {error}"
            )));
        }

        let mut server = Self {
            child,
            _job: job,
            base_url: format!("http://{}:{port}", Ipv4Addr::LOCALHOST),
            authorization: format!("Bearer {api_key}"),
            agent: loopback_agent(),
        };
        // 失敗や取り消しで戻るときは `server` を落とし、子プロセスを止める
        server.wait_ready(cancel)?;
        log::info!("{LLAMA_SERVER_EXE} を起動しました (ポート {port})");
        Ok(server)
    }

    /// モデルを読み終えて依頼を受けられるまで待つ
    fn wait_ready(&mut self, cancel: &AtomicBool) -> Result<(), StartError> {
        let deadline = Instant::now() + START_TIMEOUT;
        let health = format!("{}/health", self.base_url);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(StartError::Cancelled);
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(StartError::Failed(format!(
                    "{LLAMA_SERVER_EXE} が準備中に終了しました ({status})"
                )));
            }
            // 読み込み中は 503 が返る。2xx だけを準備完了とみなす
            if self.agent.get(&health).call().is_ok() {
                return self.verify_peer();
            }
            if Instant::now() >= deadline {
                return Err(StartError::Failed(format!(
                    "{LLAMA_SERVER_EXE} の準備が {} 秒以内に終わりませんでした",
                    START_TIMEOUT.as_secs()
                )));
            }
            std::thread::sleep(HEALTH_POLL);
        }
    }

    /// `/health` に答えた相手が、自分が起動した `llama-server` かを確かめる
    ///
    /// `/health` は API キーなしで答える公開エンドポイントなので、ポートを横取りした別のプロセスも 200 を返し得る。
    /// API キーを送らずに、キーが要る `/v1/models` を呼んで 401 になること、子プロセスが生きていることを確かめる。
    /// どちらかが違えば API キーも原文も送らずに失敗にする
    fn verify_peer(&mut self) -> Result<(), StartError> {
        let url = format!("{}/v1/models", self.base_url);
        let rejects_anonymous = matches!(
            self.agent.get(&url).call(),
            Err(ureq::Error::StatusCode(401))
        );
        if !rejects_anonymous || !self.is_running() {
            return Err(StartError::Failed(format!(
                "ポートの相手が起動した {LLAMA_SERVER_EXE} ではありませんでした"
            )));
        }
        Ok(())
    }

    /// まだ動いているか
    ///
    /// # Arguments
    /// * `self` - 起動済みのサーバー
    ///
    /// # Returns
    /// * `bool` - 子プロセスが終わっていなければ `true`
    pub(super) fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// 1 件を訳す
    ///
    /// # Arguments
    /// * `self` - 起動済みのサーバー
    /// * `text` - 訳す原文 (用語集の退避後)
    /// * `direction` - 翻訳方向
    ///
    /// # Returns
    /// * `Result<Reply, String>` - 訳文と、出力上限で切れたか
    ///
    /// # Errors
    /// 通信に失敗した、または応答の形が違う場合。説明は原文を含まない
    pub(super) fn translate(
        &self,
        text: &str,
        direction: TranslationDirection,
    ) -> Result<Reply, String> {
        request_translation(
            &self.agent,
            &self.base_url,
            &self.authorization,
            text,
            direction,
        )
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 使う `llama-server.exe` の場所を返す
///
/// 実行ファイルの隣の `llama` フォルダを見る。デバッグビルドでは環境変数 `LOKUTRANS_LLAMA` で上書きできる
///
/// # Returns
/// * `PathBuf` - `llama-server.exe` のパス
#[must_use]
pub fn server_path() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os(LLAMA_ENV) {
        return PathBuf::from(path);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default()
        .join(LLAMA_DIR)
        .join(LLAMA_SERVER_EXE)
}

/// `llama-server` の起動引数を作る
///
/// ループバックだけで待ち受ける。組み込みのチャット画面・スロットの監視・ネットからのモデル取得は止める
///
/// API キーは引数に含めず、環境変数 `LLAMA_API_KEY` で渡す
fn server_args(model: &Path, port: u16, threads: usize) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["--model".into(), model.into()];
    let host = Ipv4Addr::LOCALHOST.to_string();
    let port = port.to_string();
    for arg in [
        "--host",
        host.as_str(),
        "--port",
        port.as_str(),
        "--ctx-size",
        CONTEXT_TOKENS,
        "--parallel",
        PARALLEL_SLOTS,
        "--no-webui",
        "--no-slots",
        "--offline",
    ] {
        args.push(arg.into());
    }
    if threads > 0 {
        args.push("--threads".into());
        args.push(threads.to_string().into());
    }
    args
}

/// ループバックの空いているポートを 1 つ選ぶ
///
/// 一度待ち受けて OS に選ばせ、すぐ閉じる。閉じてから子プロセスが使うまでに取られたら、起動をやり直す
fn free_port() -> std::io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}

/// 起動ごとの API キーを作る
///
/// OS の暗号用乱数 (`getrandom`) から 256 bit 分を取り、16 進で返す。同じ PC のほかの利用者からの依頼を断るため
///
/// # Errors
/// OS の乱数を取得できない場合。推測されうるキーでは起動しない
fn random_api_key() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; API_KEY_BYTES];
    getrandom::fill(&mut bytes)?;
    let mut key = String::with_capacity(API_KEY_BYTES * 2);
    for byte in bytes {
        let _ = write!(key, "{byte:02x}");
    }
    Ok(key)
}

/// `/v1/chat/completions` へ 1 件の翻訳を依頼する
///
/// # Errors
/// 通信に失敗した、または応答の形が違う場合。説明は原文を含まない
fn request_translation(
    agent: &ureq::Agent,
    base_url: &str,
    authorization: &str,
    text: &str,
    direction: TranslationDirection,
) -> Result<Reply, String> {
    let url = format!("{base_url}/v1/chat/completions");
    let mut response = agent
        .post(&url)
        .header("Authorization", authorization)
        .send_json(request_body(text, direction))
        .map_err(|error| format!("{LLAMA_SERVER_EXE} への依頼に失敗しました: {error}"))?;
    let body: Value = response
        .body_mut()
        .read_json()
        .map_err(|error| format!("{LLAMA_SERVER_EXE} の応答を読めませんでした: {error}"))?;
    parse_reply(&body).ok_or_else(|| format!("{LLAMA_SERVER_EXE} の応答の形が違います"))
}

/// ループバックのサーバー向けの HTTP クライアント
///
/// 環境変数のプロキシを使わず、同じ PC へ直接つなぐ
fn loopback_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build();
    ureq::Agent::new_with_config(config)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};

    use super::*;
    use crate::test_support::TempDir;

    /// 起動引数がループバック・文脈長を指定し、API キーを含まず、スレッド数 0 では省くこと
    #[test]
    fn server_args_bind_loopback_without_key() {
        let args: Vec<String> = server_args(Path::new(r"C:\m\hy.gguf"), 4321, 0)
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let value_of = |flag: &str| {
            let index = args.iter().position(|arg| arg == flag).expect(flag);
            args[index + 1].clone()
        };
        assert_eq!(value_of("--model"), r"C:\m\hy.gguf");
        assert_eq!(value_of("--host"), "127.0.0.1");
        assert_eq!(value_of("--port"), "4321");
        assert!(!args.iter().any(|arg| arg == "--api-key"));
        assert_eq!(value_of("--ctx-size"), CONTEXT_TOKENS);
        assert!(args.iter().any(|arg| arg == "--no-webui"));
        assert!(!args.iter().any(|arg| arg == "--threads"));

        let with_threads = server_args(Path::new("m.gguf"), 1, 6);
        let tail: Vec<_> = with_threads.iter().rev().take(2).collect();
        assert_eq!(tail[0], "6");
        assert_eq!(tail[1], "--threads");
    }

    /// API キーが 64 桁の 16 進で、作るたびに変わること
    #[test]
    fn random_api_key_is_long_hex_and_varies() {
        let first = random_api_key().expect("first");
        let second = random_api_key().expect("second");
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    /// 選んだポートが 0 でないこと
    #[test]
    fn free_port_returns_nonzero() {
        assert_ne!(free_port().expect("port"), 0);
    }

    /// 実行ファイルが無ければ起動せずに失敗すること
    #[test]
    fn start_fails_without_server_exe() {
        let cancel = AtomicBool::new(false);
        let dir = TempDir::new("llama-missing");
        let missing = dir.path().join(LLAMA_SERVER_EXE);
        let result = LlamaServer::start_with(&missing, Path::new("m.gguf"), 0, &cancel);
        assert!(
            matches!(result, Err(StartError::Failed(ref message)) if message.contains("見つかりません"))
        );
    }

    /// 子プロセスが準備前に終わったら失敗として返すこと
    ///
    /// `llama-server` の代わりに、標準入力が空ですぐ終わる `cmd.exe` を起動する
    #[test]
    fn start_fails_when_process_exits_early() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let cmd = Path::new(&root).join("System32").join("cmd.exe");
        let cancel = AtomicBool::new(false);
        let result = LlamaServer::start_with(&cmd, Path::new("m.gguf"), 0, &cancel);
        assert!(
            matches!(result, Err(StartError::Failed(ref message)) if message.contains("準備中に終了")),
            "{:?}",
            result.err()
        );
    }

    /// 取り消し印が立っていれば準備を待たずに戻ること
    #[test]
    fn start_returns_cancelled_when_flagged() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let cmd = Path::new(&root).join("System32").join("cmd.exe");
        let cancel = AtomicBool::new(true);
        let result = LlamaServer::start_with(&cmd, Path::new("m.gguf"), 0, &cancel);
        assert_eq!(result.err(), Some(StartError::Cancelled));
    }

    /// API キーを付けて依頼し、応答から訳文を取り出すこと
    #[test]
    fn request_translation_sends_key_and_reads_reply() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let request = read_request(&mut stream);
            let reply =
                r#"{"choices":[{"message":{"content":" こんにちは。 "},"finish_reason":"stop"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .expect("write");
            request
        });

        let reply = request_translation(
            &loopback_agent(),
            &format!("http://127.0.0.1:{port}"),
            "Bearer secret",
            "Hello.",
            TranslationDirection::EnJa,
        )
        .expect("translate");
        assert_eq!(reply.text, "こんにちは。");
        assert!(!reply.truncated);

        let request = server.join().expect("server");
        assert!(request.starts_with("POST /v1/chat/completions "));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
        assert!(request.contains("into Japanese"));
    }

    /// ヘッダーと `Content-Length` 分の本文を読む
    fn read_request(stream: &mut std::net::TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        let mut length = 0_usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("line");
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().expect("length");
            }
            head.push_str(&line);
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let mut body = vec![0_u8; length];
        reader.read_exact(&mut body).expect("body");
        head + &String::from_utf8(body).expect("utf-8")
    }
}
