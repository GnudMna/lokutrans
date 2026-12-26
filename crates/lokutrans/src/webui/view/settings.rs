//! 設定画面へ送る状態
//!
//! ページの切り替えは画面だけで行い、ここでは全ページの値をまとめて送る

use lokutrans::documents::BundledDocument;
use lokutrans::hotkey::HotkeyConfig;
use lokutrans::models::{self, ModelFamily};
use lokutrans::resume::CheckpointInfo;
use lokutrans::update::current_app_version;
use lokutrans::{APP_NAME, AppConfig, ColorScheme, DirectionMode, FontScale};
use serde::{Deserialize, Serialize};

use super::{OptionView, direction_choice, direction_options, model_options};
use crate::desktop::hotkey::HotkeySlot;
use crate::desktop::messages::{checkpoint_detail, checkpoint_name};
use crate::desktop::update::UpdateSummary;

// ======================================================================
// 型
// ======================================================================

/// 設定画面でオン・オフする項目
///
/// 画面とは camelCase の名前 (`startOnLogin` など) でやり取りする
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) enum SettingToggle {
    /// ログイン時に起動する
    StartOnLogin,
    /// 起動時はトレイに格納する
    StartHidden,
    /// ウィンドウを閉じているときも通知する
    NotifyHidden,
    /// 通知に翻訳文を含める
    NotifyTranslationText,
    /// 翻訳履歴を残す
    RecordHistory,
    /// 起動時に更新を確認する
    CheckUpdatesOnStart,
    /// モデルをメモリに置く
    Resident,
}

/// 設定画面から開ける外部のページ
///
/// 画面からは名前だけを受け取り、開く URL はここで決める
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(in crate::webui) enum ExternalLink {
    /// CC BY-SA 4.0 (`FuguMT`)
    CcBySa,
    /// `FuguMT` 英日
    FugumtEnJa,
    /// `FuguMT` 日英
    FugumtJaEn,
    /// CC BY 4.0 (quickmt)
    CcBy,
    /// quickmt 英日
    QuickmtEnJa,
    /// quickmt 日英
    QuickmtJaEn,
    /// Apache-2.0 (Hy-MT3)
    Apache,
    /// Hy-MT3 (両方向)
    HyMt3,
}

impl ExternalLink {
    /// 表示名を返す
    ///
    /// # Arguments
    /// * `self` - ページ
    ///
    /// # Returns
    /// * `&'static str` - リンクの文言
    const fn label(self) -> &'static str {
        match self {
            Self::CcBySa => "CC BY-SA 4.0",
            Self::FugumtEnJa => "staka/fugumt-en-ja",
            Self::FugumtJaEn => "staka/fugumt-ja-en",
            Self::CcBy => "CC BY 4.0",
            Self::QuickmtEnJa => models::QUICKMT_EN_JA_REPO,
            Self::QuickmtJaEn => models::QUICKMT_JA_EN_REPO,
            Self::Apache => "Apache-2.0",
            Self::HyMt3 => models::HY_MT3_REPO,
        }
    }

    /// 開く URL を返す
    ///
    /// # Arguments
    /// * `self` - ページ
    ///
    /// # Returns
    /// * `String` - `https://` から始まる URL
    pub(in crate::webui) fn url(self) -> String {
        match self {
            Self::CcBySa => "https://creativecommons.org/licenses/by-sa/4.0/".to_owned(),
            Self::CcBy => "https://creativecommons.org/licenses/by/4.0/".to_owned(),
            Self::Apache => "https://www.apache.org/licenses/LICENSE-2.0".to_owned(),
            Self::FugumtEnJa
            | Self::FugumtJaEn
            | Self::QuickmtEnJa
            | Self::QuickmtJaEn
            | Self::HyMt3 => {
                format!("https://huggingface.co/{}", self.label())
            }
        }
    }
}

