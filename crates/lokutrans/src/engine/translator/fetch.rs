//! Hugging Face からのモデル取得ワーカー
//!
//! 推論側からの確保要求を直列に処理する

use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use super::{EngineEvent, EngineStatusTone, EventSink, FetchCommand, ModelFetchProgress};
use crate::detect::TranslationDirection;
use crate::error::{Error, ModelError, format_bytes};
use crate::models::{ModelFamily, ensure_model_with_progress, needs_hub_fetch, spec};

// ======================================================================
// 定数
// ======================================================================

/// 取得中に panic したときに利用者へ返す文言
const PANIC_MESSAGE: &str =
    "内部エラーが発生したためモデル取得を中断しました。もう一度お試しください";

// ======================================================================
// ワーカー
// ======================================================================

pub(super) struct FetchWorker {
    pub sink: EventSink,
    pub fetch_cancel: Arc<AtomicBool>,
}

impl FetchWorker {
    pub(super) fn run(&mut self, rx: &Receiver<FetchCommand>) {
        while let Ok(FetchCommand::Ensure {
            family,
            direction,
            force,
            index,
            count,
            reply,
        }) = rx.recv()
        {
            let result = run_and_notify(&self.sink, || {
                self.run_ensure(family, direction, index, count, force)
            });
            let _ = reply.send(result);
        }
    }

    fn run_ensure(
        &self,
        family: ModelFamily,
        direction: TranslationDirection,
        index: u8,
        count: u8,
        force: bool,
    ) -> Result<PathBuf, Error> {
        if needs_hub_fetch(family, direction) || force {
            self.sink.status(
                format!(
                    "{}モデルを取得します ({})…",
                    direction.label(),
                    format_bytes(spec(family, direction).pinned_total_size())
                ),
                EngineStatusTone::Busy,
            );
        }

        let sink = self.sink.clone();
        ensure_model_with_progress(
            family,
            direction,
            force,
            &mut |hub| {
                sink.emit(EngineEvent::FetchProgress(ModelFetchProgress::from_hub(
                    direction, index, count, hub,
                )));
            },
            &self.fetch_cancel,
        )
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 取得処理を実行し、成否にかかわらず終了を知らせる
///
/// 応答を受けた側の処理より先に届くよう、結果を返す前に送る
///
/// # Arguments
/// * `sink` - 終了の送り先
/// * `task` - 取得処理
///
/// # Returns
/// * `Result<PathBuf, Error>` - 取得結果。panic 時は `ModelError::Transient`
fn run_and_notify(
    sink: &EventSink,
    task: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<PathBuf, Error> {
    let result = guard_panic(task);
    sink.emit(EngineEvent::FetchFinished);
    result
}

/// 取得処理を実行し、panic はエラーに変えて応答できるようにする
///
/// 取得スレッドは再起動しないため、panic で止めずに次の依頼を受けられる状態を保つ
///
/// # Arguments
/// * `task` - 取得処理
///
/// # Returns
/// * `Result<PathBuf, Error>` - 取得結果。panic 時は `ModelError::Transient`
fn guard_panic(task: impl FnOnce() -> Result<PathBuf, Error>) -> Result<PathBuf, Error> {
    // panic の位置は panic フックがログへ残す
    panic::catch_unwind(AssertUnwindSafe(task)).unwrap_or_else(|_| {
        log::error!("モデル取得中の panic を捕捉しました。取得スレッドは継続します");
        Err(ModelError::Transient(PANIC_MESSAGE.to_owned()).into())
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// 成功・失敗・panic のいずれでも取得の終了を 1 回知らせること
    #[test]
    fn run_and_notify_reports_finish_for_every_result() {
        let (events, rx) = mpsc::channel();
        let sink = EventSink {
            events,
            on_wake: Arc::new(|| {}),
        };
        let tasks: [fn() -> Result<PathBuf, Error>; 3] = [
            || Ok(PathBuf::from("model")),
            || Err(Error::FetchCancelled),
            || panic!("boom"),
        ];

        for task in tasks {
            let _ = run_and_notify(&sink, task);
            assert_eq!(
                rx.try_iter().collect::<Vec<_>>(),
                vec![EngineEvent::FetchFinished]
            );
        }
    }

    /// panic した取得処理はエラーになり、続く依頼を処理できること
    #[test]
    fn guard_panic_turns_panic_into_error_and_keeps_going() {
        let failed = guard_panic(|| panic!("boom"));
        assert!(matches!(
            failed,
            Err(Error::Model(ModelError::Transient(ref message))) if message == PANIC_MESSAGE
        ));

        // 直後の依頼は通常どおり結果を返す
        let path = PathBuf::from("model");
        let ok = guard_panic(|| Ok(path.clone()));
        assert_eq!(ok.expect("ok"), path);
    }
}
