//! `infer` のテスト

use ct2rs::Device;

use super::*;
use crate::config::DEFAULT_BEAM_SIZE;

/// CPU では保存形式に依らず int8 を指定すること
#[test]
fn cpu_config_uses_int8() {
    let parallelism = cpu::interactive_parallelism();
    assert_eq!(cpu_config(parallelism).compute_type, ComputeType::INT8);
    assert_eq!(cpu_config(parallelism).device, Device::CPU);
}

/// 複製数の分だけデバイス番号を重ね、複製ごとのスレッド数を渡すこと
#[test]
fn cpu_config_replicates_by_device_indices() {
    let config = cpu_config(Parallelism {
        replicas: 2,
        threads_per_replica: 4,
    });
    assert_eq!(config.device_indices, vec![0, 0]);
    assert_eq!(config.num_threads_per_replica, 4);
    // 対話用は複製しない
    assert_eq!(
        cpu_config(cpu::interactive_parallelism()).device_indices,
        vec![0]
    );
}

/// ファイル翻訳の複製数が 1 か 2 で、スレッドを使い切らないこと
#[test]
fn file_parallelism_never_exceeds_interactive_threads() {
    let interactive = cpu::interactive_parallelism();
    let file = cpu::file_parallelism();
    assert!((1..=2).contains(&file.replicas));
    assert!(file.replicas * file.threads_per_replica <= interactive.threads_per_replica.max(1));
}

/// 推論オプションが `FuguMT` 向けの値であること
#[test]
fn translation_options_use_fugumt_decode() {
    let options = translation_options(DEFAULT_BEAM_SIZE);
    assert_eq!(options.beam_size, DEFAULT_BEAM_SIZE);
    assert!((options.length_penalty - TRANSLATE_LENGTH_PENALTY).abs() < f32::EPSILON);
    assert_eq!(options.no_repeat_ngram_size, TRANSLATE_NO_REPEAT_NGRAM);
    assert_eq!(options.max_input_length, TRANSLATE_MAX_INPUT_LENGTH);
    assert_eq!(options.max_decoding_length, TRANSLATE_MAX_DECODING_LENGTH);
    assert!(options.replace_unknowns);
    assert_eq!(options.max_batch_size, TRANSLATE_BATCH_SENTENCES);
    assert!(matches!(options.batch_type, BatchType::Examples));
    assert_eq!(options.num_hypotheses, 1);
}

/// 推論オプションの beam 幅が引数どおりになること
#[test]
fn translation_options_use_given_beam_size() {
    for beam_size in MIN_BEAM_SIZE..=MAX_BEAM_SIZE {
        assert_eq!(translation_options(beam_size).beam_size, beam_size);
    }
}

// ------------------------------------------------------------------
// ワーカーのコマンド処理
// ------------------------------------------------------------------

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use super::super::FetchCommand;

/// 取得スレッドが受けた依頼 (系統, 方向, 強制, 番号, 方向数)
type SeenFetch = (ModelFamily, TranslationDirection, bool, u8, u8);

/// 用意した応答を順に返す偽の取得スレッドを起動する
///
/// 応答を使い切ったあとの依頼はエンジン停止とする
fn fake_fetch(replies: Vec<Result<PathBuf, Error>>) -> (FetchClient, JoinHandle<Vec<SeenFetch>>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut replies = replies.into_iter();
        let mut seen = Vec::new();
        while let Ok(FetchCommand::Ensure {
            family,
            direction,
            force,
            index,
            count,
            reply,
        }) = rx.recv()
        {
            seen.push((family, direction, force, index, count));
            let next = replies
                .next()
                .unwrap_or_else(|| Err(TranslateError::EngineStopped.into()));
            let _ = reply.send(next);
        }
        seen
    });
    let fetch_cancel = Arc::new(AtomicBool::new(false));
    (FetchClient { tx, fetch_cancel }, handle)
}

/// 偽の取得スレッドにつないだワーカーを作る
fn worker(
    resident: bool,
    fetch: FetchClient,
) -> (InferWorker, mpsc::Receiver<EngineEvent>, Arc<AtomicBool>) {
    let (events, rx) = mpsc::channel();
    let fetch_cancel = Arc::new(AtomicBool::new(false));
    let worker = InferWorker::new(
        resident,
        DEFAULT_BEAM_SIZE,
        fetch,
        EventSink {
            events,
            on_wake: Arc::new(|| {}),
        },
        Arc::clone(&fetch_cancel),
    );
    (worker, rx, fetch_cancel)
}

