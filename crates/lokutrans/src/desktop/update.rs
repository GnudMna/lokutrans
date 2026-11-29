//! アプリ本体の更新確認・適用の進行状態とワーカースレッド
//!
//! 確認は別スレッドで行い、結果はチャネルで UI スレッドへ戻す (起床は呼び出し側が渡す)。
//! 適用は更新プログラム (`lokutrans-updater.exe`) を起動し、終了の依頼か更新プログラムの終了を別スレッドで待つ。
//! 結果ごとのステータス文言と通知の要否は `UpdateFeedback` を返す関数に分け、副作用なしで検証する

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use lokutrans::paths;
use lokutrans::update::{
    AvailableUpdate, UpdateCheckOutcome, UpdateCheckSource, UpdateError, UpdaterSession,
    UpdaterSessionEnd, check_for_update, launch_updater,
};

use super::status::StatusTone;

// ======================================================================
// 定数
// ======================================================================

/// 更新の通知の題名
pub(crate) const UPDATE_NOTIFY_TITLE: &str = "Lokutrans の更新";
/// 更新の処理中にもう一度頼まれたときの案内
pub(crate) const UPDATE_ALREADY_RUNNING: &str = "更新処理はすでに実行中です";
/// 確認せずに適用を頼まれたときの案内
pub(crate) const UPDATE_NOT_CHECKED: &str =
    "適用できる更新がありません。先に更新を確認してください";
/// ファイル翻訳中に適用を頼まれたときの案内 (適用後はアプリが終了し、翻訳中のファイルが保存されない)
pub(crate) const UPDATE_BLOCKED_BY_FILE_JOB: &str =
    "ファイルを翻訳しています。完了するか取り消してから更新を適用してください";
/// 更新プログラムが終了を依頼せずに閉じたときの案内 (結果は更新プログラムの画面で伝え済み)
pub(crate) const UPDATER_CLOSED: &str = "更新の画面を閉じました";
/// 更新確認中に panic したときに利用者へ返す文言
const CHECK_PANIC_MESSAGE: &str =
    "内部エラーが発生したため更新の確認を中断しました。もう一度お試しください";

/// 更新プログラムから終了を依頼された後、通常の終了を待つ猶予
///
/// 過ぎても生きていれば強制終了する (ファイルを掴んだままだと更新が進まない)
pub(crate) const EXIT_GRACE: Duration = Duration::from_secs(5);

// ======================================================================
// 型
// ======================================================================

/// 更新確認・適用の進行状態とジョブチャネル
pub(crate) struct UpdateSession {
    /// 設定画面とトレイへ出す進行状態
    pub state: UpdateUiState,
    tx: Sender<UpdateJobResult>,
    rx: Receiver<UpdateJobResult>,
}

/// 設定画面とトレイへ出す更新の進行状態
pub(crate) enum UpdateUiState {
    /// まだ確認していない
    Idle,
    /// 確認中
    Checking,
    /// 更新プログラムで適用している。値は適用を始めた更新 (閉じられたら `Available` へ戻す)
    Applying(AvailableUpdate),
    /// 最新版を使っている
    UpToDate {
        /// 確認した版
        version: String,
    },
    /// 新しい版がある
    Available(AvailableUpdate),
    /// 確認または適用に失敗した。値は理由
    Error(String),
}

/// 設定画面へ見せる更新の進行状態
///
/// 描画に要る分だけを持つので、共有状態へ複製して渡せる
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateSummary {
    /// まだ確認していない
    Idle,
    /// 確認中
    Checking,
    /// 更新プログラムで適用している
    Applying,
    /// 最新版を使っている。値は確認した版
    UpToDate(String),
    /// 新しい版がある。値はその版
    Available(String),
    /// 確認または適用に失敗した。値は理由
    Error(String),
}

