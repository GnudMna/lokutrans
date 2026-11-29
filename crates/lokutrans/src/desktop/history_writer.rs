//! 履歴の書き込みスレッド
//!
//! 暗号化と原子的な差し替えは遅いディスクで数十ミリ秒以上かかり得るので、UI スレッドでは行わない。
//! 保存待ちは 1 つだけ持ち、書き込み中に溜まった変更は重ねて 1 回にまとめる

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use lokutrans::{Error, HistoryChange};

// ======================================================================
// 型
// ======================================================================

/// 履歴の変更を保存する関数
type SaveFn = dyn Fn(HistoryChange) -> Result<(), Error> + Send + Sync;

/// 書き込みスレッドとの共有キュー
#[derive(Default)]
struct Queue {
    /// 次に書く変更。新しい依頼を重ねてまとめる
    pending: Option<HistoryChange>,
    /// 書き込み側が終了を求められたか
    closed: bool,
    /// 取り出した変更を書いている最中か
    busy: bool,
}

/// キューと待機用の条件変数
struct Shared {
    queue: Mutex<Queue>,
    signal: Condvar,
}

/// 履歴を別スレッドで保存する
///
/// 破棄すると、保存待ちを書き切ってからスレッドを止める。終了時に最後の履歴を失わない
pub(crate) struct HistoryWriter {
    shared: Arc<Shared>,
    save: Arc<SaveFn>,
    failures: Receiver<Error>,
    worker: Option<JoinHandle<()>>,
}

