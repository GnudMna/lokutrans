//! `FuguMT` 翻訳エンジン (取得スレッドと推論スレッド)
//!
//! Hugging Face からのモデル確保と `CTranslate2` 推論を別スレッドで進める
//! 常駐中は読み込んだ方向をメモリに残す。方向を切り替えても外さない

mod fetch;
mod infer;
mod segment;
mod token;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::config::DEFAULT_BEAM_SIZE;
use crate::detect::{DirectionMode, TranslationDirection};
use crate::error::{Error, TranslateError, format_bytes};
use crate::glossary::Glossary;
use crate::models::{HubFileProgress, ModelFamily};
use crate::resume::ResumeStore;
use fetch::FetchWorker;
use infer::InferWorker;

pub use token::{count_long_sentences, estimate_spm_tokens};

// ======================================================================
// 定数
// ======================================================================

/// 入力トークン上限。`CTranslate2` の既定に合わせ、超えた分はエンコーダ側で落ちる
const TRANSLATE_MAX_INPUT_LENGTH: usize = 1024;
/// 出力トークン上限。長い 1 文の切り捨てを減らす
const TRANSLATE_MAX_DECODING_LENGTH: usize = 512;
/// これを超える文は読点・カンマ・セミコロンで分けて訳す
///
/// 訳が原文の 2 倍のトークンになっても出力上限に収まる目安
const TRANSLATE_SPLIT_TOKENS: usize = TRANSLATE_MAX_DECODING_LENGTH / 2;
/// 取得待ち中に翻訳取り消しを見る間隔
const FETCH_WAIT_POLL: Duration = Duration::from_millis(50);
/// 段落翻訳の完了待ちで進捗と取り消しを見る間隔
const SEGMENTS_WAIT_POLL: Duration = Duration::from_millis(100);

// ======================================================================
// パブリック型
// ======================================================================

/// 翻訳結果
#[derive(Debug, Clone)]
pub struct TranslationOutput {
    /// 翻訳後の文字列
    pub text: String,
    /// 主に使った方向。方向が混在したときは文書全体の判定を優先する
    pub direction: TranslationDirection,
    /// 文ごとの自動判定で `direction` と違う方向に訳した文の方向 (現れた順。無ければ空)
    pub other_directions: Vec<TranslationDirection>,
    /// 入力または出力の上限で切れた疑いがある文の数
    pub truncated_sentences: usize,
    /// 用語集の指定訳を適用できなかった文の数
    pub glossary_missed_sentences: usize,
    /// URL やメールアドレスが原文のまま残らなかった文の数
    pub changed_literal_sentences: usize,
}

impl TranslationOutput {
    /// 方向の表示名を返す
    ///
    /// 方向が混在したときは、主な方向のあとに次に現れた方向を添え、3 つ以上なら `ほか` を付ける
    ///
    /// # Arguments
    /// * `self` - 翻訳結果
    ///
    /// # Returns
    /// * `String` - `日→英` / `日→英 + 英→日` / `フランス語→日本語 + ドイツ語→日本語 ほか` のような表示
    #[must_use]
    pub fn direction_label(&self) -> String {
        let Some(next) = self.other_directions.first() else {
            return self.direction.label();
        };
        let more = if self.other_directions.len() > 1 {
            " ほか"
        } else {
            ""
        };
        format!("{} + {}{more}", self.direction.label(), next.label())
    }

    /// 主な方向と違う方向に訳した文があるか
    ///
    /// # Arguments
    /// * `self` - 翻訳結果
    ///
    /// # Returns
    /// * `bool` - 方向が混在していれば `true`
    #[must_use]
    pub fn is_mixed(&self) -> bool {
        !self.other_directions.is_empty()
    }

    /// 切り捨てが疑われる文があるか
    ///
    /// # Arguments
    /// * `self` - 翻訳結果
    ///
    /// # Returns
    /// * `bool` - 1 文以上あれば `true`
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated_sentences > 0
    }
}

/// 進行中の翻訳を待つハンドル
///
/// `cancel` で中断できる。`CTranslate2` はバッチの合間で止まり、Hy-MT3 は推論の途中でも止まる
pub struct TranslationJob {
    rx: Receiver<Result<TranslationOutput, Error>>,
    cancel: Arc<AtomicBool>,
}