/// バックグラウンドの更新ジョブから UI へ戻す結果
pub(crate) enum UpdateJobResult {
    /// 確認が終わった
    Check {
        /// 確認の起動元
        source: UpdateCheckSource,
        /// 確認結果
        outcome: UpdateCheckOutcome,
    },
    /// 更新プログラムとの接続が終わった
    Updater(UpdaterSessionEnd),
}

/// 更新処理の節目でステータス行とトーストへ出す内容
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateFeedback {
    /// ステータス行へ出す文言と色。`None` なら変えない
    pub status: Option<(String, StatusTone)>,
    /// トーストへ出す本文。`None` なら出さない
    pub toast: Option<String>,
}

impl UpdateSession {
    /// 空の更新セッションを返す
    ///
    /// # Returns
    /// * `Self` - 待ちの無い更新状態
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            state: UpdateUiState::Idle,
            tx,
            rx,
        }
    }

    /// 確認または適用の最中か
    ///
    /// # Returns
    /// * `bool` - 処理中なら `true`
    #[must_use]
    pub(crate) const fn busy(&self) -> bool {
        matches!(
            self.state,
            UpdateUiState::Checking | UpdateUiState::Applying(_)
        )
    }

    /// 設定画面へ写す進行状態を返す
    ///
    /// # Returns
    /// * `UpdateSummary` - 描画に要る分だけを写した状態
    #[must_use]
    pub(crate) fn summary(&self) -> UpdateSummary {
        match &self.state {
            UpdateUiState::Idle => UpdateSummary::Idle,
            UpdateUiState::Checking => UpdateSummary::Checking,
            UpdateUiState::Applying(_) => UpdateSummary::Applying,
            UpdateUiState::UpToDate { version } => UpdateSummary::UpToDate(version.clone()),
            UpdateUiState::Available(update) => {
                UpdateSummary::Available(update.latest_version.clone())
            }
            UpdateUiState::Error(message) => UpdateSummary::Error(message.clone()),
        }
    }

    /// 更新の確認をワーカースレッドで始める
    ///
    /// # Arguments
    /// * `source` - 確認の起動元
    /// * `wake` - 結果を送ったあとに UI スレッドを起こす処理
    ///
    /// # Errors
    /// スレッドを起こせない場合。状態は失敗にする
    pub(crate) fn start_check(
        &mut self,
        source: UpdateCheckSource,
        wake: impl FnOnce() + Send + 'static,
    ) -> io::Result<()> {
        let tx = self.tx.clone();
        self.state = UpdateUiState::Checking;
        std::thread::Builder::new()
            .name("lokutrans-update-check".to_owned())
            .spawn(move || {
                let outcome = guard_panic(check_for_update, || UpdateCheckOutcome::Error {
                    message: CHECK_PANIC_MESSAGE.to_owned(),
                });
                let _ = tx.send(UpdateJobResult::Check { source, outcome });
                wake();
            })
            .map(drop)
            .inspect_err(|error| self.state = UpdateUiState::Error(error.to_string()))
    }

    /// 見つかった更新を、更新プログラムを起動して適用する
    ///
    /// 更新プログラムが終了を依頼するか閉じるまで、別スレッドで待つ
    ///
    /// # Arguments
    /// * `launch` - 更新プログラムを起動する処理
    /// * `wake` - 待ちが終わって結果を送ったあとに UI スレッドを起こす処理
    ///
    /// # Returns
    /// * `Result<Option<String>, String>` - 適用を始めた版。確認で見つかった更新が無ければ `None`
    ///
    /// # Errors
    /// 更新プログラムを起動できない、または待機スレッドを起こせない場合は理由を返す。状態は失敗にする
    pub(crate) fn start_apply(
        &mut self,
        launch: impl FnOnce() -> Result<UpdaterSession, UpdateError>,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Option<String>, String> {
        let UpdateUiState::Available(update) = &self.state else {
            return Ok(None);
        };
        let update = update.clone();
        let session = launch().map_err(|error| {
            let message = error.to_string();
            self.state = UpdateUiState::Error(message.clone());
            message
        })?;
        let version = update.latest_version.clone();
        let tx = self.tx.clone();
        self.state = UpdateUiState::Applying(update);
        std::thread::Builder::new()
            .name("lokutrans-updater-wait".to_owned())
            .spawn(move || {
                let end = session.wait();
                let _ = tx.send(UpdateJobResult::Updater(end));
                wake();
            })
            .map(|_| Some(version))
            .map_err(|error| {
                let message = error.to_string();
                self.state = UpdateUiState::Error(message.clone());
                message
            })
    }

    /// 完了したジョブをすべて取り出す
    ///
    /// # Returns
    /// * `Vec<UpdateJobResult>` - 到着済みの結果
    pub(crate) fn drain(&mut self) -> Vec<UpdateJobResult> {
        let mut results = Vec::new();
        while let Ok(result) = self.rx.try_recv() {
            results.push(result);
        }
        results
    }

    /// 確認の結果を状態へ反映する
    ///
    /// # Arguments
    /// * `outcome` - 確認結果
    ///
    /// # Returns
    /// * `Option<String>` - 新しい版があればその版 (トレイの「適用」に出す)。無ければ `None`
    pub(crate) fn finish_check(&mut self, outcome: UpdateCheckOutcome) -> Option<String> {
        match outcome {
            UpdateCheckOutcome::UpToDate { latest_version, .. } => {
                self.state = UpdateUiState::UpToDate {
                    version: latest_version,
                };
                None
            }
            UpdateCheckOutcome::Available(update) => {
                let version = update.latest_version.clone();
                self.state = UpdateUiState::Available(update);
                Some(version)
            }
            UpdateCheckOutcome::Error { message } => {
                self.state = UpdateUiState::Error(message);
                None
            }
        }
    }

    /// 更新プログラムとの接続の終わり方を状態へ反映する
    ///
    /// 終了を依頼されたら適用中のまま終える。閉じられたら、もう一度適用できるよう `Available` へ戻す
    ///
    /// # Arguments
    /// * `end` - 接続の終わり方
    ///
    /// # Returns
    /// * `bool` - アプリを終了するなら `true`
    pub(crate) fn finish_apply(&mut self, end: UpdaterSessionEnd) -> bool {
        match end {
            UpdaterSessionEnd::ExitRequested => true,
            UpdaterSessionEnd::UpdaterClosed => {
                let state = std::mem::replace(&mut self.state, UpdateUiState::Idle);
                self.state = match state {
                    UpdateUiState::Applying(update) => UpdateUiState::Available(update),
                    other => other,
                };
                false
            }
        }
    }
}