/// 設定画面全体の状態
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(in crate::webui) struct SettingsView {
    /// 下端の案内
    pub footer: FooterView,
    /// オン・オフの項目
    pub toggles: Vec<ToggleView>,
    /// 翻訳方向 (方向のコード)
    pub direction: String,
    /// 翻訳方向の選択肢
    pub direction_options: Vec<OptionView<String>>,
    /// 配色の設定値
    pub color_scheme: ColorScheme,
    /// 配色の選択肢
    pub color_scheme_options: Vec<OptionView<ColorScheme>>,
    /// 文字サイズの設定値
    pub font_size: FontScale,
    /// 文字サイズの選択肢
    pub font_size_options: Vec<OptionView<FontScale>>,
    /// 翻訳モデル
    pub model: ModelFamily,
    /// 翻訳モデルの選択肢
    pub model_options: Vec<OptionView<ModelFamily>>,
    /// モデルを切り替えられない理由
    pub model_blocker: Option<&'static str>,
    /// モデルを取得している途中か
    pub fetching: bool,
    /// モデルを再取得できるか
    pub can_refresh_models: bool,
    /// 残っている途中経過 (新しい順)
    pub checkpoints: Vec<CheckpointView>,
    /// 途中経過の一覧を読んでいる途中か
    pub checkpoints_loading: bool,
    /// 途中経過を消せない理由 (ファイルを訳している途中)
    pub checkpoint_blocker: Option<&'static str>,
    /// ホットキーの割り当て
    pub hotkeys: Vec<HotkeyRowView>,
    /// キー入力を待っている枠
    pub capturing: Option<HotkeySlot>,
    /// 更新の確認と適用の状況
    pub update: UpdateView,
    /// 更新を適用できない理由 (ファイルを訳している途中)
    pub apply_blocker: Option<&'static str>,
    /// アプリの名前
    pub app_name: &'static str,
    /// アプリの版 (`v1.2.3`)
    pub version: String,
    /// 同梱文書と、この配置にあるか
    pub documents: Vec<DocumentView>,
    /// 翻訳モデルのライセンスと配布元
    pub model_licenses: Vec<LicenseLinksView>,
}

/// 下端の案内の色
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(in crate::webui) enum FooterTone {
    /// 保存できない警告
    Error,
    /// 通常の案内
    Note,
}

/// 更新の状況の色
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(in crate::webui) enum UpdateTone {
    /// 確認していない
    Note,
    /// 確認または適用の最中
    Busy,
    /// 最新、または適用できる版がある
    Ok,
    /// 失敗した
    Error,
}

/// 下端の案内
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct FooterView {
    /// 色
    pub tone: FooterTone,
    /// 文言
    pub text: String,
}

/// オン・オフの項目 1 つ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct ToggleView {
    /// 項目
    pub toggle: SettingToggle,
    /// オンか
    pub enabled: bool,
}

/// 更新の確認と適用の状況
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct UpdateView {
    /// 色
    pub tone: UpdateTone,
    /// 状況
    pub text: String,
    /// 失敗の理由
    pub detail: Option<String>,
    /// 確認または適用の最中か
    pub busy: bool,
    /// 適用できる版。確認で見つかったときだけ `Some`
    pub available: Option<String>,
}

/// 途中経過 1 つ
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct CheckpointView {
    /// 翻訳していたファイルの名前
    pub name: String,
    /// 訳した文の数と書き出した時期
    pub detail: String,
    /// 翻訳していたファイルの場所。読めない途中経過では `None`
    pub input: Option<String>,
    /// 途中経過のファイル。消す操作に添える
    pub path: String,
}

/// ホットキー 1 枠
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct HotkeyRowView {
    /// 枠
    pub slot: HotkeySlot,
    /// 操作の名前
    pub label: &'static str,
    /// 割り当てたキー (`Ctrl+Alt+T` など)
    pub keys: String,
}

/// 同梱文書 1 つ
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct DocumentView {
    /// 文書
    pub document: BundledDocument,
    /// この配置に同梱されているか
    pub available: bool,
}

/// 外部ページへのリンク
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct LinkView {
    /// 開くページ
    pub link: ExternalLink,
    /// 文言
    pub label: &'static str,
}

/// ライセンスとその配布元
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(in crate::webui) struct LicenseLinksView {
    /// ライセンス
    pub license: LinkView,
    /// このライセンスのモデルの配布元
    pub repos: Vec<LinkView>,
}

/// 途中経過の一覧の読み込み状況
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::webui) enum ScanState {
    /// 読み込んでいない
    Idle,
    /// 読んでいる途中
    Running,
}