/// コマンドを流してワーカーを最後まで回し、届いたイベントを返す
fn run_commands(
    mut worker: InferWorker,
    events: &mpsc::Receiver<EngineEvent>,
    commands: Vec<InferCommand>,
) -> Vec<EngineEvent> {
    let (tx, rx) = mpsc::channel();
    for command in commands {
        tx.send(command).expect("send");
    }
    drop(tx);
    worker.run(&rx);
    // ワーカーを落として取得スレッドへの送信口を閉じる
    drop(worker);
    events.try_iter().collect()
}

fn translate_command(
    text: &str,
    mode: DirectionMode,
) -> (
    InferCommand,
    mpsc::Receiver<Result<TranslationOutput, Error>>,
) {
    let (reply, rx) = mpsc::channel();
    let command = InferCommand::Translate {
        text: text.to_owned(),
        mode,
        glossary: Glossary::default(),
        cancel: Arc::new(AtomicBool::new(false)),
        reply,
    };
    (command, rx)
}

fn status(text: &str, tone: EngineStatusTone) -> EngineEvent {
    EngineEvent::status(text, tone)
}

/// 常駐の切り替えをステータスで知らせること
#[test]
fn set_resident_reports_status() {
    let (fetch, fetch_thread) = fake_fetch(Vec::new());
    let (worker, events, _) = worker(false, fetch);

    let seen = run_commands(
        worker,
        &events,
        vec![
            InferCommand::SetResident(true),
            InferCommand::SetResident(false),
        ],
    );
    assert_eq!(
        seen,
        vec![
            status("読み込んだモデルをメモリに残します", EngineStatusTone::Ok),
            status("モデルをメモリから外しました", EngineStatusTone::Neutral),
        ]
    );
    assert_eq!(fetch_thread.join().expect("join").len(), 0);
}

/// beam 幅の切り替えは範囲内へ収めて保持し、ステータスを出さないこと
#[test]
fn set_beam_size_clamps_to_range() {
    let (fetch, fetch_thread) = fake_fetch(Vec::new());
    let (mut worker, events, _) = worker(false, fetch);

    for (given, expected) in [
        (6, 6),
        (0, MIN_BEAM_SIZE),
        (MAX_BEAM_SIZE + 10, MAX_BEAM_SIZE),
    ] {
        // 1 件ずつ回して、直後の値を確かめる
        let (tx, rx) = mpsc::channel();
        tx.send(InferCommand::SetBeamSize(given)).expect("send");
        drop(tx);
        worker.run(&rx);
        assert_eq!(worker.beam_size, expected);
    }
    assert!(events.try_recv().is_err());
    drop(worker);
    assert_eq!(fetch_thread.join().expect("join").len(), 0);
}

/// 系統を切り替えると、次の取得から切り替えた系統を取りに行くこと
///
/// 切り替えだけではステータスを出さない
#[test]
fn set_model_switches_family_for_next_fetch() {
    let (fetch, fetch_thread) = fake_fetch(vec![
        Ok(PathBuf::from("models/quickmt/en-ja")),
        Ok(PathBuf::from("models/quickmt/ja-en")),
    ]);
    let (worker, events, _) = worker(false, fetch);
    assert_eq!(worker.family, ModelFamily::FuguMt);

    let seen = run_commands(
        worker,
        &events,
        vec![
            InferCommand::SetModel(ModelFamily::QuickMt),
            InferCommand::Refresh,
        ],
    );
    assert_eq!(
        seen.first(),
        Some(&status("モデルを再取得しています…", EngineStatusTone::Busy))
    );
    assert_eq!(
        fetch_thread.join().expect("join"),
        vec![
            (ModelFamily::QuickMt, TranslationDirection::EnJa, true, 1, 2),
            (ModelFamily::QuickMt, TranslationDirection::JaEn, true, 2, 2),
        ]
    );
}

