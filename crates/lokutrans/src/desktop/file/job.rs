//! ファイル翻訳のジョブ
//!
//! 別スレッドでの順次実行・取り消し・進み具合と結果の反映・終了時の確認を扱う

use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread;

use lokutrans::htmlfile::{self};
use lokutrans::models::ModelFamily;
use lokutrans::output::{OutputDestination, OutputSpec};
use lokutrans::pdf::{self};
use lokutrans::resume::{self, ResumeConditions, ResumePolicy, ResumeStart, ResumeStore};
use lokutrans::source::SourceFile;
use lokutrans::textfile::{self};
use lokutrans::wordfile::{self};
use lokutrans::{
    APP_NAME, AppConfig, DirectionMode, Error, Glossary, TranslateError, TranslatorService,
};

use super::inputs::output_dir;
use super::{FileEvent, FileJob, FileKind, FileProgress, FileSession, FileStatus, FileSummary};
use crate::desktop::status::StatusTone;

// ======================================================================
// 定数
// ======================================================================

/// 1 つのファイルの翻訳中に panic したときに利用者へ返す文言
pub(super) const FILE_PANIC_MESSAGE: &str =
    "内部エラーが発生したため、このファイルの翻訳を中断しました";

// ======================================================================
// 型
// ======================================================================

/// 翻訳スレッドの知らせを受け取った結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FilePoll {
    /// 進行中ではない、または出す進み具合がまだ無い
    Idle,
    /// 進行中。値はステータス行へ出す進み具合
    Progress(String),
    /// すべて終わった。結果はステータス行へ出し、`Neutral` 以外は通知する
    Finished {
        /// 全ファイルの結果をまとめた文言
        message: String,
        /// 色
        tone: StatusTone,
    },
}

// ======================================================================
// 操作
// ======================================================================