impl TranslationJob {
    /// 翻訳を止めるよう印を付ける
    ///
    /// `CTranslate2` はいま推論中のバッチを最後まで走らせる。Hy-MT3 は推論の途中でも打ち切る
    ///
    /// # Arguments
    /// * `self` - 進行中の翻訳ハンドル
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// 完了していれば結果を取り出す
    ///
    /// # Arguments
    /// * `self` - 進行中の翻訳ハンドル
    ///
    /// # Returns
    /// * `Result<Result<TranslationOutput, Error>, mpsc::TryRecvError>` - 未完了は `Empty`
    ///
    /// # Errors
    /// ワーカーが切れた場合は `Disconnected`
    pub fn try_recv(&self) -> Result<Result<TranslationOutput, Error>, mpsc::TryRecvError> {
        self.rx.try_recv()
    }
}

/// 段落ごとの翻訳結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentsOutput {
    /// 入力と同じ順の訳。訳す文が無い段落は記号などをそのまま残す
    pub texts: Vec<String>,
    /// 主に使った方向。訳す文が 1 つも無ければ `None`
    pub direction: Option<TranslationDirection>,
    /// 入力または出力の上限で切れた疑いがある文の数
    pub truncated_sentences: usize,
    /// 段落ごとの、用語集の指定訳を適用できなかった文の数 (`texts` と同じ順)
    pub glossary_missed: Vec<usize>,
    /// 段落ごとの、URL やメールアドレスが原文のまま残らなかった文の数 (`texts` と同じ順)
    pub changed_literals: Vec<usize>,
}

/// 段落翻訳の進み具合
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentProgress {
    /// 推論に回した文の数 (いま訳しているバッチの末尾まで)
    pub done: usize,
    /// 全文数
    pub total: usize,
}

/// 進行中の段落翻訳を待つハンドル
///
/// `cancel` で中断できる。`CTranslate2` はバッチの合間で止まり、Hy-MT3 は推論の途中でも止まる
pub struct SegmentsJob {
    rx: Receiver<Result<SegmentsOutput, Error>>,
    progress: Receiver<SegmentProgress>,
    cancel: Arc<AtomicBool>,
}

impl SegmentsJob {
    /// 翻訳を止めるよう印を付ける
    ///
    /// 止まる時点は `TranslationJob::cancel` と同じ
    ///
    /// # Arguments
    /// * `self` - 進行中の段落翻訳ハンドル
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// 届いている進捗のうち最新のものを返す
    ///
    /// # Arguments
    /// * `self` - 進行中の段落翻訳ハンドル
    ///
    /// # Returns
    /// * `Option<SegmentProgress>` - 前回から進捗が無ければ `None`
    #[must_use]
    pub fn latest_progress(&self) -> Option<SegmentProgress> {
        self.progress.try_iter().last()
    }

    /// 完了まで最大 `timeout` 待って結果を取り出す
    ///
    /// # Arguments
    /// * `self` - 進行中の段落翻訳ハンドル
    /// * `timeout` - 待つ上限
    ///
    /// # Returns
    /// * `Result<Result<SegmentsOutput, Error>, RecvTimeoutError>` - 未完了は `Timeout`
    ///
    /// # Errors
    /// 時間内に終わらない場合は `Timeout`、ワーカーが切れた場合は `Disconnected`
    pub fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> Result<Result<SegmentsOutput, Error>, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }
}

/// Hugging Face からのモデル取得進捗
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFetchProgress {
    /// 取得中の方向
    pub direction: TranslationDirection,
    /// 一連の取得における何番目か (1 始まり)
    pub index: u8,
    /// 一連の取得の方向数
    pub count: u8,
    /// いま対象のファイル名
    pub file_name: &'static str,
    /// この方向で書き込み済みのバイト
    pub downloaded: u64,
    /// この方向のピン合計バイト
    pub total: u64,
}

impl ModelFetchProgress {
    pub(super) fn from_hub(
        direction: TranslationDirection,
        index: u8,
        count: u8,
        hub: HubFileProgress,
    ) -> Self {
        Self {
            direction,
            index,
            count,
            file_name: hub.file_name,
            downloaded: hub.downloaded,
            total: hub.total,
        }
    }

    /// 一連取得全体に対するパーセントを返す
    ///
    /// # Arguments
    /// * `self` - 取得進捗
    ///
    /// # Returns
    /// * `u8` - `0` から `100`
    #[must_use]
    pub fn overall_percent(&self) -> u8 {
        let count = u16::from(self.count.max(1));
        let prev = u16::from(self.index.saturating_sub(1));
        let current = u16::from(download_percent(self.downloaded, self.total));
        let total = (prev.saturating_mul(100).saturating_add(current)) / count;
        u8::try_from(total.min(100)).unwrap_or(100)
    }