/// 設定画面の状態を組み立てる材料のうち、設定ファイルに無いもの
#[derive(Debug, Clone, Copy)]
pub(in crate::webui) struct SettingsContext<'a> {
    /// 設定を本ファイルへ書いてよいか
    pub persistable: bool,
    /// 直近の操作の結果
    pub message: Option<&'a str>,
    /// モデルを切り替えられない理由
    pub model_blocker: Option<&'static str>,
    /// モデルを取得している途中か
    pub fetching: bool,
    /// 残っている途中経過
    pub checkpoints: &'a [CheckpointInfo],
    /// 途中経過の一覧の読み込み状況
    pub checkpoint_scan: ScanState,
    /// ファイルを訳している途中か
    pub file_running: bool,
    /// キー入力を待っている枠
    pub capturing: Option<HotkeySlot>,
    /// 途中経過の経過時間を数える現在時刻
    pub now_unix: u64,
    /// 更新の確認と適用の状況
    pub update: &'a UpdateSummary,
}

// ======================================================================
// 関数
// ======================================================================

/// 設定画面の状態を組み立てる
///
/// # Arguments
/// * `config` - 設定
/// * `context` - 設定ファイルに無い状態
///
/// # Returns
/// * `SettingsView` - 画面へ送る状態
pub(in crate::webui) fn settings_view(
    config: &AppConfig,
    context: SettingsContext<'_>,
) -> SettingsView {
    SettingsView {
        footer: footer(context.persistable, context.message),
        toggles: [
            (SettingToggle::StartOnLogin, config.start_on_login),
            (SettingToggle::StartHidden, config.start_hidden),
            (SettingToggle::NotifyHidden, config.notify_hidden),
            (
                SettingToggle::NotifyTranslationText,
                config.notify_translation_text,
            ),
            (SettingToggle::RecordHistory, config.record_history),
            (
                SettingToggle::CheckUpdatesOnStart,
                config.check_updates_on_start,
            ),
            (SettingToggle::Resident, config.resident),
        ]
        .into_iter()
        .map(|(toggle, enabled)| ToggleView { toggle, enabled })
        .collect(),
        direction: direction_choice(config.direction, config.model.uses_llama()),
        direction_options: direction_options(
            config.direction,
            config.model.uses_llama(),
            DirectionMode::label,
        ),
        color_scheme: config.color_scheme,
        color_scheme_options: [ColorScheme::Dark, ColorScheme::Light]
            .into_iter()
            .map(|scheme| plain_option(scheme, scheme.label()))
            .collect(),
        font_size: config.font_scale,
        font_size_options: [FontScale::Small, FontScale::Medium, FontScale::Large]
            .into_iter()
            .map(|scale| plain_option(scale, scale.label()))
            .collect(),
        model: config.model,
        model_options: model_options(),
        model_blocker: context.model_blocker,
        fetching: context.fetching,
        can_refresh_models: !context.fetching && !context.update.busy() && !context.file_running,
        checkpoints: context
            .checkpoints
            .iter()
            .map(|info| CheckpointView {
                name: checkpoint_name(info),
                detail: checkpoint_detail(info, context.now_unix),
                input: info.input.as_ref().map(|path| path.display().to_string()),
                path: info.path.display().to_string(),
            })
            .collect(),
        checkpoints_loading: context.checkpoint_scan == ScanState::Running,
        checkpoint_blocker: context
            .file_running
            .then_some("ファイルの翻訳中は途中経過を消せません"),
        hotkeys: hotkey_rows(&config.hotkeys),
        capturing: context.capturing,
        update: update_view(context.update),
        apply_blocker: context
            .file_running
            .then_some("ファイルの翻訳が終わってから適用してください"),
        app_name: APP_NAME,
        version: format!("v{}", current_app_version()),
        documents: [
            BundledDocument::UserDocs,
            BundledDocument::License,
            BundledDocument::ThirdPartyNotices,
        ]
        .into_iter()
        .map(|document| DocumentView {
            document,
            available: document.locate().is_some(),
        })
        .collect(),
        model_licenses: vec![
            license_links(
                ExternalLink::CcBySa,
                &[ExternalLink::FugumtEnJa, ExternalLink::FugumtJaEn],
            ),
            license_links(
                ExternalLink::CcBy,
                &[ExternalLink::QuickmtEnJa, ExternalLink::QuickmtJaEn],
            ),
            license_links(ExternalLink::Apache, &[ExternalLink::HyMt3]),
        ],
    }
}

