//! `translator` のテスト

use super::*;
use crate::detect::Language;

/// 無効化したハンドルへの翻訳はエンジン停止になること
#[test]
fn disabled_service_translate_reports_engine_stopped() {
    let service = TranslatorService::disabled();
    let job = service.translate("hello".to_owned(), DirectionMode::EnJa);
    let result = job.try_recv().expect("ready");
    assert!(matches!(
        result,
        Err(Error::Translate(TranslateError::EngineStopped))
    ));
}

/// 取得進捗の文言にパーセントと方向が含まれること
#[test]
fn fetch_progress_status_includes_percent_and_direction() {
    let progress = ModelFetchProgress {
        direction: TranslationDirection::EnJa,
        index: 1,
        count: 2,
        file_name: "model.bin",
        downloaded: 60,
        total: 120,
    };
    let text = progress.status_text();
    assert!(text.contains("1/2"));
    assert!(text.contains("英→日"));
    assert!(text.contains("50%"));
    assert!(text.contains("model.bin"));
    assert_eq!(progress.overall_percent(), 25);
}

/// バイト表示が KB / MB に分かれること
#[test]
fn format_bytes_switches_unit() {
    assert_eq!(format_bytes(2048), "2 KB");
    assert_eq!(format_bytes(2 * 1024 * 1024), "2 MB");
}

/// 取り消しエラーの表示が固定文言であること
#[test]
fn cancelled_error_has_fixed_message() {
    assert!(Error::Cancelled.is_cancelled());
    assert_eq!(Error::Cancelled.to_string(), "翻訳を取り消しました");
    assert!(Error::FetchCancelled.is_cancelled());
    assert!(Error::FetchCancelled.is_fetch_cancelled());
    assert!(!Error::Cancelled.is_fetch_cancelled());
    assert_eq!(
        Error::FetchCancelled.to_string(),
        "モデル取得を取り消しました"
    );
    assert!(!Error::from(TranslateError::EmptyInput).is_cancelled());
}

/// ステータス色が文言ではなく `tone` で決まること
#[test]
fn engine_status_carries_explicit_tone() {
    let ready = EngineEvent::status("準備完了", EngineStatusTone::Ok);
    let busy = EngineEvent::status("準備完了", EngineStatusTone::Busy);
    assert_eq!(
        ready,
        EngineEvent::Status {
            text: "準備完了".to_owned(),
            tone: EngineStatusTone::Ok,
        }
    );
    assert_ne!(ready, busy);
    assert!(matches!(
        busy,
        EngineEvent::Status {
            tone: EngineStatusTone::Busy,
            ..
        }
    ));
}

/// 取り消し印があれば取得待ちを打ち切ること
#[test]
fn recv_result_cancellable_stops_when_cancelled() {
    let (_tx, rx) = mpsc::channel::<PathBuf>();
    let cancel = AtomicBool::new(true);
    let result = recv_result_cancellable(&rx, Some(&cancel));
    assert!(result.expect_err("cancelled").is_cancelled());
}

/// 応答が来れば取り消しなしで返すこと
#[test]
fn recv_result_cancellable_returns_value() {
    let (tx, rx) = mpsc::channel();
    tx.send(PathBuf::from("models/en-ja")).expect("send");
    let path = recv_result_cancellable(&rx, None).expect("recv");
    assert_eq!(path, PathBuf::from("models/en-ja"));
}

/// 切り捨て件数が 0 のときは `is_truncated` が偽であること
#[test]
fn translation_output_is_truncated_follows_count() {
    let clear = TranslationOutput {
        text: "ok".to_owned(),
        direction: TranslationDirection::JaEn,
        other_directions: Vec::new(),
        truncated_sentences: 0,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
    };
    assert!(!clear.is_truncated());
    let flagged = TranslationOutput {
        text: "cut".to_owned(),
        direction: TranslationDirection::EnJa,
        other_directions: Vec::new(),
        truncated_sentences: 2,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
    };
    assert!(flagged.is_truncated());
}

/// 方向が混在したときだけ表示名に混ざった方向を並べること
#[test]
fn direction_label_lists_both_when_mixed() {
    let mut output = TranslationOutput {
        text: "ok".to_owned(),
        direction: TranslationDirection::JaEn,
        other_directions: Vec::new(),
        truncated_sentences: 0,
        glossary_missed_sentences: 0,
        changed_literal_sentences: 0,
    };
    assert_eq!(output.direction_label(), "日→英");
    output.other_directions = vec![TranslationDirection::EnJa];
    assert_eq!(output.direction_label(), "日→英 + 英→日");

    // 多言語では逆向きではなく実際に混ざった方向を並べ、3 つ以上は「ほか」で省く
    let fr_ja = TranslationDirection::between(Language::Fr, Language::Ja).expect("違う言語");
    let de_ja = TranslationDirection::between(Language::De, Language::Ja).expect("違う言語");
    output.direction = fr_ja;
    output.other_directions = vec![de_ja];
    assert_eq!(
        output.direction_label(),
        "フランス語→日本語 + ドイツ語→日本語"
    );
    output.other_directions = vec![de_ja, TranslationDirection::EnJa];
    assert_eq!(
        output.direction_label(),
        "フランス語→日本語 + ドイツ語→日本語 ほか"
    );
}