    /// ステータス行向けの文言を返す
    ///
    /// # Arguments
    /// * `self` - 取得進捗
    ///
    /// # Returns
    /// * `String` - パーセントと容量を含む説明
    #[must_use]
    pub fn status_text(&self) -> String {
        let percent = download_percent(self.downloaded, self.total);
        let done = format_bytes(self.downloaded);
        let total = format_bytes(self.total);
        if self.count > 1 {
            format!(
                "モデル取得 {}/{} · {} {percent}% ({done} / {total}) · {}",
                self.index,
                self.count,
                self.direction.label(),
                self.file_name
            )
        } else {
            format!(
                "{}モデルを取得中 {percent}% ({done} / {total}) · {}",
                self.direction.label(),
                self.file_name
            )
        }
    }
}

/// エンジンが付けるステータスの色
///
/// UI は文言から推測せず、この値を使う
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineStatusTone {
    /// 完了でも失敗でもない知らせ
    Neutral,
    /// 取得・読み込み・翻訳など進行中
    Busy,
    /// 準備完了や再取得完了
    Ok,
}

/// エンジンから UI へ送る状態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    /// 進捗メッセージ。色は `tone` を使う
    Status {
        /// ステータス行の文言
        text: String,
        /// ステータス行の色
        tone: EngineStatusTone,
    },
    /// Hugging Face からのモデル取得進捗
    FetchProgress(ModelFetchProgress),
    /// 取得の依頼 1 件が終わった。成否は問わず、キャッシュ済みで取得しなかった場合も送る
    FetchFinished,
    /// 常駐モデルの準備が終わった
    Ready,
    /// モデル取得をユーザーが取り消した。部分ファイルは残る
    FetchCancelled,
    /// 回復可能なエラー
    Failed(String),
}

impl EngineEvent {
    /// トーン付きのステータスを作る
    ///
    /// # Arguments
    /// * `text` - ステータス行の文言
    /// * `tone` - ステータス行の色
    ///
    /// # Returns
    /// * `Self` - `Status`
    #[must_use]
    pub fn status(text: impl Into<String>, tone: EngineStatusTone) -> Self {
        Self::Status {
            text: text.into(),
            tone,
        }
    }
}

// ======================================================================
// ワーカー間コマンド
// ======================================================================

pub(super) enum FetchCommand {
    Ensure {
        family: ModelFamily,
        direction: TranslationDirection,
        force: bool,
        index: u8,
        count: u8,
        reply: Sender<Result<PathBuf, Error>>,
    },
}

pub(super) enum InferCommand {
    Translate {
        text: String,
        mode: DirectionMode,
        glossary: Glossary,
        cancel: Arc<AtomicBool>,
        reply: Sender<Result<TranslationOutput, Error>>,
    },
    TranslateSegments {
        segments: Vec<String>,
        mode: DirectionMode,
        glossary: Glossary,
        cancel: Arc<AtomicBool>,
        progress: Sender<SegmentProgress>,
        resume: Option<ResumeStore>,
        reply: Sender<Result<SegmentsOutput, Error>>,
    },
    SetResident(bool),
    SetBeamSize(usize),
    /// 取得・読み込みするモデルの系統を切り替える
    SetModel(ModelFamily),
    Refresh,
}

/// 翻訳要求を送るハンドル
#[derive(Clone)]
pub struct TranslatorService {
    infer: Sender<InferCommand>,
    fetch_cancel: Arc<AtomicBool>,
    /// 段落の翻訳で訳を覚え、覚えた訳を使う途中経過
    resume: Option<ResumeStore>,
}

#[derive(Clone)]
pub(super) struct EventSink {
    events: Sender<EngineEvent>,
    on_wake: Arc<dyn Fn() + Send + Sync>,
}

pub(super) struct FetchClient {
    tx: Sender<FetchCommand>,
    /// 取得スレッドと共有する取り消し印
    fetch_cancel: Arc<AtomicBool>,
}

