//! 翻訳ウィンドウのファイル翻訳の作業領域へ送る状態
//!
//! ファイルの一覧・翻訳方向と保存の設定・保存先の見積もり・進み具合・結果をまとめる。
//! 押せるかどうかと押せない理由もここで決め、画面は文言から推測しない

use std::path::Path;

use lokutrans::filesize::SizeWarning;
use lokutrans::output::OutputPaths;
use lokutrans::{AppConfig, DirectionMode, FileLayout, FileOutputMode};
use serde::Serialize;

use super::{OptionView, direction_choice, direction_options};
use crate::desktop::file::{
    FORMAT_DETAILS, FORMAT_DETAILS_LABEL, FileSession, FileStatus, LAYOUT_CHOICES, OUTPUT_CHOICES,
    RowState, direction_label, file_name, output_dir, resume_note, saved_label, summary_warnings,
};

// ======================================================================
// 型
// ======================================================================

/// ファイル翻訳の進み具合の段階
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(in crate::webui) enum FilePhase {
    /// 訳していない
    Idle,
    /// 訳している途中
    Running,
    /// 取り消しを依頼し、止まるのを待っている
    Cancelling,
}

/// ファイル翻訳の作業領域の状態
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct FileView {
    /// 進み具合の段階
    pub phase: FilePhase,
    /// ファイルを重ねている途中か (ドロップ領域を強調する)
    pub drop_hover: bool,
    /// 選んだファイル (選んだ順)
    pub rows: Vec<FileRowView>,
    /// 選んだファイルがすべて同じフォルダにあるときの、そのフォルダ
    pub common_dir: Option<String>,
    /// 翻訳方向 (方向のコード)
    pub direction: String,
    /// 翻訳方向の選択肢
    pub direction_options: Vec<OptionView<String>>,
    /// 出力形式
    pub layout: FileLayout,
    /// 出力形式の選択肢
    pub layout_options: Vec<OptionView<FileLayout>>,
    /// 保存先の決め方
    pub output: FileOutputMode,
    /// 保存先の決め方の選択肢
    pub output_options: Vec<OptionView<FileOutputMode>>,
    /// 「指定したフォルダ」で保存するフォルダ。「指定したフォルダ」でなければ出さない
    pub output_dir: Option<OutputDirView>,
    /// 保存されるファイルの見積もり。翻訳前で、ファイルを選んでいるときだけ出す
    pub plan: Option<PlanView>,
    /// 進み具合。訳している途中だけ出す
    pub progress: Option<ProgressView>,
    /// ファイルごとの結果 (結果の出たものだけ、一覧の順)
    pub results: Vec<ResultView>,
    /// 主ボタン (翻訳 / 続きから再開)
    pub main_action: ActionView,
    /// 途中経過を捨てて最初から訳す副ボタン。途中経過があるときだけ出す
    pub fresh_action: Option<ActionView>,
    /// 選んだファイルと結果を消せるか
    pub can_clear: bool,
    /// 対応形式と注意点の案内の文言
    pub format_details_label: &'static str,
    /// 対応形式と注意点
    pub format_details: &'static str,
}

/// 一覧の 1 行
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct FileRowView {
    /// ファイル名
    pub name: String,
    /// パスの全体。外す操作に添えて、一覧が変わっていないかを確かめる
    pub path: String,
    /// 一覧から外せるか。外せないときは状況を出す
    pub removable: bool,
    /// 状況の色
    pub state: RowState,
    /// 状況の一言
    pub state_label: &'static str,
    /// 大きさが目安を超えたときの警告
    pub size_warning: Option<String>,
}

/// 「指定したフォルダ」で保存するフォルダ
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct OutputDirView {
    /// フォルダ。未選択なら `None`
    pub path: Option<String>,
    /// 選んだフォルダが見つからないか
    pub missing: bool,
}

/// 保存されるファイルの見積もり
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct PlanView {
    /// 見出し (保存先の決め方を添える)
    pub caption: String,
    /// 保存先が決まっていないときの理由。あれば表は出さない
    pub blocked: Option<&'static str>,
    /// ファイルごとの保存先
    pub rows: Vec<PlanRowView>,
    /// 自動判定のときの名前の注意
    pub note: Option<&'static str>,
}