impl UpdateSummary {
    /// 確認または適用の最中か
    ///
    /// # Returns
    /// * `bool` - 処理中なら `true`
    #[must_use]
    pub(crate) const fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Applying)
    }
}

// ======================================================================
// 更新プログラムの起動
// ======================================================================

/// 実行フォルダの更新プログラムを起動する
///
/// 更新プログラムのログはアプリのログと同じフォルダへ出す
///
/// # Returns
/// * `Result<UpdaterSession, UpdateError>` - 起動した更新プログラムとの接続
///
/// # Errors
/// 実行フォルダを特定できない、または更新プログラムを起動できない場合
pub(crate) fn launch_installed_updater() -> Result<UpdaterSession, UpdateError> {
    let exe = std::env::current_exe().map_err(|error| {
        log::warn!("実行ファイルの場所を特定できない: {error}");
        UpdateError::ExePath
    })?;
    let install_dir = exe.parent().ok_or(UpdateError::ExeDir)?;
    let log_dir = paths::log_file()
        .parent()
        .map_or_else(paths::data_dir, PathBuf::from);
    launch_updater(install_dir, &log_dir)
}

// ======================================================================
// panic の捕捉
// ======================================================================

/// 更新処理を実行し、panic は失敗の結果に変えて UI へ返せるようにする
///
/// 結果を送らずにスレッドが終わると、UI が処理中のまま戻らず、更新もファイル翻訳も始められなくなる
///
/// # Arguments
/// * `task` - 更新の確認
/// * `on_panic` - panic したときに返す失敗の結果
///
/// # Returns
/// * `T` - 処理の結果。panic 時は `on_panic` の結果
fn guard_panic<T>(task: impl FnOnce() -> T, on_panic: impl FnOnce() -> T) -> T {
    // panic の位置は panic フックがログへ残す
    panic::catch_unwind(AssertUnwindSafe(task)).unwrap_or_else(|_| {
        log::error!("更新処理中の panic を捕捉しました");
        on_panic()
    })
}