/// 下端の案内を決める
///
/// 保存できないときの警告、直近の操作の結果、既定の案内の順に優先する
///
/// # Arguments
/// * `persistable` - 設定を本ファイルへ書いてよいか
/// * `message` - 直近の操作の結果
///
/// # Returns
/// * `FooterView` - 案内
fn footer(persistable: bool, message: Option<&str>) -> FooterView {
    if !persistable {
        return FooterView {
            tone: FooterTone::Error,
            text: "設定ファイルが壊れているため変更を保存しません".to_owned(),
        };
    }
    FooterView {
        tone: FooterTone::Note,
        text: message.unwrap_or("変更はすぐに保存されます").to_owned(),
    }
}

/// 更新の状況の表示を決める
///
/// # Arguments
/// * `summary` - 更新の進行状態
///
/// # Returns
/// * `UpdateView` - 色・文言・適用できる版
fn update_view(summary: &UpdateSummary) -> UpdateView {
    let (tone, text) = match summary {
        UpdateSummary::Idle => (UpdateTone::Note, "まだ確認していません".to_owned()),
        UpdateSummary::Checking => (UpdateTone::Busy, "確認中…".to_owned()),
        UpdateSummary::Applying => (UpdateTone::Busy, "更新の画面で適用中…".to_owned()),
        UpdateSummary::UpToDate(version) => (UpdateTone::Ok, format!("最新です (v{version})")),
        UpdateSummary::Available(version) => (UpdateTone::Ok, format!("v{version} が利用可能です")),
        UpdateSummary::Error(_) => (UpdateTone::Error, "確認または適用に失敗しました".to_owned()),
    };
    UpdateView {
        tone,
        text,
        detail: match summary {
            UpdateSummary::Error(message) => Some(message.clone()),
            _ => None,
        },
        busy: summary.busy(),
        available: match summary {
            UpdateSummary::Available(version) => Some(version.clone()),
            _ => None,
        },
    }
}

/// 説明の無い選択肢を作る
fn plain_option<T>(value: T, label: &str) -> OptionView<T> {
    OptionView {
        value,
        label: label.to_owned(),
        description: None,
    }
}

/// ホットキーの 3 枠を並べる
fn hotkey_rows(hotkeys: &HotkeyConfig) -> Vec<HotkeyRowView> {
    [
        (HotkeySlot::Translate, hotkeys.translate),
        (HotkeySlot::Open, hotkeys.open),
        (HotkeySlot::Quit, hotkeys.quit),
    ]
    .into_iter()
    .map(|(slot, spec)| HotkeyRowView {
        slot,
        label: slot.label(),
        keys: spec.to_string(),
    })
    .collect()
}