impl HistoryWriter {
    /// 書き込みスレッドを起動する
    ///
    /// スレッドを作れないときは、`submit` の呼び出し元のスレッドで保存する
    ///
    /// # Arguments
    /// * `save` - 履歴の変更を 1 回保存する関数
    /// * `wake` - 保存に失敗したとき UI スレッドを起こす関数
    ///
    /// # Returns
    /// * `Self` - 書き込みスレッドのハンドル
    pub(crate) fn spawn(
        save: impl Fn(HistoryChange) -> Result<(), Error> + Send + Sync + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            signal: Condvar::new(),
        });
        let save: Arc<SaveFn> = Arc::new(save);
        let (failure_tx, failures) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("history-writer".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                let save = Arc::clone(&save);
                move || run_worker(&shared, save.as_ref(), &failure_tx, &wake)
            });
        let worker = match worker {
            Ok(handle) => Some(handle),
            Err(error) => {
                log::warn!("履歴の書き込みスレッドを起動できなかった: {error}");
                None
            }
        };
        Self {
            shared,
            save,
            failures,
            worker,
        }
    }

    /// 履歴の変更の保存を依頼する
    ///
    /// 書き込みスレッドがあれば待たずに戻り、結果は `take_failure` で受け取る。
    /// 書き込み中に溜まった変更は、順に適用した結果と同じ 1 つの変更にまとめる。
    /// スレッドが無いとき (起動失敗・異常終了) はその場で保存し、失敗をそのまま返す
    ///
    /// # Arguments
    /// * `self` - 書き込みスレッドのハンドル
    /// * `change` - 保存する変更
    ///
    /// # Errors
    /// 書き込みスレッドが無く、その場の保存に失敗した場合
    pub(crate) fn submit(&self, change: HistoryChange) -> Result<(), Error> {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            return (self.save)(change);
        }
        {
            let mut queue = lock(&self.shared.queue);
            queue.pending = Some(match queue.pending.take() {
                Some(pending) => pending.merge(change),
                None => change,
            });
        }
        self.shared.signal.notify_all();
        Ok(())
    }

    /// 書き込みスレッドで起きた保存失敗を 1 件取り出す
    ///
    /// # Arguments
    /// * `self` - 書き込みスレッドのハンドル
    ///
    /// # Returns
    /// * `Option<Error>` - 未報告の失敗。無ければ `None`
    pub(crate) fn take_failure(&self) -> Option<Error> {
        self.failures.try_recv().ok()
    }

    /// 保存待ちと書き込み中の分が書き終わるまで待つ
    ///
    /// プロセスが破棄を経ずに終わる場合 (ログオフ・シャットダウン) に、溜まった履歴を失わないために使う。
    /// スレッドは止めず、以降の依頼も受け付ける
    ///
    /// # Arguments
    /// * `self` - 書き込みスレッドのハンドル
    pub(crate) fn flush(&self) {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            return;
        }
        let mut queue = lock(&self.shared.queue);
        while (queue.pending.is_some() || queue.busy) && !queue.closed {
            queue = self
                .shared
                .signal
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for HistoryWriter {
    /// 保存待ちを書き切ってからスレッドを止める
    fn drop(&mut self) {
        lock(&self.shared.queue).closed = true;
        self.shared.signal.notify_all();
        if let Some(handle) = self.worker.take()
            && handle.join().is_err()
        {
            log::warn!("履歴の書き込みスレッドが異常終了していた");
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// ロックを取る。別スレッドの panic で汚染されていても中身を使う
///
/// # Arguments
/// * `mutex` - 取るロック
///
/// # Returns
/// * `MutexGuard<'_, T>` - ガード
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 保存待ちが来るたびに書き、閉じられて待ちが空になったら戻る
///
/// # Arguments
/// * `shared` - 共有キュー
/// * `save` - 履歴の変更を 1 回保存する関数
/// * `failures` - 保存失敗の送り先
/// * `wake` - 失敗を送った後に UI スレッドを起こす関数
fn run_worker(
    shared: &Shared,
    save: &SaveFn,
    failures: &Sender<Error>,
    wake: &(impl Fn() + ?Sized),
) {
    while let Some(change) = next_job(shared) {
        if let Err(error) = save(change)
            && failures.send(error).is_ok()
        {
            wake();
        }
        lock(&shared.queue).busy = false;
        shared.signal.notify_all();
    }
}

/// 次に書く変更を待って取り出す
///
/// # Arguments
/// * `shared` - 共有キュー
///
/// # Returns
/// * `Option<HistoryChange>` - 書く変更。閉じられて待ちも無ければ `None`
fn next_job(shared: &Shared) -> Option<HistoryChange> {
    let mut queue = lock(&shared.queue);
    loop {
        if let Some(change) = queue.pending.take() {
            queue.busy = true;
            return Some(change);
        }
        if queue.closed {
            return None;
        }
        queue = shared
            .signal
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use lokutrans::{History, HistoryEntry, TranslationDirection};

    use super::*;

    /// 件数だけが違う履歴を作る
    fn history_of(count: usize) -> History {
        let mut history = History::default();
        for index in 0..count {
            history.record(
                &format!("in-{index}"),
                &format!("out-{index}"),
                TranslationDirection::EnJa,
            );
        }
        history
    }

    /// 全体を書き直す変更を作る
    fn replace_of(count: usize) -> HistoryChange {
        HistoryChange::Replace(history_of(count))
    }

    /// 1 件足す変更を作る
    fn append_of(input: &str) -> HistoryChange {
        HistoryChange::Append(vec![HistoryEntry {
            input: input.to_owned(),
            output: "訳".to_owned(),
            direction: TranslationDirection::EnJa,
            unix_secs: 1,
        }])
    }

    /// 変更の件数 (全体なら履歴の件数、追記なら足す件数)
    fn size_of(change: &HistoryChange) -> usize {
        match change {
            HistoryChange::Replace(history) => history.entries.len(),
            HistoryChange::Append(entries) => entries.len(),
        }
    }

    /// 保存の完了を待たずに戻り、破棄で書き切ること
    #[test]
    fn submit_returns_before_save_and_drop_drains() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let writer = HistoryWriter::spawn(
            {
                let saved = Arc::clone(&saved);
                move |change| {
                    // 呼び出し側が解放するまで保存を終えない
                    lock(&release_rx).recv().expect("release");
                    lock(&saved).push(size_of(&change));
                    Ok(())
                }
            },
            || {},
        );

        // 保存が止まっていても submit は戻る
        writer.submit(replace_of(1)).expect("submit");
        assert!(lock(&saved).is_empty());

        release_tx.send(()).expect("release");
        drop(writer);
        assert_eq!(*lock(&saved), vec![1]);
    }

    /// 書き込み中に溜まった全体の書き直しは最新の 1 件にまとめること
    #[test]
    fn pending_replacements_collapse_to_latest() {
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let writer = HistoryWriter::spawn(
            {
                let saved = Arc::clone(&saved);
                let calls = Arc::clone(&calls);
                move |change| {
                    // 最初の保存だけ止めて、その間に依頼を溜める
                    if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        started_tx.send(()).expect("started");
                        lock(&release_rx).recv().expect("release");
                    }
                    lock(&saved).push(size_of(&change));
                    Ok(())
                }
            },
            || {},
        );

        writer.submit(replace_of(1)).expect("first");
        started_rx.recv().expect("started");
        writer.submit(replace_of(2)).expect("second");
        writer.submit(replace_of(3)).expect("third");
        release_tx.send(()).expect("release");
        drop(writer);

        // 2 件目は 3 件目に置き換わり、書かれない
        assert_eq!(*lock(&saved), vec![1, 3]);
    }

    /// 書き込み中に溜まった追記は 1 回にまとめ、全体の書き直しへ足した分も失わないこと
    #[test]
    fn pending_appends_are_merged_in_order() {
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let writer = HistoryWriter::spawn(
            {
                let saved = Arc::clone(&saved);
                let calls = Arc::clone(&calls);
                move |change| {
                    if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        started_tx.send(()).expect("started");
                        lock(&release_rx).recv().expect("release");
                    }
                    lock(&saved).push(change);
                    Ok(())
                }
            },
            || {},
        );

        writer.submit(append_of("first")).expect("first");
        started_rx.recv().expect("started");
        writer.submit(append_of("second")).expect("second");
        writer.submit(append_of("third")).expect("third");
        writer.submit(replace_of(1)).expect("replace");
        writer.submit(append_of("fourth")).expect("fourth");
        release_tx.send(()).expect("release");
        drop(writer);

        // 溜まった 4 つは 1 つの全体の書き直しになり、後から足した分も入る
        let saved = lock(&saved);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0], append_of("first"));
        let HistoryChange::Replace(history) = &saved[1] else {
            panic!("replace expected: {:?}", saved[1]);
        };
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].input, "fourth");
        assert_eq!(history.entries[1].input, "in-0");
    }

    /// 保存の失敗を UI スレッドへ返し、起こす関数を呼ぶこと
    #[test]
    fn failure_is_reported_and_wakes_ui() {
        let woken = Arc::new(AtomicUsize::new(0));
        let writer = HistoryWriter::spawn(|_| Err(Error::Io(io::Error::other("disk full"))), {
            let woken = Arc::clone(&woken);
            move || {
                woken.fetch_add(1, Ordering::SeqCst);
            }
        });
        writer.submit(replace_of(1)).expect("submit");

        // 失敗は送信の後に wake が呼ばれるので、受け取ってから破棄して wake の完了を待つ
        let error = writer
            .failures
            .recv_timeout(Duration::from_secs(5))
            .expect("failure");
        assert!(error.to_string().contains("disk full"));
        drop(writer);
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    /// `flush` が保存待ちと書き込み中の分を書き終えてから戻ること
    #[test]
    fn flush_waits_for_pending_saves() {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let writer = HistoryWriter::spawn(
            {
                let saved = Arc::clone(&saved);
                move |change| {
                    // flush が待たずに戻るなら、この間に検証へ進んで失敗する
                    thread::sleep(Duration::from_millis(50));
                    lock(&saved).push(size_of(&change));
                    Ok(())
                }
            },
            || {},
        );

        writer.submit(replace_of(1)).expect("first");
        writer.submit(replace_of(2)).expect("second");
        writer.flush();

        // 破棄を待たずに、依頼した分が書き終わっている
        assert_eq!(lock(&saved).last(), Some(&2));
    }

    /// 書き込みスレッドが無いときはその場で保存し、失敗を返すこと
    #[test]
    fn submit_without_worker_saves_inline() {
        let mut writer =
            HistoryWriter::spawn(|_| Err(Error::Io(io::Error::other("inline"))), || {});
        // スレッドを止めて、起動失敗と同じ状態にする
        lock(&writer.shared.queue).closed = true;
        writer.shared.signal.notify_all();
        writer.worker.take().expect("worker").join().expect("join");

        let error = writer.submit(replace_of(1)).expect_err("inline save");
        assert!(error.to_string().contains("inline"));
    }
}