// ======================================================================
// 終了の保証
// ======================================================================

/// 猶予のあいだ待ち、まだ生きていればプロセスを終える
///
/// 通常の終了が間に合えばここへ来る前にプロセスが消える
///
/// # Arguments
/// * `grace` - 通常の終了を待つ時間
pub(crate) fn force_exit_after(grace: Duration) {
    std::thread::sleep(grace);
    log::warn!("更新のための終了が {grace:?} 内に済まなかったため、強制終了する");
    std::process::exit(0);
}

// ======================================================================
// 文言の判定
// ======================================================================

/// 更新処理中に確認を求められたときの知らせを返す
///
/// トレイからはトーストだけ、ウィンドウからはステータスだけ、起動時は何も出さない
///
/// # Arguments
/// * `source` - 確認の起動元
///
/// # Returns
/// * `UpdateFeedback` - 出す内容
pub(crate) fn check_busy_feedback(source: UpdateCheckSource) -> UpdateFeedback {
    match source {
        UpdateCheckSource::Tray => UpdateFeedback {
            status: None,
            toast: Some(UPDATE_ALREADY_RUNNING.to_owned()),
        },
        UpdateCheckSource::Window => UpdateFeedback {
            status: Some((UPDATE_ALREADY_RUNNING.to_owned(), StatusTone::Busy)),
            toast: None,
        },
        UpdateCheckSource::Startup => UpdateFeedback {
            status: None,
            toast: None,
        },
    }
}

/// 更新確認の結果に応じた知らせを返す
///
/// トーストはトレイからの確認と、起動時に新版が見つかったときだけ出す
///
/// # Arguments
/// * `source` - 確認の起動元
/// * `outcome` - 確認結果
///
/// # Returns
/// * `UpdateFeedback` - 出す内容
pub(crate) fn check_finished_feedback(
    source: UpdateCheckSource,
    outcome: &UpdateCheckOutcome,
) -> UpdateFeedback {
    let (message, tone, toast) = match outcome {
        UpdateCheckOutcome::UpToDate { latest_version, .. } => (
            format!("最新版です (v{latest_version})"),
            StatusTone::Ok,
            matches!(source, UpdateCheckSource::Tray),
        ),
        UpdateCheckOutcome::Available(update) => (
            format!(
                "v{} が利用可能です。設定またはトレイから適用できます",
                update.latest_version
            ),
            StatusTone::Ok,
            matches!(source, UpdateCheckSource::Tray | UpdateCheckSource::Startup),
        ),
        UpdateCheckOutcome::Error { message } => (
            message.clone(),
            StatusTone::Error,
            matches!(source, UpdateCheckSource::Tray),
        ),
    };
    UpdateFeedback {
        toast: toast.then(|| message.clone()),
        status: Some((message, tone)),
    }
}

/// 更新プログラムを起動できたときの知らせを返す
///
/// 進み具合は更新プログラムの画面に出るため、トーストは出さない
///
/// # Arguments
/// * `version` - 適用する版
///
/// # Returns
/// * `UpdateFeedback` - 出す内容
pub(crate) fn apply_started_feedback(version: &str) -> UpdateFeedback {
    UpdateFeedback {
        status: Some((
            format!("更新の画面で v{version} を適用しています…"),
            StatusTone::Busy,
        )),
        toast: None,
    }
}