/// ライセンスと配布元のリンクを作る
fn license_links(license: ExternalLink, repos: &[ExternalLink]) -> LicenseLinksView {
    let link = |link: ExternalLink| LinkView {
        link,
        label: link.label(),
    };
    LicenseLinksView {
        license: link(license),
        repos: repos.iter().copied().map(link).collect(),
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn context(checkpoints: &[CheckpointInfo]) -> SettingsContext<'_> {
        SettingsContext {
            update: &UpdateSummary::Idle,
            persistable: true,
            message: None,
            model_blocker: None,
            fetching: false,
            checkpoints,
            checkpoint_scan: ScanState::Idle,
            file_running: false,
            capturing: None,
            now_unix: 1_000,
        }
    }

    /// 設定の値をそのまま写し、ホットキーは 3 枠を表示名付きで並べること
    #[test]
    fn settings_view_mirrors_config() {
        let config = AppConfig {
            start_on_login: true,
            record_history: true,
            resident: false,
            ..AppConfig::default()
        };
        let view = settings_view(&config, context(&[]));
        let enabled = |toggle| {
            view.toggles
                .iter()
                .find(|row| row.toggle == toggle)
                .map(|row| row.enabled)
        };
        assert_eq!(enabled(SettingToggle::StartOnLogin), Some(true));
        assert_eq!(enabled(SettingToggle::RecordHistory), Some(true));
        assert_eq!(enabled(SettingToggle::Resident), Some(false));
        assert_eq!(view.toggles.len(), 7);
        assert_eq!(view.direction, config.direction.code());
        assert_eq!(view.font_size, config.font_scale);
        let slots: Vec<_> = view.hotkeys.iter().map(|row| row.slot).collect();
        assert_eq!(
            slots,
            [HotkeySlot::Translate, HotkeySlot::Open, HotkeySlot::Quit]
        );
        assert_eq!(view.hotkeys[0].keys, config.hotkeys.translate.to_string());
        assert!(view.version.starts_with('v'));
        assert_eq!(view.documents.len(), 3);
    }

    /// 下端は保存できないときの警告を優先し、無ければ直近の結果か既定の案内を出すこと
    #[test]
    fn footer_prefers_blocked_then_message() {
        assert_eq!(footer(false, Some("更新しました")).tone, FooterTone::Error);
        let message = footer(true, Some("更新しました"));
        assert_eq!(
            (message.tone, message.text.as_str()),
            (FooterTone::Note, "更新しました")
        );
        assert_eq!(footer(true, None).text, "変更はすぐに保存されます");
    }

    /// 取得中は再取得させず、途中経過は名前・内訳・場所を載せること
    #[test]
    fn settings_view_reports_fetch_and_checkpoints() {
        let checkpoints = [CheckpointInfo {
            path: PathBuf::from("resume/a.bin"),
            input: Some(PathBuf::from("report.txt")),
            sentences: 3,
            saved_unix_secs: 1_000,
        }];
        let view = settings_view(
            &AppConfig::default(),
            SettingsContext {
                fetching: true,
                capturing: Some(HotkeySlot::Open),
                ..context(&checkpoints)
            },
        );
        assert!(view.fetching);
        assert!(!view.can_refresh_models);
        assert_eq!(view.capturing, Some(HotkeySlot::Open));
        let row = &view.checkpoints[0];
        assert_eq!(row.name, "report.txt");
        assert!(row.detail.starts_with("3 文を訳済み"));
        assert_eq!(row.input.as_deref(), Some("report.txt"));
        assert_eq!(
            row.path,
            PathBuf::from("resume/a.bin").display().to_string()
        );
    }

    /// 途中経過の一覧を読んでいる間だけ、読み込み中を画面へ伝えること
    #[test]
    fn settings_view_reports_checkpoint_scan() {
        let view = |checkpoint_scan| {
            settings_view(
                &AppConfig::default(),
                SettingsContext {
                    checkpoint_scan,
                    ..context(&[])
                },
            )
        };
        assert!(view(ScanState::Running).checkpoints_loading);
        assert!(!view(ScanState::Idle).checkpoints_loading);
    }

    /// 更新の状況を色と文言にし、見つかった版と失敗の理由を添えること
    #[test]
    fn update_view_follows_summary() {
        let idle = update_view(&UpdateSummary::Idle);
        assert_eq!(
            (idle.tone, idle.busy, idle.available),
            (UpdateTone::Note, false, None)
        );
        let checking = update_view(&UpdateSummary::Checking);
        assert_eq!((checking.tone, checking.busy), (UpdateTone::Busy, true));
        let available = update_view(&UpdateSummary::Available("1.3.0".to_owned()));
        assert_eq!(available.text, "v1.3.0 が利用可能です");
        assert_eq!(available.available.as_deref(), Some("1.3.0"));
        let failed = update_view(&UpdateSummary::Error("HTTP 503".to_owned()));
        assert_eq!(failed.tone, UpdateTone::Error);
        assert_eq!(failed.detail.as_deref(), Some("HTTP 503"));

        // 更新の最中はモデルを再取得させない
        let view = settings_view(
            &AppConfig::default(),
            SettingsContext {
                update: &UpdateSummary::Applying,
                ..context(&[])
            },
        );
        assert!(!view.can_refresh_models);
        assert!(view.update.busy);
    }

    /// 外部ページはすべて https で、モデルの配布元は Hugging Face を指すこと
    #[test]
    fn external_links_are_https() {
        for link in [
            ExternalLink::CcBySa,
            ExternalLink::FugumtEnJa,
            ExternalLink::FugumtJaEn,
            ExternalLink::CcBy,
            ExternalLink::QuickmtEnJa,
            ExternalLink::QuickmtJaEn,
            ExternalLink::Apache,
            ExternalLink::HyMt3,
        ] {
            assert!(link.url().starts_with("https://"), "{link:?}");
        }
        assert_eq!(
            ExternalLink::FugumtEnJa.url(),
            "https://huggingface.co/staka/fugumt-en-ja"
        );
    }
}
