//! `llama-server` (llama.cpp) を子プロセスで動かし、Hy-MT3 で訳す
//!
//! 空いているループバックのポートと起動ごとの API キーで起動し、HTTP で 1 件ずつ訳させる
//! 応答はストリーミングで受け、推論中でも取り消せるようにする
//! `CTranslate2` と同じプロセスへ別の OpenMP を読み込まないよう、推論は別プロセスに分ける

mod job;
mod prompt;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::detect::TranslationDirection;
use job::KillOnCloseJob;
use prompt::{Reply, parse_chunk, request_body};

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
/// 応答を待つあいだ取り消し印を確かめる間隔
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// ポートの取り合いで起動に失敗したときに試す回数
const START_ATTEMPTS: usize = 2;
/// 起動失敗のログに残す標準エラー出力の行数
const STDERR_TAIL_LINES: usize = 20;
/// 標準エラー出力の 1 行から残す最大の文字数
const STDERR_LINE_CHARS: usize = 400;
/// 終了した子プロセスの標準エラー出力を読み終えるまで待つ上限
const STDERR_DRAIN_WAIT: Duration = Duration::from_millis(500);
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

/// 起動中の標準エラー出力の末尾
///
/// 読み出しは終了まで続けてパイプを詰まらせないが、残すのは準備が終わるまでの出力だけにする
/// 準備後の出力には原文が含まれ得るため、残さず捨てる
struct StderrTail {
    lines: Arc<Mutex<VecDeque<String>>>,
    /// 準備が終わるまで `true`
    recording: Arc<AtomicBool>,
    /// 標準エラー出力を読み終えたら `true`
    done: Arc<AtomicBool>,
}

impl StderrTail {
    /// 標準エラー出力を読むスレッドを起動する
    fn spawn(stderr: Option<ChildStderr>) -> Self {
        let tail = Self {
            lines: Arc::new(Mutex::new(VecDeque::new())),
            recording: Arc::new(AtomicBool::new(true)),
            done: Arc::new(AtomicBool::new(false)),
        };
        let Some(stderr) = stderr else {
            tail.done.store(true, Ordering::Release);
            return tail;
        };
        let lines = Arc::clone(&tail.lines);
        let recording = Arc::clone(&tail.recording);
        let done = Arc::clone(&tail.done);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if !recording.load(Ordering::Acquire) {
                    continue;
                }
                let line = String::from_utf8_lossy(&buf);
                let line: String = line.trim_end().chars().take(STDERR_LINE_CHARS).collect();
                if line.is_empty() {
                    continue;
                }
                let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
                if lines.len() >= STDERR_TAIL_LINES {
                    lines.pop_front();
                }
                lines.push_back(line);
            }
            done.store(true, Ordering::Release);
        });
        tail
    }

    /// 準備が終わったので、以後の出力を残さず、残した分も捨てる
    fn stop_recording(&self) {
        self.recording.store(false, Ordering::Release);
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// 残した末尾をログへ出す。終了直後の出力を読み終えるまで少し待つ
    fn log_tail(&self) {
        let deadline = Instant::now() + STDERR_DRAIN_WAIT;
        while !self.done.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.is_empty() {
            log::warn!("{LLAMA_SERVER_EXE} の標準エラー出力は空でした");
            return;
        }
        let text = lines
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        log::warn!(
            "{LLAMA_SERVER_EXE} の起動中の出力 (末尾 {} 行):\n{text}",
            lines.len()
        );
    }
}

/// 翻訳の依頼が訳文を返さなかった理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RequestError {
    /// 応答を待つあいだに取り消された
    Cancelled,
    /// 通信か応答の読み取りに失敗した。説明は原文を含まない
    Failed(String),
}

/// 起動済みの `llama-server`
///
/// 落とすと子プロセスを止める。本体が異常終了したときはジョブオブジェクトが止める
pub(super) struct LlamaServer {
    /// 取り消しで別のスレッドから止められるよう `Mutex` に入れる
    child: Mutex<Child>,
    /// 子プロセスを本体と道連れにする。`child` より後に落とす
    _job: KillOnCloseJob,
    /// 起動中の標準エラー出力の末尾
    stderr: StderrTail,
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
            .stderr(Stdio::piped())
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