/// 保存先の表の 1 行
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct PlanRowView {
    /// 元のファイル
    pub input: PathView,
    /// 保存するファイル (訳文・並べたファイルの順)
    pub outputs: Vec<PathView>,
    /// 保存先フォルダ
    pub folder: Option<String>,
}

/// 名前とパスの全体
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct PathView {
    /// ファイル名
    pub name: String,
    /// パスの全体 (ツールチップと、開く操作に添える)
    pub path: String,
}

/// 進み具合
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct ProgressView {
    /// 段階の文言
    pub label: String,
    /// 全ファイルを通した進み具合 (0 から 100)
    pub percent: u8,
}

/// 1 つのファイルの結果の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(in crate::webui) enum ResultState {
    /// 保存できた
    Done,
    /// 失敗した
    Failed,
    /// 取り消した
    Cancelled,
}

/// 1 つのファイルの結果
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct ResultView {
    /// 複数のファイルのときだけ出すファイル名
    pub name: Option<String>,
    /// 結果
    pub state: ResultState,
    /// 保存できたときの一言、または失敗の理由・取り消しの案内
    pub text: Option<String>,
    /// 保存したファイル
    pub outputs: Vec<PathView>,
    /// 保存できたファイルについての注意
    pub warnings: Vec<String>,
    /// 途中経過についての一言
    pub resume_note: Option<&'static str>,
}

/// 操作ボタン
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct ActionView {
    /// 表示名
    pub label: &'static str,
    /// ツールチップ
    pub hint: &'static str,
    /// 押せるか
    pub enabled: bool,
    /// 押せない理由
    pub disabled_reason: Option<&'static str>,
}

/// ファイル翻訳の作業領域の状態を組み立てる材料
pub(in crate::webui) struct FileContext<'a> {
    /// ファイル翻訳の状態
    pub session: &'a FileSession,
    /// 翻訳方向・出力形式・保存先を読む設定
    pub config: &'a AppConfig,
    /// テキスト翻訳・再取得・更新などで始められない理由
    pub blocker: Option<&'static str>,
    /// ファイルを重ねている途中か
    pub drop_hover: bool,
}

// ======================================================================
// 関数
// ======================================================================

/// ファイル翻訳の作業領域の状態を組み立てる
///
/// # Arguments
/// * `context` - ファイル翻訳の状態・設定・始められない理由
///
/// # Returns
/// * `FileView` - 画面へ送る状態
pub(in crate::webui) fn file_view(context: &FileContext<'_>) -> FileView {
    let FileContext {
        session,
        config,
        blocker,
        drop_hover,
    } = *context;
    let running = session.is_running();
    let editable = !running && session.results.is_empty();
    let rows = session
        .inputs
        .iter()
        .enumerate()
        .map(|(index, input)| {
            let state = session.row_state(index);
            FileRowView {
                name: file_name(input),
                path: input.display().to_string(),
                removable: editable,
                state,
                state_label: state.label(),
                size_warning: session.size_warnings.get(input).map(SizeWarning::message),
            }
        })
        .collect();
    let plan = (!session.inputs.is_empty() && editable).then(|| plan_view(session, config));
    let progress = running.then(|| ProgressView {
        label: if session.cancelling {
            "取り消しています…".to_owned()
        } else {
            session.label()
        },
        percent: session.percent(),
    });
    let (main_action, fresh_action) = actions(session, config, blocker);
    let phase = match (running, session.cancelling) {
        (false, _) => FilePhase::Idle,
        (true, false) => FilePhase::Running,
        (true, true) => FilePhase::Cancelling,
    };
    FileView {
        phase,
        drop_hover,
        rows,
        common_dir: session.common_dir().map(|dir| dir.display().to_string()),
        direction: direction_choice(config.direction, config.model.uses_llama()),
        direction_options: direction_options(
            config.direction,
            config.model.uses_llama(),
            direction_label,
        ),
        layout: config.file_layout,
        layout_options: choice_options(&LAYOUT_CHOICES),
        output: config.file_output,
        output_options: choice_options(&OUTPUT_CHOICES),
        output_dir: (config.file_output == FileOutputMode::Ask).then(|| OutputDirView {
            path: config
                .file_output_dir
                .as_deref()
                .map(|dir| dir.display().to_string()),
            missing: config
                .file_output_dir
                .as_deref()
                .is_some_and(|dir| !dir.is_dir()),
        }),
        plan,
        progress,
        results: results(session),
        main_action,
        fresh_action,
        can_clear: !running && (!session.inputs.is_empty() || !session.results.is_empty()),
        format_details_label: FORMAT_DETAILS_LABEL,
        format_details: FORMAT_DETAILS,
    }
}