/// 再取得は両方向を強制取得し、取り消し印を戻してから完了を知らせること
#[test]
fn refresh_fetches_both_directions_and_reports_ready() {
    let (fetch, fetch_thread) = fake_fetch(vec![
        Ok(PathBuf::from("models/en-ja")),
        Ok(PathBuf::from("models/ja-en")),
    ]);
    let (worker, events, fetch_cancel) = worker(false, fetch);
    // 前回の取り消しが残っていても再取得では解除する
    fetch_cancel.store(true, Ordering::Relaxed);

    let seen = run_commands(worker, &events, vec![InferCommand::Refresh]);
    assert_eq!(
        seen,
        vec![
            status("モデルを再取得しています…", EngineStatusTone::Busy),
            status("モデルを再取得しました", EngineStatusTone::Ok),
            EngineEvent::Ready,
        ]
    );
    assert!(!fetch_cancel.load(Ordering::Relaxed));
    assert_eq!(
        fetch_thread.join().expect("join"),
        vec![
            (ModelFamily::FuguMt, TranslationDirection::EnJa, true, 1, 2),
            (ModelFamily::FuguMt, TranslationDirection::JaEn, true, 2, 2),
        ]
    );
}

/// 再取得の途中で取り消されたら残りの方向を取りに行かないこと
#[test]
fn refresh_stops_after_cancelled_fetch() {
    let (fetch, fetch_thread) = fake_fetch(vec![Err(Error::FetchCancelled)]);
    let (worker, events, _) = worker(true, fetch);

    let seen = run_commands(worker, &events, vec![InferCommand::Refresh]);
    assert_eq!(
        seen,
        vec![
            status("モデルを再取得しています…", EngineStatusTone::Busy),
            EngineEvent::FetchCancelled,
        ]
    );
    assert_eq!(
        fetch_thread.join().expect("join"),
        vec![(ModelFamily::FuguMt, TranslationDirection::EnJa, true, 1, 2)]
    );
}

/// 2 方向目の取得失敗は再取得を促す失敗として知らせること
#[test]
fn refresh_reports_failure_of_second_direction() {
    let (fetch, fetch_thread) = fake_fetch(vec![
        Ok(PathBuf::from("models/en-ja")),
        Err(ModelError::Transient("reset".to_owned()).into()),
    ]);
    let (worker, events, _) = worker(false, fetch);

    let seen = run_commands(worker, &events, vec![InferCommand::Refresh]);
    assert_eq!(seen.len(), 2);
    let EngineEvent::Failed(message) = &seen[1] else {
        panic!("expected Failed, got {:?}", seen[1]);
    };
    assert!(message.contains("再取得"), "{message}");
    assert_eq!(fetch_thread.join().expect("join").len(), 2);
}

/// 空の入力はモデルを用意せずに失敗を返すこと
#[test]
fn translate_empty_input_skips_fetch() {
    let (fetch, fetch_thread) = fake_fetch(Vec::new());
    let (worker, events, _) = worker(true, fetch);
    let (command, reply) = translate_command("   ", DirectionMode::Auto);

    let seen = run_commands(worker, &events, vec![command]);
    assert_eq!(seen, []);
    assert!(matches!(
        reply.try_recv().expect("reply"),
        Err(Error::Translate(TranslateError::EmptyInput))
    ));
    assert_eq!(fetch_thread.join().expect("join").len(), 0);
}

/// 取り消した後の翻訳は取り消し印を戻してから始めること
#[test]
fn translate_clears_stale_fetch_cancel() {
    let (fetch, fetch_thread) = fake_fetch(Vec::new());
    let (worker, events, fetch_cancel) = worker(true, fetch);
    // 前回の取得取り消しが残っている状態
    fetch_cancel.store(true, Ordering::Relaxed);
    let (command, _reply) = translate_command("   ", DirectionMode::Auto);

    run_commands(worker, &events, vec![command]);
    assert!(!fetch_cancel.load(Ordering::Relaxed));
    assert_eq!(fetch_thread.join().expect("join").len(), 0);
}