impl TranslatorService {
    /// 取得スレッドと推論スレッドを起動する
    ///
    /// # Arguments
    /// * `resident` - 読み込んだ方向をメモリに残すか
    /// * `events` - UI へ送る状態チャネル
    /// * `wake` - 描画更新を起こすコールバック
    ///
    /// # Returns
    /// * `Result<Self, Error>` - 翻訳要求を送るハンドル
    ///
    /// # Errors
    /// スレッドを生成できない場合
    pub fn start(
        resident: bool,
        events: Sender<EngineEvent>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let (fetch_tx, fetch_rx) = mpsc::channel();
        let (infer_tx, infer_rx) = mpsc::channel();
        let fetch_cancel = Arc::new(AtomicBool::new(false));
        let sink = EventSink {
            events,
            on_wake: Arc::new(wake),
        };

        let mut fetch_worker = FetchWorker {
            sink: sink.clone(),
            fetch_cancel: Arc::clone(&fetch_cancel),
        };
        thread::Builder::new()
            .name("lokutrans-hub".to_owned())
            .spawn(move || fetch_worker.run(&fetch_rx))
            .map_err(|error| {
                TranslateError::StartFailed(format!("取得スレッドを起動できません: {error}"))
            })?;

        let mut infer_worker = InferWorker::new(
            resident,
            DEFAULT_BEAM_SIZE,
            FetchClient {
                tx: fetch_tx,
                fetch_cancel: Arc::clone(&fetch_cancel),
            },
            sink,
            Arc::clone(&fetch_cancel),
        );
        thread::Builder::new()
            .name("lokutrans-mt".to_owned())
            .spawn(move || infer_worker.run(&infer_rx))
            .map_err(|error| {
                TranslateError::StartFailed(format!("翻訳スレッドを起動できません: {error}"))
            })?;

        Ok(Self {
            infer: infer_tx,
            fetch_cancel,
            resume: None,
        })
    }

    /// モデルを使わず、固定の訳し方で応じるハンドルを返す
    ///
    /// 結合テスト用。文ごとに `translate` が返す文字列を訳として使い、取得もモデル読み込みもしない
    /// 判定・分割・用語集・結合の経路は本番と同じ
    ///
    /// # Arguments
    /// * `translate` - 方向と文から訳を作る関数
    ///
    /// # Returns
    /// * `Self` - 翻訳要求を送るハンドル
    ///
    /// # Errors
    /// スレッドを生成できない場合
    #[doc(hidden)]
    pub fn with_stub_translator(
        translate: impl Fn(TranslationDirection, &str) -> String + Send + 'static,
    ) -> Result<Self, Error> {
        let (infer_tx, infer_rx) = mpsc::channel();
        thread::Builder::new()
            .name("lokutrans-mt-stub".to_owned())
            .spawn(move || infer::run_stub(&infer_rx, translate))
            .map_err(|error| {
                TranslateError::StartFailed(format!("翻訳スレッドを起動できません: {error}"))
            })?;
        Ok(Self {
            infer: infer_tx,
            fetch_cancel: Arc::new(AtomicBool::new(false)),
            resume: None,
        })
    }

    /// ワーカー無しのハンドルを返す
    ///
    /// 依頼は `EngineStopped` になる。スレッド起動に失敗したときのフォールバック
    ///
    /// # Returns
    /// * `Self` - 受信側の無いチャネルだけを持つハンドル
    #[must_use]
    pub fn disabled() -> Self {
        let (infer, _) = mpsc::channel();
        Self {
            infer,
            fetch_cancel: Arc::new(AtomicBool::new(false)),
            resume: None,
        }
    }

    /// 段落の翻訳で途中経過を使うハンドルを返す
    ///
    /// 返したハンドルの段落の翻訳は、途中経過にある断片を推論せずに使い、訳した断片を途中経過へ足す
    /// 完了待ちのあいだ一定の間隔で途中経過を書き出す。対話の翻訳には使わない
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `resume` - 使う途中経過
    ///
    /// # Returns
    /// * `Self` - 同じ推論スレッドへ送るハンドル
    #[must_use]
    pub fn with_resume(&self, resume: ResumeStore) -> Self {
        Self {
            resume: Some(resume),
            ..self.clone()
        }
    }

    /// 翻訳を依頼し、完了待ちと取り消し用のハンドルを返す
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `text` - 翻訳する入力
    /// * `mode` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `TranslationJob` - 完了通知と取り消し
    #[must_use]
    pub fn translate(&self, text: String, mode: DirectionMode) -> TranslationJob {
        self.translate_with_glossary(text, mode, Glossary::default())
    }