        let stderr = StderrTail::spawn(child.stderr.take());
        let mut server = Self {
            child: Mutex::new(child),
            _job: job,
            stderr,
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
            if let Ok(Some(status)) = self.child_mut().try_wait() {
                self.stderr.log_tail();
                return Err(StartError::Failed(format!(
                    "{LLAMA_SERVER_EXE} が準備中に終了しました ({status})"
                )));
            }
            // 読み込み中は 503 が返る。2xx だけを準備完了とみなす
            if self.agent.get(&health).call().is_ok() {
                let verified = self.verify_peer();
                self.stderr.stop_recording();
                return verified;
            }
            if Instant::now() >= deadline {
                self.stderr.log_tail();
                return Err(StartError::Failed(format!(
                    "{LLAMA_SERVER_EXE} の準備が {} 秒以内に終わりませんでした",
                    START_TIMEOUT.as_secs()
                )));
            }
            thread::sleep(HEALTH_POLL);
        }
    }

    /// `/health` に答えた相手が、自分が起動した `llama-server` かを確かめる
    ///
    /// `/health` は API キーなしで答える公開エンドポイントなので、ポートを横取りした別のプロセスも 200 を返し得る
    /// API キーを送らずに、キーが要る `/v1/models` を呼んで 401 になること、子プロセスが生きていることを確かめる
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
        matches!(self.child_mut().try_wait(), Ok(None))
    }

    /// 子プロセスを排他なしで取り出す
    fn child_mut(&mut self) -> &mut Child {
        self.child.get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    /// 子プロセスを止め、終了を待つ
    ///
    /// 止めたあとは `is_running` が `false` になり、次の翻訳の前に起動し直される
    /// `kill` は終了を待たないため、待たずに戻ると次の依頼が終了途中のプロセスを稼働中とみなす
    fn stop(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }

    /// 1 件を訳す
    ///
    /// # Arguments
    /// * `self` - 起動済みのサーバー
    /// * `text` - 訳す原文 (用語集の退避後)
    /// * `direction` - 翻訳方向
    /// * `cancel` - 取り消し印
    ///
    /// # Returns
    /// * `Result<Reply, RequestError>` - 訳文と、出力上限で切れたか
    ///
    /// # Errors
    /// 取り消された、通信に失敗した、または応答の形が違う場合。説明は原文を含まない
    pub(super) fn translate(
        &self,
        text: &str,
        direction: TranslationDirection,
        cancel: &AtomicBool,
    ) -> Result<Reply, RequestError> {
        request_translation(
            &self.agent,
            &self.base_url,
            &self.authorization,
            text,
            direction,
            cancel,
            &|| self.stop(),
        )
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        let child = self.child_mut();
        let _ = child.kill();
        let _ = child.wait();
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

/// `/v1/chat/completions` へ 1 件の翻訳を依頼し、取り消されたら応答を待たずに戻る
///
/// HTTP の読み取りは次のデータが届くまで戻らないため、別のスレッドで行う
/// 応答が流れ始めたあとに取り消すと、そのスレッドは次のデータが届いた時点で接続を閉じ、
/// `llama-server` は切断を見て推論をやめる。サーバーは落とさないので、次の翻訳はモデルを読み込み直さない。
/// 最初のデータが届く前 (原文の読み込み中) に取り消すと、サーバーは切断に気づかず読み込みを続け、
/// 次の依頼も待たされる。そのため `stop_server` で止めて、次の翻訳で起動し直す
///
/// # Errors
/// 取り消された、通信に失敗した、または応答の形が違う場合。説明は原文を含まない
fn request_translation(
    agent: &ureq::Agent,
    base_url: &str,
    authorization: &str,
    text: &str,
    direction: TranslationDirection,
    cancel: &AtomicBool,
    stop_server: &dyn Fn(),
) -> Result<Reply, RequestError> {
    let streaming = Arc::new(AtomicBool::new(false));
    request_translation_observed(
        agent,
        base_url,
        authorization,
        text,
        direction,
        cancel,
        stop_server,
        &streaming,
    )
}

/// `request_translation` の本体。応答が流れ始めたかを `streaming` で外から見られる
///
/// # Errors
/// `request_translation` と同じ
#[expect(
    clippy::too_many_arguments,
    reason = "テストが流れ始めを待てるよう、`request_translation` の引数に `streaming` だけを足した本体"
)]
fn request_translation_observed(
    agent: &ureq::Agent,
    base_url: &str,
    authorization: &str,
    text: &str,
    direction: TranslationDirection,
    cancel: &AtomicBool,
    stop_server: &dyn Fn(),
    streaming: &Arc<AtomicBool>,
) -> Result<Reply, RequestError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(RequestError::Cancelled);
    }
    let abandoned = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    let request = {
        let agent = agent.clone();
        let url = format!("{base_url}/v1/chat/completions");
        let authorization = authorization.to_owned();
        let body = request_body(text, direction);
        let abandoned = Arc::clone(&abandoned);
        let streaming = Arc::clone(streaming);
        move || {
            let reply = stream_reply(&agent, &url, &authorization, &body, &abandoned, &streaming);
            // 取り消して戻ったあとは受け取り手がいないため、送れなくてよい
            let _ = sender.send(reply);
        }
    };
    thread::Builder::new()
        .name("lokutrans-llama".to_owned())
        .spawn(request)
        .map_err(|error| {
            RequestError::Failed(format!("依頼のスレッドを起動できませんでした: {error}"))
        })?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            abandoned.store(true, Ordering::Relaxed);
            if !streaming.load(Ordering::Relaxed) {
                stop_server();
            }
            return Err(RequestError::Cancelled);
        }
        match receiver.recv_timeout(CANCEL_POLL) {
            Ok(reply) => return reply.map_err(RequestError::Failed),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(RequestError::Failed(format!(
                    "{LLAMA_SERVER_EXE} への依頼が結果なしで終わりました"
                )));
            }
        }
    }
}

