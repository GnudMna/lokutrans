//! 推論ワーカー (`CTranslate2` と `llama-server`)
//!
//! 翻訳器の読み込み・メモリ保持と `CTranslate2` の呼び出しを担う。Hy-MT3 は `llama-server` の子プロセスへ依頼する
//! 判定・分割・バッチ推論・結合の経路は `pipeline` に分け、モックでテストする

mod cpu;
mod llama;
mod pipeline;
mod tokenizer;

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use ct2rs::{BatchType, ComputeType, Config, Tokenizer, TranslationOptions, Translator};

use super::{
    EngineEvent, EngineStatusTone, EventSink, FetchClient, InferCommand, SegmentProgress,
    TRANSLATE_MAX_DECODING_LENGTH, TRANSLATE_MAX_INPUT_LENGTH, TranslationOutput,
    emit_fetch_failed, estimate_spm_tokens,
};
use crate::config::{MAX_BEAM_SIZE, MIN_BEAM_SIZE};
use crate::detect::{DirectionMode, TranslationDirection};
use crate::error::{Error, ModelError, TranslateError};
use crate::glossary::Glossary;
use crate::models::{ModelFamily, TokenizerSpec, spec};
use cpu::Parallelism;
use llama::{LlamaServer, StartError};
use pipeline::{
    Granularity, InferenceBackend, TRANSLATE_BATCH_SENTENCES, run_inference_path,
    run_segments_path, translate_progress_text,
};
use tokenizer::{END_OF_SENTENCE, ModelTokenizer};

type ModelTranslator = Translator<ModelTokenizer>;

// ======================================================================
// 定数
// ======================================================================

/// `Marian` 系でよく使う長さ正規化
const TRANSLATE_LENGTH_PENALTY: f32 = 0.6;
/// 同一 n-gram の繰り返しを抑える
const TRANSLATE_NO_REPEAT_NGRAM: usize = 3;
/// 翻訳中に panic したときに利用者へ返す文言
const PANIC_MESSAGE: &str = "内部エラーが発生したためモデルを解放しました。もう一度お試しください";
/// 推論器がエラーを返したときに利用者へ返す文言
const INFERENCE_FAILED_MESSAGE: &str = "推論エンジンがエラーを返しました";
/// 依頼が途絶えてから、複製したモデルを 1 つへ戻すまでの待ち
///
/// ファイルを続けて訳すときの読み込み直しを避けつつ、次の対話翻訳を待たせない長さにする
const REPLICA_REVERT_IDLE: Duration = Duration::from_secs(5);

// ======================================================================
// 依頼の種類
// ======================================================================

/// 依頼の種類。モデルの並列構成を決める
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Workload {
    /// クリップボードなどの短い入力。1 回で 1 つの作業単位に収まる
    Interactive,
    /// ファイル翻訳。多数の文を、複製したモデルで並列に訳す
    File,
}

impl Workload {
    /// この種類の依頼に使うモデルの並列構成を返す
    fn parallelism(self) -> Parallelism {
        match self {
            Self::Interactive => cpu::interactive_parallelism(),
            Self::File => cpu::file_parallelism(),
        }
    }
}

// ======================================================================
// トークナイザ
// ======================================================================

/// メモリに載せた 1 方向のモデル
///
/// `Translator` はトークナイザを外へ出さないため、数え用に入力側と出力側の `SentencePiece` を別に持つ
pub(super) struct LoadedModel {
    translator: ModelTranslator,
    /// 原文を数えるトークナイザ
    source_counter: ModelTokenizer,
    /// 訳文を数えるトークナイザ
    target_counter: ModelTokenizer,
    /// 読み込み元。並列構成を変えて読み直すときに使う
    path: PathBuf,
    /// トークナイザの読み込み方。並列構成を変えて読み直すときに使う
    tokenizer_spec: TokenizerSpec,
    /// 読み込み時の並列構成。依頼の種類と合わなければ読み直す
    parallelism: Parallelism,
}