    /// 用語集を適用して翻訳を依頼し、完了待ちと取り消し用のハンドルを返す
    ///
    /// 自動判定は文ごとに行い、用語集の退避と復元も文ごとの方向で行う
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `text` - 翻訳する入力
    /// * `mode` - ユーザーが選んだ方向モード
    /// * `glossary` - 適用する用語集
    ///
    /// # Returns
    /// * `TranslationJob` - 完了通知と取り消し
    #[must_use]
    pub fn translate_with_glossary(
        &self,
        text: String,
        mode: DirectionMode,
        glossary: Glossary,
    ) -> TranslationJob {
        let (reply, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        if self
            .infer
            .send(InferCommand::Translate {
                text,
                mode,
                glossary,
                cancel: Arc::clone(&cancel),
                reply,
            })
            .is_err()
        {
            let (failed_tx, failed_rx) = mpsc::channel();
            let _ = failed_tx.send(Err(TranslateError::EngineStopped.into()));
            return TranslationJob {
                rx: failed_rx,
                cancel,
            };
        }
        TranslationJob { rx, cancel }
    }

    /// 段落の並びをまとめて訳すよう依頼する
    ///
    /// 段落ごとに行構成を保って訳し、全段落の文を方向ごとにまとめてバッチ推論する
    /// ファイル翻訳のように段落の数が多い入力で、モデルの読み込みを 1 回で済ませる
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `segments` - 訳す段落
    /// * `mode` - ユーザーが選んだ方向モード
    /// * `glossary` - 適用する用語集
    /// * `cancel` - 取り消し印。呼び出し側と共有する
    ///
    /// # Returns
    /// * `SegmentsJob` - 完了・進捗の受け取りと取り消し
    #[must_use]
    pub fn translate_segments(
        &self,
        segments: Vec<String>,
        mode: DirectionMode,
        glossary: Glossary,
        cancel: Arc<AtomicBool>,
    ) -> SegmentsJob {
        let (reply, rx) = mpsc::channel();
        let (progress_tx, progress) = mpsc::channel();
        if self
            .infer
            .send(InferCommand::TranslateSegments {
                segments,
                mode,
                glossary,
                cancel: Arc::clone(&cancel),
                progress: progress_tx,
                resume: self.resume.clone(),
                reply,
            })
            .is_err()
        {
            let (failed_tx, failed_rx) = mpsc::channel();
            let _ = failed_tx.send(Err(TranslateError::EngineStopped.into()));
            return SegmentsJob {
                rx: failed_rx,
                progress,
                cancel,
            };
        }
        SegmentsJob {
            rx,
            progress,
            cancel,
        }
    }

    /// 段落の並びを訳し終えるまで待ち、待つあいだ進捗を渡す
    ///
    /// ファイル翻訳のスレッドから呼ぶ。`cancel` が立つと取り消しになる (止まる時点は `TranslationJob::cancel` と同じ)
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `segments` - 訳す段落
    /// * `mode` - ユーザーが選んだ方向モード
    /// * `glossary` - 適用する用語集
    /// * `cancel` - 取り消し印。呼び出し側と共有する
    /// * `on_progress` - 進み具合を受け取る関数
    ///
    /// # Returns
    /// * `Result<SegmentsOutput, Error>` - 段落ごとの訳
    ///
    /// # Errors
    /// 翻訳に失敗した、取り消した、または推論スレッドが止まっている場合
    pub(crate) fn translate_segments_wait(
        &self,
        segments: Vec<String>,
        mode: DirectionMode,
        glossary: Glossary,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(SegmentProgress),
    ) -> Result<SegmentsOutput, Error> {
        let job = self.translate_segments(segments, mode, glossary, Arc::clone(cancel));
        loop {
            if let Some(progress) = job.latest_progress() {
                on_progress(progress);
            }
            match job.recv_timeout(SEGMENTS_WAIT_POLL) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(resume) = &self.resume {
                        resume.save_if_due();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(TranslateError::EngineStopped.into());
                }
            }
        }
    }

    /// 常駐の ON/OFF を切り替える
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `resident` - 読み込んだ方向をメモリに残すか
    pub fn set_resident(&self, resident: bool) {
        self.send_infer(InferCommand::SetResident(resident));
    }

    /// 推論の beam 幅を切り替える
    ///
    /// 実行中の翻訳はそのまま走り、次の依頼から効く。範囲外は `MIN_BEAM_SIZE` 〜 `MAX_BEAM_SIZE` へ収める
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `beam_size` - beam 幅
    pub fn set_beam_size(&self, beam_size: usize) {
        self.send_infer(InferCommand::SetBeamSize(beam_size));
    }

    /// 翻訳に使うモデルの系統を切り替える
    ///
    /// 実行中の翻訳はそのまま走り、次の依頼から効く。前の系統のモデルはメモリから外す
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    /// * `family` - 英日・日英で使う系統
    pub fn set_model(&self, family: ModelFamily) {
        self.send_infer(InferCommand::SetModel(family));
    }