/// 翻訳中の panic はエラー応答に変え、ワーカーを使い続けられること
#[test]
fn guard_panic_converts_panic_into_inference_error() {
    let (fetch, _fetch_thread) = fake_fetch(Vec::new());
    let (mut worker, _events, _) = worker(true, fetch);

    let error = worker
        .guard_panic::<TranslationOutput>(|_| panic!("boom"))
        .expect_err("panic");
    assert!(
        matches!(error, Error::Translate(TranslateError::Inference(ref message)) if message == PANIC_MESSAGE),
        "{error:?}"
    );

    // panic のあとも次の依頼を処理できる
    let error = worker
        .guard_panic::<TranslationOutput>(|_| Err(TranslateError::EmptyInput.into()))
        .expect_err("empty");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::EmptyInput)
    ));
}

/// モデルを用意できなければ取得の失敗をそのまま返すこと
#[test]
fn translate_returns_fetch_failure() {
    let (fetch, fetch_thread) = fake_fetch(vec![Err(Error::FetchCancelled)]);
    let (worker, events, _) = worker(true, fetch);
    let (command, reply) = translate_command("Hello world.", DirectionMode::EnJa);

    let seen = run_commands(worker, &events, vec![command]);
    assert_eq!(
        seen,
        vec![status(
            "モデルを用意してから翻訳します…",
            EngineStatusTone::Busy
        )]
    );
    assert!(
        reply
            .try_recv()
            .expect("reply")
            .expect_err("fetch")
            .is_fetch_cancelled()
    );
    // 翻訳時は強制せず、1 方向だけ取りに行く
    assert_eq!(
        fetch_thread.join().expect("join"),
        vec![(ModelFamily::FuguMt, TranslationDirection::EnJa, false, 1, 1)]
    );
}

/// 読み込めないモデルは方向付きの読み込み失敗を返すこと
#[test]
fn translate_reports_load_failure_for_invalid_model_dir() {
    let missing = std::env::temp_dir().join("lokutrans-tests-missing-model-dir");
    let (fetch, fetch_thread) = fake_fetch(vec![Ok(missing)]);
    let (worker, events, _) = worker(false, fetch);
    let (command, reply) = translate_command("こんにちは。", DirectionMode::Auto);

    let seen = run_commands(worker, &events, vec![command]);
    assert_eq!(
        seen.last(),
        Some(&status("日→英モデルを読み込み中…", EngineStatusTone::Busy))
    );
    let error = reply.try_recv().expect("reply").expect_err("load");
    assert!(
        matches!(
            error,
            Error::Model(ModelError::LoadFailed {
                direction: TranslationDirection::JaEn,
                ..
            })
        ),
        "{error:?}"
    );
    assert_eq!(fetch_thread.join().expect("join").len(), 1);
}

/// 読み込んでいない方向の推論は未読み込みエラーにすること
#[test]
fn translate_batch_requires_loaded_model() {
    let (fetch, _fetch_thread) = fake_fetch(Vec::new());
    let (mut worker, _events, _) = worker(true, fetch);
    let error = worker
        .translate_batch(TranslationDirection::EnJa, &["Hello."])
        .expect_err("not loaded");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::ModelNotLoaded(TranslationDirection::EnJa))
    ));
    assert!(!worker.is_loaded(TranslationDirection::EnJa));
    assert!(!worker.is_loaded(TranslationDirection::JaEn));
}

/// 読み込んでいない方向のトークン数は見積もりで返すこと
#[test]
fn count_tokens_falls_back_to_estimate_without_model() {
    let (fetch, _fetch_thread) = fake_fetch(Vec::new());
    let (worker, _events, _) = worker(true, fetch);
    let text = "長い文、続き。";
    assert_eq!(
        worker.count_tokens(TranslationDirection::JaEn, text),
        estimate_spm_tokens(text)
    );
}

/// 複数バッチの翻訳だけ進捗を出すこと
#[test]
fn on_progress_reports_only_multi_batch_runs() {
    let (fetch, _fetch_thread) = fake_fetch(Vec::new());
    let (mut worker, events, _) = worker(true, fetch);
    worker.on_progress(0, 1, 1);
    assert!(events.try_recv().is_err());

    worker.on_progress(0, 2, 4);
    assert_eq!(
        events.try_recv().expect("progress"),
        status(&translate_progress_text(0, 2, 4), EngineStatusTone::Busy)
    );
}