impl FileSession {
    /// 選んだファイルの翻訳を始める
    ///
    /// 呼び出し側は、ファイルを選んでいることと、テキスト翻訳・モデル再取得・更新の最中でないことを先に確かめる。
    /// 複数のファイルは 1 つずつ順に訳し、失敗したファイルがあっても残りを続ける。
    /// 訳した文は途中経過として残し、`Resume` なら前回の途中経過にある文を推論せずに使う
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `config` - 保存先・出力形式・翻訳方向・beam 幅・モデルを読む設定
    /// * `policy` - 前回の途中経過から続けるか
    /// * `engine` - 翻訳エンジン
    /// * `glossary` - 用語集
    /// * `wake` - 知らせを送るたびに UI スレッドを起こす処理
    ///
    /// # Returns
    /// * `Result<(), String>` - 始められなければ理由 (保存先のフォルダが無い・スレッドを起動できない)
    pub(crate) fn start(
        &mut self,
        config: &AppConfig,
        policy: ResumePolicy,
        engine: &TranslatorService,
        glossary: &Glossary,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        let destination = match output_dir(config)? {
            None => OutputDestination::BesideInput,
            Some(dir) => OutputDestination::Directory(dir.to_path_buf()),
        };
        let batch = Batch {
            inputs: self.inputs.clone(),
            output: OutputSpec {
                destination,
                layout: config.file_layout,
            },
            mode: config.direction,
            beam_size: config.beam_size,
            max_docx_part_bytes: config.max_docx_part_bytes(),
            family: config.model,
            policy,
            resume_dir: resume::default_dir(),
        };

        let (events, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let engine = engine.clone();
        let glossary = glossary.clone();
        let thread_cancel = Arc::clone(&cancel);
        let spawned = thread::Builder::new()
            .name("lokutrans-file".to_owned())
            .spawn(move || run_batch(&batch, &engine, &glossary, &thread_cancel, &events, &wake));
        if let Err(error) = spawned {
            let message = format!("ファイル翻訳のスレッドを起動できませんでした: {error}");
            log::error!("{message}");
            self.results = self
                .inputs
                .iter()
                .map(|_| FileStatus::Failed(message.clone()))
                .collect();
            return Err(message);
        }
        self.job = Some(FileJob {
            cancel,
            events: rx,
            resume: None,
        });
        self.progress = None;
        self.current = 0;
        self.results.clear();
        self.resume_starts.clear();
        self.kept_previous.clear();
        self.cancelling = false;
        Ok(())
    }

    /// 進行中のファイル翻訳を取り消す
    ///
    /// 推論中のバッチ、または書き込み中のページが終わったところで止まる
    /// 複数のファイルでは、保存済みのファイルは残し、進行中と残りのファイルを取り消す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `bool` - 進行中で、取り消しを依頼したなら `true`
    pub(crate) fn cancel(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        job.cancel.store(true, Ordering::Relaxed);
        self.cancelling = true;
        true
    }

    /// ファイル翻訳の途中で終えてよいかを確認する
    ///
    /// 進行中でなければ確認せずに許可する。終えるときは取り消しを依頼し、途中経過を書き出してから抜ける
    /// 保存済みのファイルは残り、進行中と残りのファイルは保存されない
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `bool` - 終えてよいなら `true`。続けるなら `false`
    pub(crate) fn confirm_exit(&mut self) -> bool {
        if !self.is_running() {
            return true;
        }
        if !ask_exit_during_file_job(self.is_batch()) {
            return false;
        }
        self.cancel();
        // 翻訳スレッドが書き出す前にプロセスが終わることがあるため、ここでも書き出す
        if let Some(store) = self.job.as_ref().and_then(|job| job.resume.as_ref()) {
            store.save();
        }
        true
    }

    /// ファイル翻訳スレッドの知らせを受け取る
    ///
    /// すべて終わったら、結果の無い残りのファイルを取り消し (スレッドが落ちたときは失敗) で埋め、
    /// 途中経過が残っているファイルを調べ直す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `FilePoll` - ステータス行へ出すもの
    pub(crate) fn poll(&mut self) -> FilePoll {
        let Some(job) = &self.job else {
            return FilePoll::Idle;
        };
        let mut events = Vec::new();
        let mut finished = false;
        let mut stopped = false;
        loop {
            match job.events.try_recv() {
                Ok(FileEvent::Finished) => {
                    finished = true;
                    break;
                }
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    stopped = true;
                    break;
                }
            }
        }
        for event in events {
            match event {
                FileEvent::Started(index) => {
                    self.current = index;
                    self.progress = None;
                }
                FileEvent::Resume(index, start, store) => {
                    self.resume_starts.insert(index, start);
                    if let Some(job) = &mut self.job {
                        job.resume = Some(store);
                    }
                }
                FileEvent::Progress(progress) => self.progress = Some(progress),
                FileEvent::FileDone(index, result) => self.record_result(index, result),
                FileEvent::Finished => {}
            }
        }
        if finished {
            self.finish(None)
        } else if stopped {
            // スレッドが Finished を送らずに落ちた
            let message = Error::Translate(TranslateError::EngineStopped).to_string();
            self.finish(Some(&message))
        } else if !self.cancelling && self.progress.is_some() {
            FilePoll::Progress(self.label())
        } else {
            FilePoll::Idle
        }
    }

    /// 1 つのファイルの結果を記録する
    fn record_result(&mut self, index: usize, result: Result<FileSummary, Error>) {
        let Some(input) = self.inputs.get(index) else {
            return;
        };
        let status = match result {
            Ok(summary) => FileStatus::Done(summary),
            Err(error) if error.is_cancelled() => FileStatus::Cancelled,
            Err(error) => {
                let message = error.to_string();
                log::warn!(
                    "ファイルの翻訳に失敗しました ({}): {message}",
                    input.display()
                );
                FileStatus::Failed(message)
            }
        };
        // 書き出しは `FileDone` より前に終わっている。今回のファイルの途中経過を開けたときだけ調べる
        if !matches!(status, FileStatus::Done(_))
            && self.resume_starts.contains_key(&index)
            && let Some(store) = self.job.as_ref().and_then(|job| job.resume.as_ref())
            && store.kept_previous()
        {
            self.kept_previous.insert(index);
        }
        // 到着順ではなく `index` の位置へ入れる。先に届いた後ろのファイルとの間は、結果が届くまで取り消しで埋める
        if self.results.len() <= index {
            self.results
                .resize_with(index + 1, || FileStatus::Cancelled);
        }
        self.results[index] = status;
    }