    /// 固定版モデルを Hugging Face から取り直し、メモリ上の翻訳器を捨てる
    ///
    /// 常駐中に載っていた方向だけ、取り直し後に読み戻す
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    pub fn refresh_models(&self) {
        self.send_infer(InferCommand::Refresh);
    }

    /// 進行中のモデル取得をチャンクの合間で止めるよう印を付ける
    ///
    /// 部分ファイルは残す。再取得で続きから再開できる
    ///
    /// # Arguments
    /// * `self` - 翻訳要求を送るハンドル
    pub fn cancel_fetch(&self) {
        self.fetch_cancel.store(true, Ordering::Relaxed);
    }
}

impl TranslatorService {
    /// 推論スレッドへ命令を送る。スレッドが止まっていて届かなければログに残す
    fn send_infer(&self, command: InferCommand) {
        if self.infer.send(command).is_err() {
            log::warn!("推論スレッドが停止しているため、設定の変更を反映できません");
        }
    }
}

impl EventSink {
    pub(super) fn emit(&self, event: EngineEvent) {
        let _ = self.events.send(event);
        (self.on_wake)();
    }

    pub(super) fn status(&self, text: impl Into<String>, tone: EngineStatusTone) {
        self.emit(EngineEvent::status(text, tone));
    }

    pub(super) fn wake(&self) {
        (self.on_wake)();
    }
}

impl FetchClient {
    /// 取得スレッドにモデルを確保させ、応答を待つ
    ///
    /// 待つあいだに `cancel` が立ったら取得も中止させ、止まるのを待ってから返す。部分ファイルは残る
    pub(super) fn ensure(
        &self,
        family: ModelFamily,
        direction: TranslationDirection,
        force: bool,
        index: u8,
        count: u8,
        cancel: Option<&AtomicBool>,
    ) -> Result<PathBuf, Error> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(FetchCommand::Ensure {
                family,
                direction,
                force,
                index,
                count,
                reply,
            })
            .map_err(|_| TranslateError::EngineStopped)?;
        match recv_result_cancellable(&rx, cancel) {
            Ok(result) => result,
            Err(error) => {
                if error.is_cancelled() {
                    // 取得を残すと後続の依頼が待たされる。次の依頼が印を戻す前に、止まったことを確かめる
                    self.fetch_cancel.store(true, Ordering::Relaxed);
                    let _ = rx.recv();
                }
                Err(error)
            }
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 取り消し印が付いているか
pub(super) fn is_cancel_requested(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// 取得失敗を UI へ出す
///
/// 取り消しとディスク不足はそのまま。それ以外は再取得を促す
pub(super) fn emit_fetch_failed(sink: &EventSink, error: &Error) {
    if error.is_cancelled() {
        sink.emit(EngineEvent::FetchCancelled);
        return;
    }
    if error.is_disk_blocked() {
        sink.emit(EngineEvent::Failed(error.to_string()));
        return;
    }
    sink.emit(EngineEvent::Failed(format!(
        "{error} ネットワークを確認し、「再取得」で続きから再開できます"
    )));
}

/// 取得スレッドからの応答を待ち、取り消し印があれば打ち切る
///
/// 打ち切るのは待ちだけで、取得スレッドの中止は呼び出し側が指示する
///
/// # Arguments
/// * `rx` - 取得結果
/// * `cancel` - 翻訳取り消し。`None` なら応答まで待つ
///
/// # Returns
/// * `Result<T, Error>` - 取得結果。取り消し時は `Cancelled`
///
/// # Errors
/// 取り消し、または取得スレッドが切れた場合
fn recv_result_cancellable<T>(rx: &Receiver<T>, cancel: Option<&AtomicBool>) -> Result<T, Error> {
    let Some(cancel) = cancel else {
        return rx.recv().map_err(|_| TranslateError::EngineStopped.into());
    };
    loop {
        if is_cancel_requested(cancel) {
            return Err(Error::Cancelled);
        }
        match rx.recv_timeout(FETCH_WAIT_POLL) {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(TranslateError::EngineStopped.into());
            }
        }
    }
}

fn download_percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 100;
    }
    // `done * 100` が `u64` を超えても比率を保つため `u128` で計算する
    let percent = u128::from(done) * 100 / u128::from(total);
    u8::try_from(percent.min(100)).unwrap_or(100)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