/// 更新プログラムを起動できなかったときの知らせを返す
///
/// # Arguments
/// * `message` - 理由
///
/// # Returns
/// * `UpdateFeedback` - 出す内容
pub(crate) fn apply_failed_feedback(message: &str) -> UpdateFeedback {
    UpdateFeedback {
        status: Some((message.to_owned(), StatusTone::Error)),
        toast: Some(message.to_owned()),
    }
}

/// 更新プログラムとの接続が終わったときの知らせを返す
///
/// 結果は更新プログラムの画面で伝えるため、トーストは出さない
///
/// # Arguments
/// * `end` - 接続の終わり方
///
/// # Returns
/// * `UpdateFeedback` - 出す内容
pub(crate) fn updater_finished_feedback(end: UpdaterSessionEnd) -> UpdateFeedback {
    let status = match end {
        UpdaterSessionEnd::ExitRequested => ("更新のため終了します".to_owned(), StatusTone::Busy),
        UpdaterSessionEnd::UpdaterClosed => (UPDATER_CLOSED.to_owned(), StatusTone::Neutral),
    };
    UpdateFeedback {
        status: Some(status),
        toast: None,
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn available(version: &str) -> AvailableUpdate {
        AvailableUpdate {
            current_version: "0.1.0".to_owned(),
            latest_version: version.to_owned(),
            tag: format!("v{version}"),
            asset_name: format!("lokutrans-{version}-x86_64.msi"),
            size: 1,
            sha256: "a".repeat(64),
        }
    }

    fn feedback(text: &str, tone: StatusTone, toast: bool) -> UpdateFeedback {
        UpdateFeedback {
            status: Some((text.to_owned(), tone)),
            toast: toast.then(|| text.to_owned()),
        }
    }

    const SOURCES: [UpdateCheckSource; 3] = [
        UpdateCheckSource::Window,
        UpdateCheckSource::Tray,
        UpdateCheckSource::Startup,
    ];

    /// 更新確認の panic は失敗の結果になり、UI が確認中のまま残らないこと
    #[test]
    fn guard_panic_turns_check_panic_into_error() {
        let outcome = guard_panic(
            || -> UpdateCheckOutcome { panic!("boom") },
            || UpdateCheckOutcome::Error {
                message: CHECK_PANIC_MESSAGE.to_owned(),
            },
        );
        assert!(matches!(
            outcome,
            UpdateCheckOutcome::Error { ref message } if message == CHECK_PANIC_MESSAGE
        ));
    }

    /// panic しなければ処理の結果をそのまま返すこと
    #[test]
    fn guard_panic_passes_through_result() {
        let outcome = guard_panic(|| 42, || unreachable!());
        assert_eq!(outcome, 42);
    }

    /// 確認中と適用中だけを処理中とみなすこと
    #[test]
    fn session_busy_only_while_checking_or_applying() {
        let mut session = UpdateSession::new();
        assert!(!session.busy());

        session.state = UpdateUiState::Checking;
        assert!(session.busy());
        session.state = UpdateUiState::Applying(available("1.0.0"));
        assert!(session.busy());

        // 結果が出た状態は処理中ではない
        for state in [
            UpdateUiState::Idle,
            UpdateUiState::UpToDate {
                version: "1.0.0".to_owned(),
            },
            UpdateUiState::Available(available("1.0.0")),
            UpdateUiState::Error("x".to_owned()),
        ] {
            session.state = state;
            assert!(!session.busy());
        }
    }

    /// 設定画面へ写す状態が内部状態と対応し、処理中だけ busy になること
    #[test]
    fn summary_mirrors_state() {
        let mut session = UpdateSession::new();
        assert_eq!(session.summary(), UpdateSummary::Idle);

        session.state = UpdateUiState::Available(available("1.3.0"));
        assert_eq!(
            session.summary(),
            UpdateSummary::Available("1.3.0".to_owned())
        );
        assert!(!session.summary().busy());

        session.state = UpdateUiState::Checking;
        assert!(session.summary().busy());
        session.state = UpdateUiState::Applying(available("1.3.0"));
        assert_eq!(session.summary(), UpdateSummary::Applying);
        assert!(session.summary().busy());
    }

    /// 送信口からの結果を到着順にすべて取り出すこと
    #[test]
    fn session_drain_collects_results_in_order() {
        let mut session = UpdateSession::new();
        assert!(session.drain().is_empty());

        session
            .tx
            .send(UpdateJobResult::Updater(UpdaterSessionEnd::UpdaterClosed))
            .expect("send");
        session
            .tx
            .send(UpdateJobResult::Check {
                source: UpdateCheckSource::Tray,
                outcome: UpdateCheckOutcome::Error {
                    message: "x".to_owned(),
                },
            })
            .expect("send");

        let drained = session.drain();
        assert_eq!(drained.len(), 2);
        assert!(matches!(
            drained[0],
            UpdateJobResult::Updater(UpdaterSessionEnd::UpdaterClosed)
        ));
        assert!(matches!(
            drained[1],
            UpdateJobResult::Check {
                source: UpdateCheckSource::Tray,
                ..
            }
        ));
        assert!(session.drain().is_empty());
    }

    /// 確認で見つかった更新が無ければ更新プログラムを起動しないこと
    #[test]
    fn start_apply_requires_available_update() {
        let mut session = UpdateSession::new();
        let started = session
            .start_apply(|| unreachable!(), || unreachable!())
            .expect("no launch");
        assert_eq!(started, None);
        assert!(matches!(session.state, UpdateUiState::Idle));
    }

    /// 更新プログラムを起動できなければ理由を返し、状態を失敗にすること
    #[test]
    fn start_apply_reports_launch_failure() {
        let mut session = UpdateSession::new();
        session.state = UpdateUiState::Available(available("1.3.0"));

        let result = session.start_apply(|| Err(UpdateError::UpdaterMissing), || {});
        let message = UpdateError::UpdaterMissing.to_string();
        assert_eq!(result, Err(message.clone()));
        assert_eq!(session.summary(), UpdateSummary::Error(message));
    }

    /// 確認の結果を状態へ写し、新しい版だけトレイへ出す版を返すこと
    #[test]
    fn finish_check_records_outcome() {
        let mut session = UpdateSession::new();
        assert_eq!(
            session.finish_check(UpdateCheckOutcome::Available(available("1.3.0"))),
            Some("1.3.0".to_owned())
        );
        assert_eq!(
            session.summary(),
            UpdateSummary::Available("1.3.0".to_owned())
        );
        assert_eq!(
            session.finish_check(UpdateCheckOutcome::UpToDate {
                current_version: "1.3.0".to_owned(),
                latest_version: "1.3.0".to_owned(),
            }),
            None
        );
        assert_eq!(
            session.summary(),
            UpdateSummary::UpToDate("1.3.0".to_owned())
        );
        assert_eq!(
            session.finish_check(UpdateCheckOutcome::Error {
                message: "失敗".to_owned(),
            }),
            None
        );
        assert_eq!(session.summary(), UpdateSummary::Error("失敗".to_owned()));
    }

    /// 終了を依頼されたら適用中のまま終了へ進み、閉じられたら再び適用できる状態へ戻すこと
    #[test]
    fn finish_apply_follows_session_end() {
        let mut session = UpdateSession::new();
        session.state = UpdateUiState::Applying(available("1.3.0"));
        assert!(session.finish_apply(UpdaterSessionEnd::ExitRequested));
        assert!(session.busy());

        assert!(!session.finish_apply(UpdaterSessionEnd::UpdaterClosed));
        assert_eq!(
            session.summary(),
            UpdateSummary::Available("1.3.0".to_owned())
        );

        // 適用中でなければ状態を変えない
        session.state = UpdateUiState::Error("失敗".to_owned());
        assert!(!session.finish_apply(UpdaterSessionEnd::UpdaterClosed));
        assert_eq!(session.summary(), UpdateSummary::Error("失敗".to_owned()));
    }

    /// 処理中の再確認は起動元ごとに出し先を変えること
    #[test]
    fn busy_check_feedback_depends_on_source() {
        assert_eq!(
            check_busy_feedback(UpdateCheckSource::Tray),
            UpdateFeedback {
                status: None,
                toast: Some(UPDATE_ALREADY_RUNNING.to_owned()),
            }
        );
        assert_eq!(
            check_busy_feedback(UpdateCheckSource::Window),
            UpdateFeedback {
                status: Some((UPDATE_ALREADY_RUNNING.to_owned(), StatusTone::Busy)),
                toast: None,
            }
        );
        // 起動時の自動確認は黙って諦める
        assert_eq!(
            check_busy_feedback(UpdateCheckSource::Startup),
            UpdateFeedback {
                status: None,
                toast: None,
            }
        );
    }

    /// 最新版の通知はトレイからの確認だけトーストを出すこと
    #[test]
    fn up_to_date_feedback_toasts_only_from_tray() {
        let outcome = UpdateCheckOutcome::UpToDate {
            current_version: "1.2.3".to_owned(),
            latest_version: "1.2.3".to_owned(),
        };
        for source in SOURCES {
            assert_eq!(
                check_finished_feedback(source, &outcome),
                feedback(
                    "最新版です (v1.2.3)",
                    StatusTone::Ok,
                    source == UpdateCheckSource::Tray
                ),
                "{source:?}"
            );
        }
    }

    /// 新版はトレイと起動時の確認でトーストを出すこと
    #[test]
    fn available_feedback_toasts_from_tray_and_startup() {
        let outcome = UpdateCheckOutcome::Available(available("1.3.0"));
        for source in SOURCES {
            assert_eq!(
                check_finished_feedback(source, &outcome),
                feedback(
                    "v1.3.0 が利用可能です。設定またはトレイから適用できます",
                    StatusTone::Ok,
                    source != UpdateCheckSource::Window
                ),
                "{source:?}"
            );
        }
    }

    /// 確認失敗はエラー色で出し、起動時はトーストしないこと
    #[test]
    fn check_error_feedback_uses_error_tone() {
        let outcome = UpdateCheckOutcome::Error {
            message: "更新情報の取得に失敗しました (HTTP 503)".to_owned(),
        };
        for source in SOURCES {
            assert_eq!(
                check_finished_feedback(source, &outcome),
                feedback(
                    "更新情報の取得に失敗しました (HTTP 503)",
                    StatusTone::Error,
                    source == UpdateCheckSource::Tray
                ),
                "{source:?}"
            );
        }
    }

    /// 適用の進行は更新プログラムの画面に任せ、起動できないときだけトーストすること
    #[test]
    fn apply_feedback_toasts_only_on_launch_failure() {
        assert_eq!(
            apply_started_feedback("1.3.0"),
            UpdateFeedback {
                status: Some((
                    "更新の画面で v1.3.0 を適用しています…".to_owned(),
                    StatusTone::Busy
                )),
                toast: None,
            }
        );
        assert_eq!(
            apply_failed_feedback("失敗"),
            feedback("失敗", StatusTone::Error, true)
        );
        for end in [
            UpdaterSessionEnd::ExitRequested,
            UpdaterSessionEnd::UpdaterClosed,
        ] {
            assert_eq!(updater_finished_feedback(end).toast, None, "{end:?}");
        }
        assert_eq!(
            updater_finished_feedback(UpdaterSessionEnd::UpdaterClosed).status,
            Some((UPDATER_CLOSED.to_owned(), StatusTone::Neutral))
        );
    }
}