impl LoadedModel {
    /// 入力側か出力側のトークナイザで文字列のトークン数を数える
    ///
    /// # Arguments
    /// * `self` - 読み込み済みのモデル
    /// * `text` - 数える文字列
    /// * `output` - 訳文として出力側で数えるなら `true`
    ///
    /// # Returns
    /// * `Option<usize>` - 終端 `</s>` を除いたトークン数。`SentencePiece` が分割に失敗したら `None`
    ///
    /// 失敗の説明は原文を含み得るため捨てる
    fn count_tokens(&self, text: &str, output: bool) -> Option<usize> {
        let counter = if output {
            &self.target_counter
        } else {
            &self.source_counter
        };
        let pieces = counter.encode(text).ok()?;
        Some(
            pieces
                .iter()
                .filter(|piece| piece.as_str() != END_OF_SENTENCE)
                .count(),
        )
    }
}

// ======================================================================
// ワーカー
// ======================================================================

pub(super) struct InferWorker {
    pub resident: bool,
    /// 推論に使う beam 幅。次の依頼から効く
    pub beam_size: usize,
    /// 取得・読み込みするモデルの系統。切り替えると載っているモデルを外す
    pub family: ModelFamily,
    pub en_ja: Option<LoadedModel>,
    pub ja_en: Option<LoadedModel>,
    /// `llama-server` で動かす系統 (Hy-MT3) のサーバー。両方向で 1 つを使う
    llama: Option<LlamaServer>,
    pub fetch: FetchClient,
    pub sink: EventSink,
    pub fetch_cancel: Arc<AtomicBool>,
    /// 段落翻訳中だけ進捗を返す先
    pub segment_progress: Option<Sender<SegmentProgress>>,
    /// 処理中の依頼の種類。モデルを読み込む並列構成を決める
    workload: Workload,
}