/// ファイル翻訳の作業領域でのフッタの操作案内を返す
///
/// # Arguments
/// * `running` - ファイルを訳している途中か
/// * `text_translating` - テキストを訳している途中か
/// * `can_resume` - 選んだファイルに前回の途中経過が残っているか
///
/// # Returns
/// * `&'static str` - フッタに出す案内
pub(in crate::webui) const fn file_footer_hint(
    running: bool,
    text_translating: bool,
    can_resume: bool,
) -> &'static str {
    if running {
        "Esc で取り消し"
    } else if text_translating {
        "テキストの翻訳が終わるまで、ファイルは翻訳できません"
    } else if can_resume {
        "ファイルをウィンドウへドロップして選択  ·  Ctrl+Enter で続きから再開"
    } else {
        "ファイルをウィンドウへドロップして選択  ·  Ctrl+Enter で翻訳"
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// (値、表示名、説明) の並びを選択肢へ写す
fn choice_options<T: Copy>(choices: &[(T, &str, Option<&str>)]) -> Vec<OptionView<T>> {
    choices
        .iter()
        .map(|(value, label, description)| OptionView {
            value: *value,
            label: (*label).to_owned(),
            description: description.map(str::to_owned),
        })
        .collect()
}

/// 名前とパスの全体を返す
fn path_view(path: &Path) -> PathView {
    PathView {
        name: file_name(path),
        path: path.display().to_string(),
    }
}

/// 保存されるファイルの見積もりを組み立てる
fn plan_view(session: &FileSession, config: &AppConfig) -> PlanView {
    let caption = format!("保存されるファイル ({})", config.file_output.label());
    let note = (config.direction == DirectionMode::Auto)
        .then_some("自動判定では、日本語のファイルは .en を付けた名前で保存します");
    let Some(planned) = session.planned_outputs(config) else {
        return PlanView {
            caption,
            blocked: output_dir(config).err(),
            rows: Vec::new(),
            note: None,
        };
    };
    let rows = session
        .inputs
        .iter()
        .zip(&planned)
        .map(|(input, paths)| plan_row(input, paths))
        .collect();
    PlanView {
        caption,
        blocked: None,
        rows,
        note,
    }
}

/// 保存先の表の 1 行を組み立てる
fn plan_row(input: &Path, paths: &OutputPaths) -> PlanRowView {
    let outputs: Vec<_> = paths.translated.iter().chain(&paths.side_by_side).collect();
    PlanRowView {
        input: path_view(input),
        folder: outputs
            .first()
            .and_then(|output| output.parent())
            .map(|dir| dir.display().to_string()),
        outputs: outputs.into_iter().map(|path| path_view(path)).collect(),
    }
}

/// ファイルごとの結果を組み立てる
fn results(session: &FileSession) -> Vec<ResultView> {
    let batch = session.is_batch();
    session
        .inputs
        .iter()
        .zip(&session.results)
        .enumerate()
        .map(|(index, (input, status))| {
            let note = resume_note(
                status,
                session.resume_starts.get(&index).copied(),
                session.resumable.contains(input),
                session.kept_previous.contains(&index),
            );
            let name = batch.then(|| file_name(input));
            match status {
                FileStatus::Done(summary) => ResultView {
                    name,
                    state: ResultState::Done,
                    text: Some(saved_label(summary)),
                    outputs: summary
                        .outputs()
                        .iter()
                        .map(|path| path_view(path))
                        .collect(),
                    warnings: summary_warnings(summary),
                    resume_note: note,
                },
                FileStatus::Failed(message) => ResultView {
                    name,
                    state: ResultState::Failed,
                    text: Some(message.clone()),
                    outputs: Vec::new(),
                    warnings: Vec::new(),
                    resume_note: note,
                },
                // 複数のファイルでは状況を一覧に出すので、取り消しの案内は 1 つのときだけ出す
                FileStatus::Cancelled => ResultView {
                    name,
                    state: ResultState::Cancelled,
                    text: (!batch).then(|| {
                        "ファイル翻訳を取り消しました。保存したファイルはありません".to_owned()
                    }),
                    outputs: Vec::new(),
                    warnings: Vec::new(),
                    resume_note: note,
                },
            }
        })
        .collect()
}

/// 主ボタンと、途中経過があるときの「最初から翻訳」を組み立てる
///
/// 途中経過があるときは、確認なしに捨てないよう「続きから再開」を主ボタンにする
fn actions(
    session: &FileSession,
    config: &AppConfig,
    blocker: Option<&'static str>,
) -> (ActionView, Option<ActionView>) {
    let output = output_dir(config);
    let disabled_reason = blocker.or_else(|| output.err());
    let enabled = !session.inputs.is_empty() && disabled_reason.is_none();
    let can_resume = !session.is_running() && session.can_resume();
    let main = if can_resume {
        ActionView {
            label: "続きから再開",
            hint: "前回取り消した・失敗した・終了したときまでに訳した文を使い、残りだけを訳します。ファイル・翻訳方向・用語集・beam 幅が前回と違うときは最初から訳します (Ctrl+Enter)",
            enabled,
            disabled_reason,
        }
    } else {
        ActionView {
            label: "翻訳",
            hint: "選んだファイルを翻訳して保存します。複数なら順に訳します (Ctrl+Enter)",
            enabled,
            disabled_reason,
        }
    };
    let fresh = can_resume.then_some(ActionView {
        label: "最初から翻訳",
        hint: "選んだファイルを最初から翻訳して保存します。前回の途中経過は使わずに捨てます",
        enabled,
        disabled_reason,
    });
    (main, fresh)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn context<'a>(session: &'a FileSession, config: &'a AppConfig) -> FileContext<'a> {
        FileContext {
            session,
            config,
            blocker: None,
            drop_hover: false,
        }
    }

    /// 何も選んでいなければ翻訳を押せず、見積もりも出さないこと
    #[test]
    fn empty_session_disables_translate() {
        let session = FileSession::default();
        let config = AppConfig::default();
        let view = file_view(&context(&session, &config));
        assert_eq!(view.rows, []);
        assert!(view.plan.is_none());
        assert!(view.progress.is_none());
        assert!(!view.main_action.enabled);
        assert_eq!(view.main_action.label, "翻訳");
        assert!(view.fresh_action.is_none());
        assert!(!view.can_clear);
    }

    /// 選んだファイルを外せる行として並べ、翻訳を押せること
    #[test]
    fn selected_files_are_removable_and_translatable() {
        let session = FileSession {
            inputs: vec![
                PathBuf::from(r"C:\docs\a.pdf"),
                PathBuf::from(r"C:\docs\b.md"),
            ],
            ..FileSession::default()
        };
        let config = AppConfig::default();
        let view = file_view(&context(&session, &config));
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].name, "a.pdf");
        assert!(view.rows.iter().all(|row| row.removable));
        assert_eq!(view.rows[1].state, RowState::Waiting);
        assert_eq!(view.common_dir.as_deref(), Some(r"C:\docs"));
        assert!(view.main_action.enabled);
        assert!(view.can_clear);
        // 元のファイルの隣への見積もりを出す
        let plan = view.plan.expect("見積もり");
        assert!(plan.blocked.is_none());
        assert_eq!(plan.rows.len(), 2);
        assert_eq!(plan.rows[0].input.name, "a.pdf");
        assert_eq!(plan.rows[0].folder.as_deref(), Some(r"C:\docs"));
    }

    /// 始められない理由があれば、その理由を添えて翻訳を押せなくすること
    #[test]
    fn blocker_disables_actions_with_reason() {
        let session = FileSession {
            inputs: vec![PathBuf::from(r"C:\docs\a.pdf")],
            ..FileSession::default()
        };
        let config = AppConfig::default();
        let view = file_view(&FileContext {
            blocker: Some("テキストを翻訳しています"),
            ..context(&session, &config)
        });
        assert!(!view.main_action.enabled);
        assert_eq!(
            view.main_action.disabled_reason,
            Some("テキストを翻訳しています")
        );
    }

    /// 「指定したフォルダ」でフォルダを選んでいなければ、理由を出して見積もりと翻訳を止めること
    #[test]
    fn missing_output_dir_blocks_plan_and_translate() {
        let session = FileSession {
            inputs: vec![PathBuf::from(r"C:\docs\a.pdf")],
            ..FileSession::default()
        };
        let config = AppConfig {
            file_output: FileOutputMode::Ask,
            file_output_dir: None,
            ..AppConfig::default()
        };
        let view = file_view(&context(&session, &config));
        let dir = view.output_dir.expect("フォルダの行");
        assert!(dir.path.is_none());
        let plan = view.plan.expect("見積もり");
        assert_eq!(plan.blocked, Some("保存先のフォルダを選んでください"));
        assert_eq!(plan.rows, []);
        assert!(!view.main_action.enabled);
        assert_eq!(
            view.main_action.disabled_reason,
            Some("保存先のフォルダを選んでください")
        );
    }

    /// 途中経過が残っていれば「続きから再開」を主ボタンにし、「最初から翻訳」を添えること
    #[test]
    fn resumable_file_offers_resume_and_fresh() {
        let input = PathBuf::from(r"C:\docs\a.pdf");
        let mut session = FileSession {
            inputs: vec![input.clone()],
            ..FileSession::default()
        };
        session.resumable.insert(input);
        let config = AppConfig::default();
        let view = file_view(&context(&session, &config));
        assert_eq!(view.main_action.label, "続きから再開");
        let fresh = view.fresh_action.expect("最初から翻訳");
        assert_eq!(fresh.label, "最初から翻訳");
        assert!(fresh.enabled);
    }

    /// 結果が出たら一覧から外せなくし、結果ごとの文言を出すこと
    #[test]
    fn results_lock_rows_and_report_each_file() {
        let session = FileSession {
            inputs: vec![
                PathBuf::from(r"C:\docs\a.pdf"),
                PathBuf::from(r"C:\docs\b.pdf"),
            ],
            results: vec![
                FileStatus::Failed("開けません".to_owned()),
                FileStatus::Cancelled,
            ],
            ..FileSession::default()
        };
        let config = AppConfig::default();
        let view = file_view(&context(&session, &config));
        assert_eq!(view.phase, FilePhase::Idle);
        assert!(view.rows.iter().all(|row| !row.removable));
        assert_eq!(view.rows[0].state, RowState::Failed);
        assert_eq!(view.rows[1].state_label, "取り消しました");
        // 結果のあとは見積もりを出さない
        assert!(view.plan.is_none());
        assert_eq!(view.results.len(), 2);
        assert_eq!(view.results[0].name.as_deref(), Some("a.pdf"));
        assert_eq!(view.results[0].text.as_deref(), Some("開けません"));
        // 複数のときの取り消しは一覧の状況だけで伝える
        assert!(view.results[1].text.is_none());
    }

    /// フッタの案内が進行中・テキスト翻訳中・途中経過の有無で変わること
    #[test]
    fn file_footer_hint_follows_state() {
        assert_eq!(file_footer_hint(true, false, false), "Esc で取り消し");
        assert!(file_footer_hint(false, true, false).contains("テキストの翻訳"));
        assert!(file_footer_hint(false, false, true).contains("続きから再開"));
        assert!(file_footer_hint(false, false, false).ends_with("Ctrl+Enter で翻訳"));
    }
}
