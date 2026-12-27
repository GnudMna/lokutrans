//! 残っている途中経過の一覧の読み直し
//!
//! 一覧は全件を復号して作るため、UI スレッドを止めないよう別スレッドで読む

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use lokutrans::resume::{self, CheckpointInfo};

/// 途中経過の一覧を別スレッドで読む
///
/// 読み込みは同時に 1 つだけ。読んでいる間の依頼はまとめて、終わってからもう一度読む
#[derive(Default)]
pub(crate) struct CheckpointScan {
    /// 進行中の読み込みの結果
    result: Option<Receiver<Vec<CheckpointInfo>>>,
    /// 進行中の読み込みより後に依頼されたフォルダ
    queued: Option<(PathBuf, Wake)>,
}

/// 読み終えたときに呼ぶ起床処理
type Wake = Box<dyn Fn() + Send>;

impl CheckpointScan {
    /// 一覧の読み直しを依頼する
    ///
    /// スレッドを起動できないときは何も読まず、ログに残す
    ///
    /// # Arguments
    /// * `dir` - 途中経過を置くフォルダ
    /// * `wake` - 読み終えたときに呼ぶ起床処理
    pub(crate) fn request(&mut self, dir: PathBuf, wake: impl Fn() + Send + 'static) {
        if self.result.is_some() {
            self.queued = Some((dir, Box::new(wake)));
            return;
        }
        self.spawn(dir, Box::new(wake));
    }

    /// 読み込みが進行中か
    ///
    /// # Returns
    /// * `bool` - 進行中なら `true`
    pub(crate) const fn is_running(&self) -> bool {
        self.result.is_some()
    }

    /// 読み終えた一覧を受け取る
    ///
    /// 後から依頼があれば、古い一覧は捨てて読み直す
    ///
    /// # Returns
    /// * `Option<Vec<CheckpointInfo>>` - 最新の一覧。まだ無ければ `None`
    pub(crate) fn poll(&mut self) -> Option<Vec<CheckpointInfo>> {
        let list = match self.result.as_ref()?.try_recv() {
            Ok(list) => Some(list),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                log::warn!("途中経過の一覧を読むスレッドが結果を返さずに終わりました");
                None
            }
        };
        self.result = None;
        if let Some((dir, wake)) = self.queued.take() {
            self.spawn(dir, wake);
            return None;
        }
        list
    }

    /// 読み込みのスレッドを起動する
    fn spawn(&mut self, dir: PathBuf, wake: Wake) {
        let (sender, receiver) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("checkpoint-scan".to_owned())
            .spawn(move || {
                // 受け手が無いのは終了の途中だけなので、送れなくてもよい
                let _ = sender.send(resume::list_checkpoints(&dir));
                wake();
            });
        match spawned {
            Ok(_) => self.result = Some(receiver),
            Err(error) => log::warn!("途中経過の一覧を読むスレッドを起動できません: {error}"),
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc::Sender;
    use std::time::Duration;

    use super::*;

    /// 起床のたびに `woken` へ知らせる依頼を出す
    fn request(scan: &mut CheckpointScan, dir: &std::path::Path, woken: &Sender<()>) {
        let woken = woken.clone();
        scan.request(dir.to_path_buf(), move || {
            let _ = woken.send(());
        });
    }

    /// 読んでいる間の依頼があれば、古い一覧を捨てて読み直すこと
    #[test]
    fn later_request_replaces_earlier_result() {
        let root = std::env::temp_dir().join(format!("lokutrans-scan-{}", std::process::id()));
        let (first, second) = (root.join("first"), root.join("second"));
        fs::create_dir_all(&first).expect("create first");
        fs::create_dir_all(&second).expect("create second");
        fs::write(second.join("broken.dat"), b"not sealed").expect("write");
        let (woken, wakes) = mpsc::channel();
        let mut scan = CheckpointScan::default();

        request(&mut scan, &first, &woken);
        request(&mut scan, &second, &woken);
        // 1 回目の結果は渡さず、続けて読み直す
        wakes.recv_timeout(Duration::from_secs(10)).expect("wake");
        assert_eq!(scan.poll(), None);
        assert!(scan.is_running());

        wakes.recv_timeout(Duration::from_secs(10)).expect("wake");
        let list = scan.poll().expect("list");
        assert_eq!(list.len(), 1);
        assert!(!scan.is_running());

        fs::remove_dir_all(&root).expect("cleanup");
    }
}