impl InferWorker {
    /// ワーカーを作る
    ///
    /// # Arguments
    /// * `resident` - 読み込んだ方向をメモリに残すか
    /// * `beam_size` - 推論に使う beam 幅
    /// * `fetch` - 取得スレッドへの依頼口
    /// * `sink` - UI へ状態を送る先
    /// * `fetch_cancel` - 取得の取り消し印
    ///
    /// # Returns
    /// * `Self` - モデル未読み込みのワーカー
    pub(super) fn new(
        resident: bool,
        beam_size: usize,
        fetch: FetchClient,
        sink: EventSink,
        fetch_cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            resident,
            beam_size,
            family: ModelFamily::default(),
            en_ja: None,
            ja_en: None,
            llama: None,
            fetch,
            sink,
            fetch_cancel,
            segment_progress: None,
            workload: Workload::Interactive,
        }
    }

    pub(super) fn run(&mut self, rx: &Receiver<InferCommand>) {
        while let Some(command) = self.next_command(rx) {
            match command {
                InferCommand::Translate {
                    text,
                    mode,
                    glossary,
                    cancel,
                    reply,
                } => {
                    self.reset_fetch_cancel();
                    let result = self.translate(&text, mode, &glossary, &cancel);
                    let _ = reply.send(result);
                    self.sink.wake();
                }
                InferCommand::TranslateSegments {
                    segments,
                    mode,
                    glossary,
                    cancel,
                    progress,
                    resume,
                    reply,
                } => {
                    self.reset_fetch_cancel();
                    self.segment_progress = Some(progress);
                    self.workload = Workload::File;
                    let result = self.guard_panic(|worker| {
                        run_segments_path(
                            &segments,
                            mode,
                            &glossary,
                            &cancel,
                            resume.as_ref(),
                            worker,
                        )
                    });
                    self.workload = Workload::Interactive;
                    self.segment_progress = None;
                    let _ = reply.send(result);
                    self.sink.wake();
                }
                InferCommand::SetResident(resident) => {
                    self.resident = resident;
                    if resident {
                        self.sink
                            .status("読み込んだモデルをメモリに残します", EngineStatusTone::Ok);
                    } else {
                        self.unload_all();
                        self.sink
                            .status("モデルをメモリから外しました", EngineStatusTone::Neutral);
                    }
                }
                InferCommand::SetBeamSize(beam_size) => {
                    self.beam_size = beam_size.clamp(MIN_BEAM_SIZE, MAX_BEAM_SIZE);
                }
                InferCommand::SetModel(family) => self.set_family(family),
                InferCommand::Refresh => self.refresh(),
            }
        }
    }

    /// 次の依頼を待つ
    ///
    /// 複製したモデルが載っているあいだは、依頼が `REPLICA_REVERT_IDLE` 途絶えたら 1 つへ戻してから待ち直す
    ///
    /// # Arguments
    /// * `self` - ワーカー
    /// * `rx` - 依頼の受信側
    ///
    /// # Returns
    /// * `Option<InferCommand>` - 次の依頼。送信側がすべて閉じたら `None`
    fn next_command(&mut self, rx: &Receiver<InferCommand>) -> Option<InferCommand> {
        loop {
            if !self.has_replicated_model() {
                return rx.recv().ok();
            }
            match rx.recv_timeout(REPLICA_REVERT_IDLE) {
                Ok(command) => return Some(command),
                Err(RecvTimeoutError::Timeout) => self.revert_replicas(),
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// 対話用と複製数の違うモデルが載っているか
    fn has_replicated_model(&self) -> bool {
        let interactive = Workload::Interactive.parallelism().replicas;
        [&self.en_ja, &self.ja_en]
            .into_iter()
            .flatten()
            .any(|model| model.parallelism.replicas != interactive)
    }

    /// 複製したモデルを対話用の 1 つへ読み直し、増えた常駐メモリを戻す
    ///
    /// 次の対話翻訳が読み直しを待たないよう、アイドル中に行う
    /// 読み直せなかった方向は外し、次の依頼で読み込み直す
    fn revert_replicas(&mut self) {
        let parallelism = Workload::Interactive.parallelism();
        for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
            let slot = self.slot(direction);
            if slot
                .as_ref()
                .is_none_or(|model| model.parallelism == parallelism)
            {
                continue;
            }
            let Some(old) = slot.take() else { continue };
            let path = old.path.clone();
            let tokenizer_spec = old.tokenizer_spec;
            // 新旧が同時にメモリへ載らないよう先に外す
            drop(old);
            match load_model(&path, tokenizer_spec, parallelism) {
                Ok(model) => *self.slot(direction) = Some(model),
                Err(error) => log::warn!(
                    "{}モデルを1つへ読み直せませんでした: {error}",
                    direction.label()
                ),
            }
        }
    }

    /// 取得・読み込みする系統を切り替える
    ///
    /// 載っているモデルは前の系統のものなので外し、次の依頼で切り替えた系統を読み込む
    ///
    /// # Arguments
    /// * `self` - ワーカー
    /// * `family` - 切り替え先の系統
    fn set_family(&mut self, family: ModelFamily) {
        if self.family == family {
            return;
        }
        self.family = family;
        self.unload_all();
    }

    /// 載っているモデルをすべて外し、`llama-server` も止める
    fn unload_all(&mut self) {
        self.en_ja = None;
        self.ja_en = None;
        self.llama = None;
    }

    /// 前の取得で立った取り消し印を戻す
    ///
    /// 取り消しは依頼単位の印にするため、翻訳・再取得の開始ごとに呼ぶ
    fn reset_fetch_cancel(&self) {
        self.fetch_cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn refresh(&mut self) {
        let reload_en = self.resident && self.en_ja.is_some();
        let reload_ja = self.resident && self.ja_en.is_some();
        self.reset_fetch_cancel();
        self.unload_all();
        self.sink
            .status("モデルを再取得しています…", EngineStatusTone::Busy);
        if self.family.shares_directions() {
            // 両方向で同じファイルなので 1 回だけ取り直す。サーバーは次の翻訳で起動する
            if let Err(error) = self.fetch_and_load(TranslationDirection::EnJa, 1, 1, true, false) {
                emit_fetch_failed(&self.sink, &error);
                return;
            }
            self.sink
                .status("モデルを再取得しました", EngineStatusTone::Ok);
            self.sink.emit(EngineEvent::Ready);
            return;
        }
        if let Err(error) = self.fetch_and_load(TranslationDirection::EnJa, 1, 2, true, reload_en) {
            emit_fetch_failed(&self.sink, &error);
            return;
        }
        if let Err(error) = self.fetch_and_load(TranslationDirection::JaEn, 2, 2, true, reload_ja) {
            emit_fetch_failed(&self.sink, &error);
            return;
        }
        self.sink
            .status("モデルを再取得しました", EngineStatusTone::Ok);
        self.sink.emit(EngineEvent::Ready);
    }

    fn fetch_and_load(
        &mut self,
        direction: TranslationDirection,
        index: u8,
        count: u8,
        force: bool,
        load: bool,
    ) -> Result<(), Error> {
        let path = self
            .fetch
            .ensure(self.family, direction, force, index, count, None)?;
        if !load {
            return Ok(());
        }
        self.load_from_path(direction, &path)
    }

    /// 指定方向のモデルを入れる枠を返す
    ///
    /// ほかの言語の組は `ensure_loaded` が断るため来ない。来たら英日の枠を返す
    fn slot(&mut self, direction: TranslationDirection) -> &mut Option<LoadedModel> {
        match direction {
            TranslationDirection::JaEn => &mut self.ja_en,
            TranslationDirection::EnJa | TranslationDirection::Other(_) => &mut self.en_ja,
        }
    }

    /// 現在の依頼に合う並列構成で読み込み済みか
    ///
    /// 複製数が違うモデルは使えないため、読み込み済みでも `false`
    fn is_loaded(&self, direction: TranslationDirection) -> bool {
        let loaded = match direction {
            TranslationDirection::EnJa => &self.en_ja,
            TranslationDirection::JaEn => &self.ja_en,
            TranslationDirection::Other(_) => return false,
        };
        let wanted = self.workload.parallelism().replicas;
        loaded
            .as_ref()
            .is_some_and(|model| model.parallelism.replicas == wanted)
    }

    fn load_from_path(
        &mut self,
        direction: TranslationDirection,
        path: &Path,
    ) -> Result<(), Error> {
        if self.is_loaded(direction) {
            return Ok(());
        }
        // 複製数の違うモデルを読み直すときに、新旧が同時にメモリへ載らないよう先に外す
        *self.slot(direction) = None;
        self.sink.status(
            format!("{}モデルを読み込み中…", direction.label()),
            EngineStatusTone::Busy,
        );
        let tokenizer_spec = spec(self.family, direction).tokenizer;
        let model =
            load_model(path, tokenizer_spec, self.workload.parallelism()).map_err(|error| {
                log::error!(
                    "{}モデルの読み込みに失敗しました: {error}",
                    direction.label()
                );
                ModelError::LoadFailed {
                    direction,
                    detail: error,
                }
            })?;
        *self.slot(direction) = Some(model);
        Ok(())
    }

    /// 読み込み済みのトークナイザで数え、数えられなければ見積もる
    ///
    /// # Arguments
    /// * `self` - ワーカー
    /// * `direction` - 使う方向
    /// * `text` - 数える文字列
    /// * `output` - 訳文として出力側で数えるなら `true`
    ///
    /// # Returns
    /// * `usize` - トークン数
    fn count_with(&self, direction: TranslationDirection, text: &str, output: bool) -> usize {
        let Ok(model) = self.loaded_model(direction) else {
            return estimate_spm_tokens(text);
        };
        model.count_tokens(text, output).unwrap_or_else(|| {
            log::warn!("トークン数を数えられず見積もりで代用します");
            estimate_spm_tokens(text)
        })
    }

    fn drop_if_not_resident(&mut self) {
        if !self.resident {
            self.unload_all();
        }
    }

    /// `llama-server` を起動済みにする
    ///
    /// 止まっていたら起動し直す。モデルの GGUF は取得スレッドで確保してから渡す
    ///
    /// # Errors
    /// 取り消し、取得失敗、または起動失敗
    fn ensure_llama(
        &mut self,
        direction: TranslationDirection,
        cancel: &AtomicBool,
    ) -> Result<(), Error> {
        if self.llama.as_mut().is_some_and(LlamaServer::is_running) {
            return Ok(());
        }
        self.llama = None;
        self.sink
            .status("モデルを用意してから翻訳します…", EngineStatusTone::Busy);
        let dir = self
            .fetch
            .ensure(self.family, direction, false, 1, 1, Some(cancel))?;
        let model = dir.join(spec(self.family, direction).model_bin.name);
        self.sink.status(
            format!("{}を起動中…", self.family.label()),
            EngineStatusTone::Busy,
        );
        let threads = Workload::Interactive.parallelism().threads_per_replica;
        match LlamaServer::start(&model, threads, cancel) {
            Ok(server) => {
                self.llama = Some(server);
                Ok(())
            }
            Err(StartError::Cancelled) => Err(Error::Cancelled),
            Err(StartError::Failed(detail)) => {
                log::error!("{}を起動できませんでした: {detail}", self.family.label());
                Err(ModelError::LoadFailed { direction, detail }.into())
            }
        }
    }

    /// 読み込み済みのモデルを返す
    ///
    /// # Arguments
    /// * `self` - ワーカー
    /// * `direction` - 使う方向
    ///
    /// # Returns
    /// * `Result<&LoadedModel, Error>` - メモリ上のモデル
    ///
    /// # Errors
    /// その方向がまだ読み込まれていない場合
    fn loaded_model(&self, direction: TranslationDirection) -> Result<&LoadedModel, Error> {
        match direction {
            TranslationDirection::EnJa => self
                .en_ja
                .as_ref()
                .ok_or_else(|| TranslateError::ModelNotLoaded(TranslationDirection::EnJa).into()),
            TranslationDirection::JaEn => self
                .ja_en
                .as_ref()
                .ok_or_else(|| TranslateError::ModelNotLoaded(TranslationDirection::JaEn).into()),
            TranslationDirection::Other(_) => {
                Err(TranslateError::UnsupportedDirection(direction).into())
            }
        }
    }

    fn translate(
        &mut self,
        text: &str,
        mode: DirectionMode,
        glossary: &Glossary,
        cancel: &AtomicBool,
    ) -> Result<TranslationOutput, Error> {
        self.guard_panic(|worker| run_inference_path(text, mode, glossary, cancel, worker))
    }

    /// 翻訳処理を実行し、panic はエラーに変えて応答できるようにする
    ///
    /// panic したときは途中の状態を信用せず、両方向のモデルを外す
    /// 次の翻訳で読み込み直すため、スレッドは止まらない
    ///
    /// # Arguments
    /// * `self` - ワーカー
    /// * `task` - 翻訳処理
    ///
    /// # Returns
    /// * `Result<T, Error>` - 翻訳結果。panic 時は `TranslateError::Inference`
    fn guard_panic<T>(
        &mut self,
        task: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        // panic の位置は panic フックがログへ残す
        // 中断した処理の状態は、下で外すモデルを除いて参照しない
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| task(self)));
        let result = outcome.unwrap_or_else(|_| {
            log::error!("翻訳中の panic を捕捉しました。モデルを外して継続します");
            self.unload_all();
            Err(TranslateError::Inference(PANIC_MESSAGE.to_owned()).into())
        });
        self.drop_if_not_resident();
        result
    }
}