use std::sync::atomic::AtomicUsize;

use crate::error::ModelError;

fn progress(index: u8, count: u8, downloaded: u64, total: u64) -> ModelFetchProgress {
    ModelFetchProgress {
        direction: TranslationDirection::JaEn,
        index,
        count,
        file_name: "model.bin",
        downloaded,
        total,
    }
}

/// 受け取ったイベントと起床回数を記録するシンクを作る
fn recording_sink() -> (EventSink, Receiver<EngineEvent>, Arc<AtomicUsize>) {
    let (events, rx) = mpsc::channel();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let sink = EventSink {
        events,
        on_wake: Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }),
    };
    (sink, rx, wakes)
}

/// 全体パーセントが取得順と方向数で積み上がること
#[test]
fn overall_percent_accumulates_over_directions() {
    // 1 方向のみ
    assert_eq!(progress(1, 1, 0, 200).overall_percent(), 0);
    assert_eq!(progress(1, 1, 100, 200).overall_percent(), 50);
    assert_eq!(progress(1, 1, 200, 200).overall_percent(), 100);

    // 2 方向の 2 番目は 50% から始まる
    assert_eq!(progress(2, 2, 0, 200).overall_percent(), 50);
    assert_eq!(progress(2, 2, 200, 200).overall_percent(), 100);
}

/// 異常な進捗値でも 0〜100 に収まること
#[test]
fn overall_percent_clamps_degenerate_values() {
    // 合計 0 は完了扱い
    assert_eq!(progress(1, 1, 0, 0).overall_percent(), 100);
    // 書き込みが合計を超えても 100 で止める
    assert_eq!(progress(1, 1, 500, 200).overall_percent(), 100);
    // 方向数 0 は 1 として扱う
    assert_eq!(progress(1, 0, 100, 200).overall_percent(), 50);
    // 番号が方向数を超えても 100 で止める
    assert_eq!(progress(5, 2, 200, 200).overall_percent(), 100);
    // 巨大なバイト数でも桁あふれしない
    assert_eq!(progress(1, 1, u64::MAX, u64::MAX).overall_percent(), 100);
}

/// 1 方向だけの取得では番号を出さずに方向とファイル名を出すこと
#[test]
fn fetch_progress_status_single_direction_omits_index() {
    let text = progress(1, 1, 1024, 4096).status_text();
    assert_eq!(text, "日→英モデルを取得中 25% (1 KB / 4 KB) · model.bin");
}

/// 取得進捗の変換でハブの値をそのまま写すこと
#[test]
fn from_hub_copies_hub_progress() {
    let hub = HubFileProgress {
        file_name: "config.json",
        downloaded: 10,
        total: 20,
    };
    let converted = ModelFetchProgress::from_hub(TranslationDirection::EnJa, 2, 2, hub);
    assert_eq!(
        converted,
        ModelFetchProgress {
            direction: TranslationDirection::EnJa,
            index: 2,
            count: 2,
            file_name: "config.json",
            downloaded: 10,
            total: 20,
        }
    );
}