/// 依頼を送り、ストリーミングの応答を読み切る
///
/// # Errors
/// 通信に失敗した、応答の形が違う、または `abandoned` が立って読むのをやめた場合。説明は原文を含まない
fn stream_reply(
    agent: &ureq::Agent,
    url: &str,
    authorization: &str,
    body: &Value,
    abandoned: &AtomicBool,
    streaming: &AtomicBool,
) -> Result<Reply, String> {
    let mut response = agent
        .post(url)
        .header("Authorization", authorization)
        .send_json(body)
        .map_err(|error| format!("{LLAMA_SERVER_EXE} への依頼に失敗しました: {error}"))?;
    // 途中で戻ると `response` が落ち、読み残しのある接続は再利用されずに閉じる
    read_stream(
        BufReader::new(response.body_mut().as_reader()),
        abandoned,
        streaming,
    )
}

/// Server-Sent Events の応答から訳文を組み立てる
///
/// # Errors
/// 読み取りの失敗、サーバーのエラー、形の違い、終了理由が届く前の切断、または `abandoned` が立った場合
/// 1 行でも読めたら `streaming` を立てる
/// 説明は原文を含まない
fn read_stream(
    reader: impl BufRead,
    abandoned: &AtomicBool,
    streaming: &AtomicBool,
) -> Result<Reply, String> {
    let mut text = String::new();
    let mut finish_reason = None;
    for line in reader.lines() {
        if abandoned.load(Ordering::Relaxed) {
            return Err("取り消されたため応答を読むのをやめました".to_owned());
        }
        let line =
            line.map_err(|error| format!("{LLAMA_SERVER_EXE} の応答を読めませんでした: {error}"))?;
        // 最初の 1 行が届けば原文の読み込みは終わっており、切断で推論を止められる
        streaming.store(true, Ordering::Relaxed);
        // エラーの内容は原文を含み得るため、説明に入れない
        if line.starts_with("error:") {
            return Err(format!("{LLAMA_SERVER_EXE} が推論中にエラーを返しました"));
        }
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            break;
        }
        let chunk =
            parse_chunk(data).ok_or_else(|| format!("{LLAMA_SERVER_EXE} の応答の形が違います"))?;
        text.push_str(&chunk.content);
        finish_reason = chunk.finish_reason.or(finish_reason);
    }
    let finish_reason =
        finish_reason.ok_or_else(|| format!("{LLAMA_SERVER_EXE} の応答が途中で切れました"))?;
    Ok(Reply {
        text: text.trim().to_owned(),
        truncated: finish_reason == "length",
    })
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
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::*;
    use crate::test_support::TempDir;

    /// 偽のサーバーが返すストリーミング応答のヘッダー。本文は接続を閉じて終える
    const STREAM_HEAD: &str =
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    /// 偽のサーバーが相手の動きを待つ上限
    const SERVER_WAIT: Duration = Duration::from_secs(10);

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

    /// API キーを付けて依頼し、ストリーミングの応答から訳文を組み立てること
    #[test]
    fn request_translation_sends_key_and_reads_reply() {
        let (base_url, server) = serve_once(|stream| {
            let events = concat!(
                r#"data: {"choices":[{"delta":{"role":"assistant","content":null}}]}"#,
                "\n\n",
                r#"data: {"choices":[{"delta":{"content":" こんにちは"},"finish_reason":null}]}"#,
                "\n\n",
                r#"data: {"choices":[{"delta":{"content":"。 "},"finish_reason":null}]}"#,
                "\n\n",
                r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
                "\n\n",
                "data: [DONE]\n\n",
            );
            write!(stream, "{STREAM_HEAD}{events}").expect("write");
        });

        let reply = request(&base_url, &AtomicBool::new(false)).expect("translate");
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

    /// 応答が始まる前でも、取り消せば待たずに戻ること
    #[test]
    fn request_translation_returns_when_cancelled_before_response() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (release, released) = mpsc::channel::<()>();
        let flag = Arc::clone(&cancel);
        let (base_url, server) = serve_once(move |_stream| {
            // 依頼を受け取ってから取り消し、何も返さずに待たせる
            flag.store(true, Ordering::Relaxed);
            let _ = released.recv_timeout(SERVER_WAIT);
        });

        let started = Instant::now();
        assert_eq!(request(&base_url, &cancel), Err(RequestError::Cancelled));
        assert!(started.elapsed() < SERVER_WAIT);

        drop(release);
        server.join().expect("server");
    }

    /// 訳出の途中で取り消すと、接続を閉じること
    ///
    /// `llama-server` は切断を見て推論をやめる
    #[test]
    fn request_translation_closes_connection_when_cancelled_mid_stream() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let (closed_sender, closed) = mpsc::channel();
        let (base_url, server) = serve_once(move |stream| {
            let event = concat!(r#"data: {"choices":[{"delta":{"content":"あ"}}]}"#, "\n\n");
            write!(stream, "{STREAM_HEAD}").expect("head");
            flag.store(true, Ordering::Relaxed);
            // 生成を続けるサーバーを模し、書き込めなくなるまで送り続ける
            let deadline = Instant::now() + SERVER_WAIT;
            while Instant::now() < deadline {
                if stream.write_all(event.as_bytes()).is_err() {
                    let _ = closed_sender.send(());
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });

        assert_eq!(request(&base_url, &cancel), Err(RequestError::Cancelled));
        closed.recv_timeout(SERVER_WAIT).expect("connection closed");
        server.join().expect("server");
    }

    /// 最初のデータの前に取り消すとサーバーを止め、流れ始めたあとなら止めないこと
    #[test]
    fn request_translation_stops_server_only_before_first_data() {
        let run = |send_first_line: bool| {
            let cancel = Arc::new(AtomicBool::new(false));
            let streaming = Arc::new(AtomicBool::new(false));
            let (release, released) = mpsc::channel::<()>();
            let (base_url, server) = serve_once(move |stream| {
                if send_first_line {
                    let event = concat!(
                        r#"data: {"choices":[{"delta":{"content":"あ"}}]}"#,
                        "

"
                    );
                    write!(stream, "{STREAM_HEAD}{event}").expect("head");
                    stream.flush().expect("flush");
                }
                let _ = released.recv_timeout(SERVER_WAIT);
            });
            // 読み取りスレッドが 1 行読んだこと (読む行がなければ依頼が届いたあと少し置く) を待ってから取り消す
            let canceller = {
                let cancel = Arc::clone(&cancel);
                let streaming = Arc::clone(&streaming);
                thread::spawn(move || {
                    let deadline = Instant::now() + SERVER_WAIT;
                    if send_first_line {
                        while !streaming.load(Ordering::Relaxed) && Instant::now() < deadline {
                            thread::sleep(Duration::from_millis(5));
                        }
                    } else {
                        thread::sleep(Duration::from_millis(200));
                    }
                    cancel.store(true, Ordering::Relaxed);
                })
            };
            let stopped = AtomicBool::new(false);
            let result = request_translation_observed(
                &loopback_agent(),
                &base_url,
                "Bearer secret",
                "Hello.",
                TranslationDirection::EnJa,
                &cancel,
                &|| stopped.store(true, Ordering::Relaxed),
                &streaming,
            );
            assert_eq!(result, Err(RequestError::Cancelled));
            canceller.join().expect("canceller");
            drop(release);
            server.join().expect("server");
            stopped.load(Ordering::Relaxed)
        };
        assert!(run(false));
        assert!(!run(true));
    }

    /// サーバーを止めた直後は稼働中と判定しないこと
    ///
    /// `llama-server` の代わりに、しばらく終わらない `ping.exe` を起動する
    #[test]
    fn stop_waits_until_process_exits() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let ping = Path::new(&root).join("System32").join("PING.EXE");
        let child = Command::new(ping)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn");
        let mut server = LlamaServer {
            child: Mutex::new(child),
            _job: KillOnCloseJob::new().expect("job"),
            stderr: StderrTail::spawn(None),
            base_url: String::new(),
            authorization: String::new(),
            agent: loopback_agent(),
        };
        assert!(server.is_running());

        server.stop();
        assert!(!server.is_running());
    }

    /// 取り消し印が立っていれば依頼を送らないこと
    #[test]
    fn request_translation_skips_when_already_cancelled() {
        // つながらない宛先を使う。送っていれば失敗が返る
        let result = request("http://127.0.0.1:0", &AtomicBool::new(true));
        assert_eq!(result, Err(RequestError::Cancelled));
    }

    /// 出力上限で終わった応答は、切れた訳とすること
    #[test]
    fn read_stream_marks_length_as_truncated() {
        let events = r#"data: {"choices":[{"delta":{"content":"途中"},"finish_reason":"length"}]}"#;
        let reply = read_stream(
            events.as_bytes(),
            &AtomicBool::new(false),
            &AtomicBool::new(false),
        )
        .expect("reply");
        assert_eq!(reply.text, "途中");
        assert!(reply.truncated);
    }

    /// 終了理由の前に切れた応答とエラーの応答は失敗にすること
    #[test]
    fn read_stream_rejects_incomplete_or_error_response() {
        for events in [
            r#"data: {"choices":[{"delta":{"content":"途中"}}]}"#,
            r#"error: {"message":"failed"}"#,
            r#"data: {"error":{"message":"failed"}}"#,
            "",
        ] {
            let result = read_stream(
                events.as_bytes(),
                &AtomicBool::new(false),
                &AtomicBool::new(false),
            );
            assert!(result.is_err(), "{events}");
        }
    }

    /// テスト用の依頼を送る
    fn request(base_url: &str, cancel: &AtomicBool) -> Result<Reply, RequestError> {
        request_translation(
            &loopback_agent(),
            base_url,
            "Bearer secret",
            "Hello.",
            TranslationDirection::EnJa,
            cancel,
            &|| {},
        )
    }

    /// 1 回だけ接続を受け、依頼を読んでから `respond` で応じるサーバーを立てる
    ///
    /// 戻り値は接続先と、受け取った依頼を返すスレッド
    fn serve_once(
        respond: impl FnOnce(&mut TcpStream) + Send + 'static,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let request = read_request(&mut stream);
            respond(&mut stream);
            request
        });
        (format!("http://127.0.0.1:{port}"), server)
    }

    /// ヘッダーと `Content-Length` 分の本文を読む
    fn read_request(stream: &mut TcpStream) -> String {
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