    /// ファイル翻訳を終え、結果をまとめる
    ///
    /// 結果の無い残りのファイルは、`abort` があれば失敗、なければ取り消しとして埋める
    fn finish(&mut self, abort: Option<&str>) -> FilePoll {
        self.job = None;
        self.refresh_resumable();
        self.cancelling = false;
        self.progress = None;
        for _ in self.results.len()..self.inputs.len() {
            self.results
                .push(abort.map_or(FileStatus::Cancelled, |message| {
                    FileStatus::Failed(message.to_owned())
                }));
        }
        let (message, tone) = summarize(&self.results);
        FilePoll::Finished { message, tone }
    }
}

// ======================================================================
// 翻訳スレッド
// ======================================================================

/// スレッドへ渡す、まとめて訳す依頼
struct Batch {
    /// 訳すファイル (この順に 1 つずつ)
    inputs: Vec<PathBuf>,
    /// 保存先と出力形式
    output: OutputSpec,
    /// 方向モード
    mode: DirectionMode,
    /// beam 幅 (途中経過を使える条件に含める)
    beam_size: usize,
    /// Word 文書の部品 1 つを展開してよい上限 (バイト)
    max_docx_part_bytes: u64,
    /// モデルの系統 (途中経過を使える条件に含める)
    family: ModelFamily,
    /// 前回の途中経過から続けるか
    policy: ResumePolicy,
    /// 途中経過を置くフォルダ
    resume_dir: PathBuf,
}

/// ファイルを順に訳し、進み具合と結果を `events` へ送る
///
/// 取り消されたらそのファイルで止め、以降のファイルは始めない
/// 1 つのファイルが失敗しても残りは続ける。最後に `Finished` を送る
/// 保存できたファイルは途中経過を消し、失敗・取り消したファイルは途中経過を書き出して残す
fn run_batch(
    batch: &Batch,
    engine: &TranslatorService,
    glossary: &Glossary,
    cancel: &Arc<AtomicBool>,
    events: &Sender<FileEvent>,
    wake: &dyn Fn(),
) {
    for (index, input) in batch.inputs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let _ = events.send(FileEvent::Started(index));
        wake();
        let report = |progress: FileProgress| {
            let _ = events.send(FileEvent::Progress(progress));
            wake();
        };
        // 1 度だけ読み、途中経過の識別子と翻訳に同じ内容を使う (読んだ後の書き換えで食い違わない)
        let source = match SourceFile::read(input) {
            Ok(source) => source.with_max_part_bytes(batch.max_docx_part_bytes),
            Err(error) => {
                let _ = events.send(FileEvent::FileDone(index, Err(error)));
                wake();
                continue;
            }
        };
        let store = open_resume(batch, glossary, &source);
        let engine = match &store {
            Some((store, start)) => {
                let _ = events.send(FileEvent::Resume(index, *start, store.clone()));
                engine.with_resume(store.clone())
            }
            None => engine.clone(),
        };
        let engine = &engine;
        let result = guard_panic(|| match FileKind::of(input) {
            Some(FileKind::Pdf) => pdf::translate_pdf(
                &source,
                &batch.output,
                engine,
                batch.mode,
                glossary.clone(),
                cancel,
                |progress| report(FileProgress::Pdf(progress)),
            )
            .map(FileSummary::Pdf),
            Some(FileKind::Html(_)) => htmlfile::translate_html_file(
                &source,
                &batch.output,
                engine,
                batch.mode,
                glossary.clone(),
                cancel,
                |progress| report(FileProgress::Text(progress)),
            )
            .map(FileSummary::Text),
            Some(FileKind::Word) => wordfile::translate_word_file(
                &source,
                &batch.output,
                engine,
                batch.mode,
                glossary.clone(),
                cancel,
                |progress| report(FileProgress::Text(progress)),
            )
            .map(FileSummary::Text),
            Some(FileKind::Text) | None => textfile::translate_text_file(
                &source,
                &batch.output,
                engine,
                batch.mode,
                glossary.clone(),
                cancel,
                |progress| report(FileProgress::Text(progress)),
            )
            .map(FileSummary::Text),
        });
        // panic したファイルも訳し終えた文までは途中経過に残し、続きから再開できるようにする
        if let Some((store, _)) = &store {
            if result.is_ok() {
                store.finish();
            } else {
                store.save();
            }
        }
        let cancelled = result.as_ref().is_err_and(Error::is_cancelled);
        let _ = events.send(FileEvent::FileDone(index, result));
        wake();
        if cancelled {
            break;
        }
    }
    let _ = events.send(FileEvent::Finished);
    wake();
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 1 つのファイルの翻訳を実行し、panic はそのファイルの失敗に変える
///
/// panic でスレッドごと止めず、まとめて訳している残りのファイルへ進めるようにする
///
/// # Arguments
/// * `task` - 1 つのファイルの翻訳
///
/// # Returns
/// * `Result<FileSummary, Error>` - 翻訳結果。panic 時は `TranslateError::Inference`
pub(super) fn guard_panic(
    task: impl FnOnce() -> Result<FileSummary, Error>,
) -> Result<FileSummary, Error> {
    // panic の位置は panic フックがログへ残す
    panic::catch_unwind(AssertUnwindSafe(task)).unwrap_or_else(|_| {
        log::error!("ファイル翻訳中の panic を捕捉しました。次のファイルへ進みます");
        Err(TranslateError::Inference(FILE_PANIC_MESSAGE.to_owned()).into())
    })
}