impl InferenceBackend for InferWorker {
    fn ensure_loaded(
        &mut self,
        direction: TranslationDirection,
        cancel: &AtomicBool,
    ) -> Result<(), Error> {
        if self.family.uses_llama() {
            return self.ensure_llama(direction, cancel);
        }
        if !direction.is_en_ja() {
            return Err(TranslateError::UnsupportedDirection(direction).into());
        }
        if self.is_loaded(direction) {
            return Ok(());
        }
        self.sink
            .status("モデルを用意してから翻訳します…", EngineStatusTone::Busy);
        let path = self
            .fetch
            .ensure(self.family, direction, false, 1, 1, Some(cancel))?;
        self.load_from_path(direction, &path)
    }

    fn translate_batch(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<String>, Error> {
        if self.family.uses_llama() {
            let server = self
                .llama
                .as_ref()
                .ok_or(TranslateError::ModelNotLoaded(direction))?;
            return batch
                .iter()
                .map(|text| {
                    server
                        .translate(text, direction)
                        .map(|reply| reply.text)
                        .map_err(|detail| {
                            log::error!("{detail}");
                            TranslateError::Inference(INFERENCE_FAILED_MESSAGE.to_owned()).into()
                        })
                })
                .collect();
        }
        let model = self.loaded_model(direction)?;
        let options = translation_options(self.beam_size);
        let translated = model
            .translator
            .translate_batch(batch, &options, None)
            // エラー文字列は原文を含み得るため、利用者向けの表示にもログにも使わない
            .map_err(|_| TranslateError::Inference(INFERENCE_FAILED_MESSAGE.to_owned()))?;
        Ok(translated.into_iter().map(|(text, _)| text).collect())
    }

    fn translate_batch_flagged(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<(String, bool)>, Error> {
        if !self.family.uses_llama() {
            return Ok(self
                .translate_batch(direction, batch)?
                .into_iter()
                .map(|text| (text, false))
                .collect());
        }
        let server = self
            .llama
            .as_ref()
            .ok_or(TranslateError::ModelNotLoaded(direction))?;
        batch
            .iter()
            .map(|text| {
                server
                    .translate(text, direction)
                    .map(|reply| (reply.text, reply.truncated))
                    .map_err(|detail| {
                        log::error!("{detail}");
                        TranslateError::Inference(INFERENCE_FAILED_MESSAGE.to_owned()).into()
                    })
            })
            .collect()
    }

    fn reports_truncation(&self) -> bool {
        self.family.uses_llama()
    }

    fn replicas(&self, direction: TranslationDirection) -> usize {
        self.loaded_model(direction)
            .map_or(1, |model| model.parallelism.replicas)
    }

    fn granularity(&self) -> Granularity {
        if self.family.uses_llama() {
            Granularity::Paragraph
        } else {
            Granularity::Sentence
        }
    }

    fn multilingual(&self) -> bool {
        self.family.uses_llama()
    }

    fn count_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.count_with(direction, text, false)
    }

    fn count_output_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.count_with(direction, text, true)
    }