/// 取り消しはハンドル側の印に反映されること
#[test]
fn translation_job_cancel_sets_shared_flag() {
    let (_tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let job = TranslationJob {
        rx,
        cancel: Arc::clone(&cancel),
    };
    assert!(matches!(job.try_recv(), Err(mpsc::TryRecvError::Empty)));
    job.cancel();
    assert!(cancel.load(Ordering::Relaxed));
}

/// 取得の取り消し印は取得スレッドと共有されること
#[test]
fn cancel_fetch_marks_shared_fetch_flag() {
    let service = TranslatorService::disabled();
    let shared = Arc::clone(&service.fetch_cancel);
    // ワーカーがいなくても常駐切り替えと再取得の依頼で落ちない
    service.set_resident(false);
    service.refresh_models();
    service.cancel_fetch();
    assert!(shared.load(Ordering::Relaxed));
}

/// 送ったイベントごとに描画更新を起こすこと
#[test]
fn event_sink_emits_and_wakes() {
    let (sink, rx, wakes) = recording_sink();
    sink.status("読み込み中", EngineStatusTone::Busy);
    sink.emit(EngineEvent::Ready);
    sink.wake();

    assert_eq!(
        rx.try_recv().expect("status"),
        EngineEvent::status("読み込み中", EngineStatusTone::Busy)
    );
    assert_eq!(rx.try_recv().expect("ready"), EngineEvent::Ready);
    assert!(rx.try_recv().is_err());
    assert_eq!(wakes.load(Ordering::Relaxed), 3);
}

/// 取得失敗の種類ごとに UI へ出すイベントを変えること
#[test]
fn emit_fetch_failed_distinguishes_cancel_disk_and_network() {
    let (sink, rx, _) = recording_sink();

    // 取り消しは失敗ではなく取り消しイベント
    emit_fetch_failed(&sink, &Error::FetchCancelled);
    assert_eq!(rx.try_recv().expect("cancel"), EngineEvent::FetchCancelled);

    // ディスク不足は再取得を促さない
    let disk: Error = ModelError::InsufficientDisk {
        needed: 2048,
        available: 1024,
        path: PathBuf::from("models"),
    }
    .into();
    let expected = disk.to_string();
    emit_fetch_failed(&sink, &disk);
    assert_eq!(rx.try_recv().expect("disk"), EngineEvent::Failed(expected));

    // 通信失敗は再取得で続きから再開できると案内する
    let network: Error = ModelError::Transient("reset".to_owned()).into();
    emit_fetch_failed(&sink, &network);
    let EngineEvent::Failed(message) = rx.try_recv().expect("network") else {
        panic!("expected Failed");
    };
    assert!(message.starts_with(&network.to_string()), "{message}");
    assert!(
        message.contains("「再取得」で続きから再開できます"),
        "{message}"
    );
}

/// 取得スレッドが切れたらエンジン停止として返すこと
#[test]
fn recv_result_cancellable_reports_disconnect() {
    // 取り消し無しで待つ場合
    let (tx, rx) = mpsc::channel::<PathBuf>();
    drop(tx);
    assert!(matches!(
        recv_result_cancellable(&rx, None),
        Err(Error::Translate(TranslateError::EngineStopped))
    ));

    // 取り消しを見ながら待つ場合
    let (tx, rx) = mpsc::channel::<PathBuf>();
    drop(tx);
    let cancel = AtomicBool::new(false);
    assert!(matches!(
        recv_result_cancellable(&rx, Some(&cancel)),
        Err(Error::Translate(TranslateError::EngineStopped))
    ));
}

/// 取り消しを見ながら待っても、応答が来れば値を返すこと
#[test]
fn recv_result_cancellable_returns_late_value() {
    let (tx, rx) = mpsc::channel();
    let cancel = AtomicBool::new(false);
    let sender = thread::spawn(move || {
        thread::sleep(FETCH_WAIT_POLL * 2);
        tx.send(7u8).expect("send");
    });
    assert_eq!(
        recv_result_cancellable(&rx, Some(&cancel)).expect("recv"),
        7
    );
    sender.join().expect("join");
}

/// 取得スレッドへ依頼を送り、その応答を返すこと
#[test]
fn fetch_client_ensure_forwards_request_and_reply() {
    let (tx, rx) = mpsc::channel();
    let client = FetchClient {
        tx,
        fetch_cancel: Arc::new(AtomicBool::new(false)),
    };
    let worker = thread::spawn(move || {
        let Ok(FetchCommand::Ensure {
            family,
            direction,
            force,
            index,
            count,
            reply,
        }) = rx.recv()
        else {
            panic!("expected Ensure");
        };
        reply
            .send(Ok(PathBuf::from("models/ja-en")))
            .expect("reply");
        (family, direction, force, index, count)
    });

    let path = client
        .ensure(
            ModelFamily::FuguMt,
            TranslationDirection::JaEn,
            true,
            2,
            3,
            None,
        )
        .expect("ensure");
    assert_eq!(path, PathBuf::from("models/ja-en"));
    assert_eq!(
        worker.join().expect("join"),
        (ModelFamily::FuguMt, TranslationDirection::JaEn, true, 2, 3)
    );
}

/// 翻訳を取り消したら取得も中止させ、止まってから返すこと
#[test]
fn fetch_client_ensure_stops_fetch_on_cancel() {
    let (tx, rx) = mpsc::channel();
    let fetch_cancel = Arc::new(AtomicBool::new(false));
    let client = FetchClient {
        tx,
        fetch_cancel: Arc::clone(&fetch_cancel),
    };
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_stopped = Arc::clone(&stopped);
    let worker = thread::spawn(move || {
        let Ok(FetchCommand::Ensure { reply, .. }) = rx.recv() else {
            panic!("expected Ensure");
        };
        // 取得は取り消し印が立つまで終わらない
        while !is_cancel_requested(&fetch_cancel) {
            thread::sleep(FETCH_WAIT_POLL);
        }
        worker_stopped.store(true, Ordering::Relaxed);
        reply.send(Err(Error::FetchCancelled)).expect("reply");
    });

    let cancel = AtomicBool::new(true);
    let error = client
        .ensure(
            ModelFamily::HyMt3,
            TranslationDirection::EnJa,
            false,
            1,
            1,
            Some(&cancel),
        )
        .expect_err("cancelled");
    assert!(matches!(error, Error::Cancelled));
    assert!(stopped.load(Ordering::Relaxed));
    worker.join().expect("join");
}

/// 取得スレッドがいなければエンジン停止を返すこと
#[test]
fn fetch_client_ensure_reports_stopped_worker() {
    let (tx, rx) = mpsc::channel();
    drop(rx);
    let client = FetchClient {
        tx,
        fetch_cancel: Arc::new(AtomicBool::new(false)),
    };
    let error = client
        .ensure(
            ModelFamily::FuguMt,
            TranslationDirection::EnJa,
            false,
            1,
            1,
            None,
        )
        .expect_err("stopped");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::EngineStopped)
    ));
}