/// 1 つのファイルの途中経過を開く
///
/// 開けないとき (用語集を識別子に含められないなど) は途中経過を使わずに訳す
fn open_resume(
    batch: &Batch,
    glossary: &Glossary,
    input: &SourceFile,
) -> Option<(ResumeStore, ResumeStart)> {
    let conditions = ResumeConditions {
        mode: batch.mode,
        glossary,
        beam_size: batch.beam_size,
        family: batch.family,
    };
    ResumeStore::open(&batch.resume_dir, input, conditions, batch.policy)
        .inspect_err(|error| log::warn!("ファイル翻訳の途中経過を開けませんでした: {error}"))
        .ok()
}

/// 全ファイルの結果を 1 行のステータスと色にまとめる
///
/// 1 つだけなら保存したファイル名や失敗の理由を、複数なら件数を出す
/// 取り消しだけのときは通知しない色 (`Neutral`) にする
pub(super) fn summarize(results: &[FileStatus]) -> (String, StatusTone) {
    let mut done = 0_usize;
    let mut failed = 0_usize;
    let mut cancelled = 0_usize;
    let mut warned = false;
    for result in results {
        match result {
            FileStatus::Done(summary) => {
                done += 1;
                warned |= summary.has_warning();
            }
            FileStatus::Failed(_) => failed += 1,
            FileStatus::Cancelled => cancelled += 1,
        }
    }

    if let [only] = results {
        return match only {
            FileStatus::Done(summary) => {
                let name = summary
                    .outputs()
                    .iter()
                    .filter_map(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("、");
                let tone = if warned {
                    StatusTone::Warn
                } else {
                    StatusTone::Ok
                };
                (format!("翻訳しました: {name}"), tone)
            }
            FileStatus::Failed(message) => (message.clone(), StatusTone::Error),
            FileStatus::Cancelled => (
                "ファイル翻訳を取り消しました".to_owned(),
                StatusTone::Neutral,
            ),
        };
    }

    let message = if cancelled > 0 {
        format!(
            "ファイル翻訳を取り消しました (保存 {done} 件・失敗 {failed} 件・取り消し {cancelled} 件)"
        )
    } else if failed > 0 {
        format!("{done} 件のファイルを翻訳しました (失敗 {failed} 件)")
    } else {
        format!("{done} 件のファイルを翻訳しました")
    };
    let tone = if cancelled > 0 && done == 0 && failed == 0 {
        StatusTone::Neutral
    } else if done == 0 {
        StatusTone::Error
    } else if failed > 0 || cancelled > 0 || warned {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };
    (message, tone)
}

/// ファイル翻訳の途中で終了してよいかを確認ダイアログで尋ねる
///
/// # Arguments
/// * `batch` - 複数のファイルをまとめて訳しているか
///
/// # Returns
/// * `bool` - 「終了する」を選んだときだけ `true`
fn ask_exit_during_file_job(batch: bool) -> bool {
    let scope = if batch {
        "進行中のファイルと残りのファイルは保存されません (保存済みのファイルは残ります)"
    } else {
        "翻訳中のファイルは保存されません"
    };
    let result = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(APP_NAME)
        .set_description(format!(
            "ファイルを翻訳しています。今終了すると、{scope}。\n訳し終えた文は残るため、同じファイルを選んで「続きから再開」を押すと続きから訳せます。\n終了しますか?"
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    result == rfd::MessageDialogResult::Yes
}