    fn on_progress(&mut self, from: usize, to: usize, total: usize) {
        if let Some(progress) = &self.segment_progress {
            let _ = progress.send(SegmentProgress { done: to, total });
            self.sink.wake();
        }
        if total > 1 {
            self.sink.status(
                translate_progress_text(from, to, total),
                EngineStatusTone::Busy,
            );
        }
    }
}

// ======================================================================
// スタブワーカー
// ======================================================================

/// 固定の訳し方で応答する推論バックエンド
///
/// モデルを読み込まず、文ごとに `translate` が返す文字列を訳として使う
struct StubBackend<F> {
    translate: F,
    /// 段落翻訳中だけ進捗を返す先
    progress: Option<Sender<SegmentProgress>>,
}

impl<F: Fn(TranslationDirection, &str) -> String> InferenceBackend for StubBackend<F> {
    fn ensure_loaded(
        &mut self,
        _direction: TranslationDirection,
        _cancel: &AtomicBool,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn translate_batch(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<String>, Error> {
        Ok(batch
            .iter()
            .map(|sentence| (self.translate)(direction, sentence))
            .collect())
    }

    fn count_tokens(&self, _direction: TranslationDirection, text: &str) -> usize {
        estimate_spm_tokens(text)
    }

    fn on_progress(&mut self, _from: usize, to: usize, total: usize) {
        if let Some(progress) = &self.progress {
            let _ = progress.send(SegmentProgress { done: to, total });
        }
    }
}

/// モデル無しで依頼を捌く
///
/// 翻訳と段落翻訳に `translate` で応じ、常駐の切り替えと取り直しは無視する
/// 送信側がすべて閉じると戻る
///
/// # Arguments
/// * `rx` - 依頼の受信側
/// * `translate` - 方向と文から訳を作る関数
pub(super) fn run_stub(
    rx: &Receiver<InferCommand>,
    translate: impl Fn(TranslationDirection, &str) -> String,
) {
    let mut backend = StubBackend {
        translate,
        progress: None,
    };
    while let Ok(command) = rx.recv() {
        match command {
            InferCommand::Translate {
                text,
                mode,
                glossary,
                cancel,
                reply,
            } => {
                let result = run_inference_path(&text, mode, &glossary, &cancel, &mut backend);
                let _ = reply.send(result);
            }
            InferCommand::TranslateSegments {
                segments,
                mode,
                glossary,
                cancel,
                progress,
                resume,
                reply,
            } => {
                backend.progress = Some(progress);
                let result = run_segments_path(
                    &segments,
                    mode,
                    &glossary,
                    &cancel,
                    resume.as_ref(),
                    &mut backend,
                );
                backend.progress = None;
                let _ = reply.send(result);
            }
            InferCommand::SetResident(_)
            | InferCommand::SetBeamSize(_)
            | InferCommand::SetModel(_)
            | InferCommand::Refresh => {}
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 翻訳器とトークナイザを読み込む
///
/// # Arguments
/// * `path` - モデルのディレクトリ
/// * `tokenizer_spec` - トークナイザの読み込み方
/// * `parallelism` - 複製数と複製ごとのスレッド数
///
/// # Returns
/// * `Result<LoadedModel, String>` - 読み込んだモデル
///
/// # Errors
/// `SentencePiece` または `CTranslate2` の読み込みに失敗した場合
fn load_model(
    path: &Path,
    tokenizer_spec: TokenizerSpec,
    parallelism: Parallelism,
) -> Result<LoadedModel, String> {
    let config = cpu_config(parallelism);
    log::info!(
        "推論の並列構成: 複製 {} x スレッド {} (0 は自動選択)",
        parallelism.replicas,
        parallelism.threads_per_replica
    );
    // `Translator` はトークナイザを外へ出さないため、数え用に別に読み込む
    let translator =
        Translator::with_tokenizer(path, ModelTokenizer::load(path, tokenizer_spec)?, &config)
            .map_err(|error| error.to_string())?;
    let source_counter = ModelTokenizer::load(path, tokenizer_spec)?;
    let target_counter = ModelTokenizer::load_output(path, tokenizer_spec)?;
    Ok(LoadedModel {
        translator,
        source_counter,
        target_counter,
        path: path.to_path_buf(),
        tokenizer_spec,
        parallelism,
    })
}

/// デコード設定を返す
///
/// 値は `FuguMT` (Marian) 向けに選んだもの
///
/// 呼び出し側は複製の数だけ `max_batch_size` 分の文をまとめて渡し、`CTranslate2` が分けて並列に処理する
///
/// # Arguments
/// * `beam_size` - beam 幅
///
/// # Returns
/// * `TranslationOptions<String, String>` - 指定の beam 幅・長さ正規化・繰り返し抑制
fn translation_options(beam_size: usize) -> TranslationOptions<String, String> {
    TranslationOptions {
        beam_size,
        length_penalty: TRANSLATE_LENGTH_PENALTY,
        no_repeat_ngram_size: TRANSLATE_NO_REPEAT_NGRAM,
        max_input_length: TRANSLATE_MAX_INPUT_LENGTH,
        max_decoding_length: TRANSLATE_MAX_DECODING_LENGTH,
        replace_unknowns: true,
        max_batch_size: TRANSLATE_BATCH_SENTENCES,
        batch_type: BatchType::Examples,
        ..TranslationOptions::default()
    }
}

/// CPU 推論用の設定
///
/// 保存形式 (英日 float16 / 日英 float32) に依らず読み込み時に int8 へ量子化する
/// float32 より常駐メモリが少なく速い。float16 の非対応警告も出ない
/// 複製は CPU のデバイス番号を重ねて指定して作る。複製ごとに重みを持つため、複製数の分だけメモリが増える
/// 総スレッド数は P コアの物理コア数に合わせ、複製で等分する (`cpu::file_parallelism`)
///
/// # Arguments
/// * `parallelism` - 複製数と複製ごとのスレッド数
///
/// # Returns
/// * `Config` - int8 量子化の CPU 設定
fn cpu_config(parallelism: Parallelism) -> Config {
    Config {
        compute_type: ComputeType::INT8,
        device_indices: vec![0; parallelism.replicas],
        num_threads_per_replica: parallelism.threads_per_replica,
        ..Config::default()
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
