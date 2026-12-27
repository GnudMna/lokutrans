//! 画面 (`ui/`) へ送る状態のスナップショット
//!
//! 画面は文言から状態を推測しない。色・処理中かどうか・選択肢は、ここで決めた値をそのまま描く。
//! 履歴・用語集・設定は翻訳ウィンドウの中の画面として開き、開いている画面の状態だけを載せる
//! ファイル翻訳の画面の状態は `file`、設定画面の状態は `settings` に置く

mod file;
mod settings;

use lokutrans::models::ModelFamily;
use lokutrans::{
    AppConfig, ColorScheme, DirectionMode, GlossaryEntry, HistoryEntry, Language, MAX_BEAM_SIZE,
    MAX_GLOSSARY_ENTRIES, MAX_HISTORY_ENTRIES, MIN_BEAM_SIZE,
};
use serde::{Deserialize, Serialize};

use crate::desktop::messages::{
    beam_option_label, history_empty_label, history_hint, model_family_description,
    target_direction, target_label,
};
use crate::desktop::status::StatusTone;
pub(super) use file::{FileContext, FileView, file_footer_hint, file_view};
pub(super) use settings::{
    ExternalLink, ScanState, SettingToggle, SettingsContext, SettingsView, settings_view,
};

// ======================================================================
// 型
// ======================================================================

/// 翻訳ウィンドウで開いている画面 (左端のナビゲーションで切り替える)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(super) enum WorkspaceMode {
    /// 入力欄と出力欄でテキストを訳す
    #[default]
    Text,
    /// PDF・テキスト・Markdown・字幕・HTML・Word のファイルを訳す
    File,
    /// 直近の翻訳を戻す・消す
    History,
    /// 固有名詞などの指定訳を追加・削除する
    Glossary,
    /// 設定を変える
    Settings,
}

/// 翻訳ウィンドウ全体の状態
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(rename_all = "camelCase")]
pub(super) struct ViewState {
    /// 配色
    pub theme: ColorScheme,
    /// 本文の文字サイズの倍率
    pub font_scale: f32,
    /// 開いている画面
    pub workspace: WorkspaceMode,
    /// ステータス行
    pub status: StatusView,
    /// 上端に並べる注意書き
    pub banners: Vec<BannerView>,
    /// モデル取得の全体パーセント。取得中のみ `Some`
    pub fetch_percent: Option<u8>,
    /// 訳す元と訳し先の選択欄
    pub languages: LanguageSelectView,
    /// 入力欄。`input_rev` が変わったときだけ載せる (打鍵のたびに全文を送らない)
    pub input: Option<String>,
    /// バックエンドが入力欄を書き換えた回数
    pub input_rev: u64,
    /// 出力欄。`output_rev` が変わったときだけ載せる (進捗のたびに全文を送らない)
    pub output: Option<String>,
    /// バックエンドが出力欄を書き換えた回数
    pub output_rev: u64,
    /// 直近の翻訳で切り捨てが疑われる文の数
    pub truncated: usize,
    /// 直近の翻訳で用語集の指定訳を適用できなかった文の数
    pub glossary_missed: usize,
    /// 直近の翻訳で URL やメールアドレスが原文のまま残らなかった文の数
    pub changed_literals: usize,
    /// 自動判定の結果の案内
    pub detection_hint: Option<String>,
    /// 区切りの無い長い文の注意
    pub length_hint: Option<String>,
    /// テキストを訳している途中か
    pub translating: bool,
    /// テキストを訳せない理由 (ファイルを訳している途中など)
    pub text_blocker: Option<&'static str>,
    /// 翻訳エンジンが使えるか
    pub engine_available: bool,
    /// beam 幅
    pub beam_size: usize,
    /// beam 幅を変えられない理由
    pub beam_blocker: Option<&'static str>,
    /// beam 幅の選択肢
    pub beam_options: Vec<OptionView<usize>>,
    /// 翻訳モデル
    pub model: ModelFamily,
    /// 翻訳モデルの選択肢
    pub model_options: Vec<OptionView<ModelFamily>>,
    /// モデルを切り替えられない理由
    pub model_blocker: Option<&'static str>,
    /// フッタの操作案内
    pub footer_hint: String,
    /// 出力をコピーできた回数。増えたら画面が「コピー済み」をしばらく出す
    pub copy_count: u64,
    /// ファイルを訳している途中か。ナビゲーションの印は開いていない画面でも出す
    pub file_running: bool,
    /// ファイル翻訳の画面。開いているときだけ載せる (組み立てで保存先を調べるため)
    pub file: Option<FileView>,
    /// 履歴の画面。開いているときだけ載せる
    pub history: Option<HistoryView>,
    /// 用語集の画面。開いているときだけ載せる
    pub glossary: Option<GlossaryView>,
    /// 設定画面。開いているときだけ載せる
    pub settings: Option<SettingsView>,
}

/// ステータス行
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(super) struct StatusView {
    /// 文言
    pub text: String,
    /// 色
    pub tone: StatusTone,
}

/// 上端の注意書き
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(super) struct BannerView {
    /// 色
    pub tone: BannerTone,
    /// 文言
    pub text: String,
}

/// 上端の注意書きの色
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(super) enum BannerTone {
    /// 使えない機能がある
    Error,
    /// 状況の案内
    Info,
}

/// 選択肢の 1 つ
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub(super) struct OptionView<T> {
    /// 送り返す値
    pub value: T,
    /// 表示名
    pub label: String,
    /// 補足 (ツールチップ)
    pub description: Option<String>,
}

/// 訳す元と訳し先の選択欄
///
/// 値は `auto` か言語コード。訳し先の `auto` の表示名は、入力から決まった訳し先の言語にする
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct LanguageSelectView {
    /// 訳す元の選択肢 (先頭は自動判定)
    pub source_options: Vec<OptionView<String>>,
    /// 選んでいる訳す元
    pub source: String,
    /// 訳し先の選択肢 (先頭は自動)
    pub target_options: Vec<OptionView<String>>,
    /// 選んでいる訳し先
    pub target: String,
}

/// 履歴の画面の状態
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct HistoryView {
    /// 件数と上限 (`3/80`)
    pub count_label: String,
    /// 上部の説明 (記録の ON / OFF で変わる)
    pub hint: &'static str,
    /// 一覧が空のときの文言
    pub empty_label: &'static str,
    /// 保存できないときの警告。メッセージより優先する
    pub blocked: Option<&'static str>,
    /// 直近の保存失敗
    pub message: Option<String>,
    /// 新しい順の履歴
    pub entries: Vec<HistoryRowView>,
}

/// 履歴の 1 行
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct HistoryRowView {
    /// 方向の表示 (`英→日` など)
    pub direction: String,
    /// 経過時間 (`たった今` / `N分前` など)
    pub age: String,
    /// 原文の 1 行の抜粋
    pub input: String,
    /// 訳文の 1 行の抜粋
    pub output: String,
    /// 記録の識別キー (時刻と本文のハッシュ)。戻す・消す操作に添えて、一覧が変わっていないかを確かめる
    pub key: String,
}

/// 用語集の画面の状態
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct GlossaryView {
    /// 件数と上限 (`3/200`)
    pub count_label: String,
    /// 上限に達していて新しい語句を足せないか
    pub full: bool,
    /// 保存できないときの警告
    pub blocked: Option<&'static str>,
    /// 直近の操作の結果 (追加・削除・入力の誤り・保存失敗)
    pub message: Option<String>,
    /// 元の言語と訳し先の言語の選択肢 (値は言語コード)
    pub language_options: Vec<OptionView<String>>,
    /// 元の言語の初期値
    pub default_source_language: String,
    /// 訳し先の言語の初期値
    pub default_target_language: String,
    /// 向きの選択肢 (`both` / `one-way`)
    pub way_options: Vec<OptionView<String>>,
    /// 登録順の用語
    pub entries: Vec<GlossaryRowView>,
    /// 用語を足せた回数。増えたら画面が入力欄を空にする
    pub added_count: u64,
}

/// 用語集の 1 行
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub(super) struct GlossaryRowView {
    /// 元の語句
    pub source: String,
    /// 訳し先
    pub target: String,
    /// 言語の組と向き。消す操作に添えて、一覧が変わっていないかを確かめる
    pub key: String,
    /// 組と向きの表示 (`英語 → 日本語` など)
    pub scope_label: String,
}

// ======================================================================
// 関数
// ======================================================================

/// 履歴の画面の状態を組み立てる
///
/// # Arguments
/// * `config` - 記録の ON / OFF を読む設定
/// * `entries` - 新しい順の履歴
/// * `persistable` - 履歴を本ファイルへ書いてよいか
/// * `message` - 直近の保存失敗
/// * `now_unix` - 経過時間を数える現在時刻
///
/// # Returns
/// * `HistoryView` - 画面へ送る状態
pub(super) fn history_view(
    config: &AppConfig,
    entries: &[HistoryEntry],
    persistable: bool,
    message: Option<&str>,
    now_unix: u64,
) -> HistoryView {
    HistoryView {
        count_label: format!("{}/{MAX_HISTORY_ENTRIES}", entries.len()),
        hint: history_hint(config.record_history),
        empty_label: history_empty_label(config.record_history),
        blocked: (!persistable).then_some("履歴ファイルが壊れているため変更を保存しません"),
        message: message.filter(|_| persistable).map(str::to_owned),
        entries: entries
            .iter()
            .map(|entry| HistoryRowView {
                direction: entry.direction.label(),
                age: entry.age_label(now_unix),
                input: entry.input_preview(),
                output: entry.output_preview(),
                key: entry.key(),
            })
            .collect(),
    }
}

/// 用語集の画面の状態を組み立てる
///
/// # Arguments
/// * `entries` - 登録順の用語
/// * `persistable` - 用語集を本ファイルへ書いてよいか
/// * `message` - 直近の操作の結果
/// * `added_count` - 用語を足せた回数
///
/// # Returns
/// * `GlossaryView` - 画面へ送る状態
pub(super) fn glossary_view(
    entries: &[GlossaryEntry],
    persistable: bool,
    message: Option<&str>,
    added_count: u64,
) -> GlossaryView {
    GlossaryView {
        count_label: format!("{}/{MAX_GLOSSARY_ENTRIES}", entries.len()),
        full: entries.len() >= MAX_GLOSSARY_ENTRIES,
        blocked: (!persistable).then_some("用語集ファイルが壊れているため変更を保存しません"),
        message: message.map(str::to_owned),
        language_options: Language::ALL
            .into_iter()
            .map(|language| OptionView {
                value: language.code().to_owned(),
                label: language.label().to_owned(),
                description: None,
            })
            .collect(),
        default_source_language: Language::En.code().to_owned(),
        default_target_language: Language::Ja.code().to_owned(),
        way_options: [
            (
                GLOSSARY_BOTH,
                "両方向",
                "逆の組で訳すときも、訳し先から元の語句へ戻します",
            ),
            (
                GLOSSARY_ONE_WAY,
                "片方向",
                "元の言語から訳し先の言語へ訳すときだけ使います",
            ),
        ]
        .into_iter()
        .map(|(value, label, description)| OptionView {
            value: value.to_owned(),
            label: label.to_owned(),
            description: Some(description.to_owned()),
        })
        .collect(),
        entries: entries
            .iter()
            .map(|entry| GlossaryRowView {
                source: entry.source.clone(),
                target: entry.target.clone(),
                key: entry.key(),
                scope_label: entry.label(),
            })
            .collect(),
        added_count,
    }
}

/// 訳し先の表示名を返す
///
/// # Arguments
/// * `mode` - 選んでいる方向
/// * `input` - 入力欄
///
/// # Returns
/// * `&'static str` - 訳し先の言語。未決定なら `—`
pub(super) fn target_name(mode: DirectionMode, input: &str, multilingual: bool) -> &'static str {
    target_label(target_direction(mode, input, multilingual))
}

/// 用語集の向きの選択欄で両方向を表す値
pub(super) const GLOSSARY_BOTH: &str = "both";
/// 用語集の向きの選択欄で片方向を表す値
pub(super) const GLOSSARY_ONE_WAY: &str = "one-way";

/// 選択欄の値で「自動」を表す
pub(super) const AUTO_CHOICE: &str = "auto";

/// 訳す元と訳し先の選択欄を作る
///
/// 英語と日本語だけを訳す系統では、選択肢を英語と日本語に絞り、ほかの言語を含む選択は自動に戻して見せる
///
/// # Arguments
/// * `mode` - 選んでいる翻訳方向
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
/// * `auto_target` - 訳し先が自動のときに出す、入力から決まった訳し先の名前
///
/// # Returns
/// * `LanguageSelectView` - 選択欄の状態
pub(super) fn language_select(
    mode: DirectionMode,
    multilingual: bool,
    auto_target: &str,
) -> LanguageSelectView {
    let mode = if multilingual { mode } else { mode.bilingual() };
    let languages: Vec<Language> = if multilingual {
        Language::ALL.to_vec()
    } else {
        vec![Language::En, Language::Ja]
    };
    let options = |auto_label: String| {
        std::iter::once(OptionView {
            value: AUTO_CHOICE.to_owned(),
            label: auto_label,
            description: None,
        })
        .chain(languages.iter().map(|language| OptionView {
            value: language.code().to_owned(),
            label: language.label().to_owned(),
            description: None,
        }))
        .collect::<Vec<_>>()
    };
    let choice = |language: Option<Language>| {
        language.map_or_else(
            || AUTO_CHOICE.to_owned(),
            |language| language.code().to_owned(),
        )
    };
    // 訳す元を固定しているときは訳し先も決まっているので、訳し先は言語で見せる
    let source = mode.source_choice();
    LanguageSelectView {
        source_options: options("自動判定".to_owned()),
        source: choice(source),
        target_options: options(auto_target.to_owned()),
        target: choice(mode.target_choice()),
    }
}

/// 翻訳方向の選択欄 (設定とファイルの画面) の選択肢を作る
///
/// 自動・英日・日英に加え、多言語を訳せる系統では言語ごとの「自動 → 訳し先」を並べる
/// 選んでいる方向が一覧に無ければ (ほかの言語の組の固定)、それも足す
///
/// # Arguments
/// * `current` - 選んでいる翻訳方向
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
/// * `label` - 選択肢の表示名
///
/// # Returns
/// * `Vec<OptionView<String>>` - 値は方向のコード
pub(super) fn direction_options(
    current: DirectionMode,
    multilingual: bool,
    label: impl Fn(DirectionMode) -> String,
) -> Vec<OptionView<String>> {
    let mut modes = vec![
        DirectionMode::Auto,
        DirectionMode::EnJa,
        DirectionMode::JaEn,
    ];
    if multilingual {
        modes.extend(Language::ALL.into_iter().map(DirectionMode::Into));
        if !modes.contains(&current) {
            modes.push(current);
        }
    }
    modes
        .into_iter()
        .map(|mode| OptionView {
            value: mode.code(),
            label: label(mode),
            description: Some(mode.description()),
        })
        .collect()
}

/// 翻訳方向の選択欄に出す、選んでいる方向の値を返す
///
/// 英語と日本語だけを訳す系統では、ほかの言語を含む方向を直して見せる
///
/// # Arguments
/// * `current` - 選んでいる翻訳方向
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
///
/// # Returns
/// * `String` - 方向のコード
pub(super) fn direction_choice(current: DirectionMode, multilingual: bool) -> String {
    if multilingual {
        current.code()
    } else {
        current.bilingual().code()
    }
}

/// 選択欄の値を言語へ戻す
///
/// # Arguments
/// * `value` - `auto` か言語コード
///
/// # Returns
/// * `Option<Language>` - 自動や知らない値なら `None`
pub(super) fn parse_choice(value: &str) -> Option<Language> {
    Language::from_code(value)
}

/// beam 幅の選択肢を下限から上限まで並べる
///
/// # Returns
/// * `Vec<OptionView<usize>>` - 下限・既定・上限に添え書きの付いた選択肢
pub(super) fn beam_options() -> Vec<OptionView<usize>> {
    (MIN_BEAM_SIZE..=MAX_BEAM_SIZE)
        .map(|value| OptionView {
            value,
            label: beam_option_label(value),
            description: None,
        })
        .collect()
}

/// beam 幅を変えられない理由を返す
///
/// Hy-MT3 (llama-server) は beam 探索を使わないため、選んでいる間は変えさせない
///
/// # Arguments
/// * `model` - 選んでいる翻訳モデルの系統
/// * `file_running` - ファイルを翻訳している途中か
///
/// # Returns
/// * `Option<&'static str>` - 変えられないならその理由。変えられるなら `None`
pub(super) const fn beam_blocker(model: ModelFamily, file_running: bool) -> Option<&'static str> {
    if model.uses_llama() {
        Some("Hy-MT3 では beam 幅を使いません")
    } else if file_running {
        Some("ファイルの翻訳中は変えられません")
    } else {
        None
    }
}

/// 翻訳モデルの選択肢を並べる
///
/// # Returns
/// * `Vec<OptionView<ModelFamily>>` - 系統ごとの表示名と説明
pub(super) fn model_options() -> Vec<OptionView<ModelFamily>> {
    ModelFamily::ALL
        .into_iter()
        .map(|family| OptionView {
            value: family,
            label: family.label().to_owned(),
            description: Some(model_family_description(family)),
        })
        .collect()
}

/// フッタの操作案内を返す
///
/// # Arguments
/// * `translating` - テキストを訳している途中か
/// * `clipboard_hotkey` - クリップボード翻訳のショートカットの表示
///
/// # Returns
/// * `String` - フッタに出す案内
pub(super) fn footer_hint(translating: bool, clipboard_hotkey: &str) -> String {
    if translating {
        format!(
            "Ctrl+Enter で差し替え  ·  Esc で取り消し  ·  {clipboard_hotkey} でクリップボード翻訳"
        )
    } else {
        format!("Ctrl+Enter で翻訳  ·  {clipboard_hotkey} でクリップボード翻訳")
    }
}

/// 保存できないストアがあればバナー文言を返す
///
/// # Arguments
/// * `config` - 設定を書いてよいか
/// * `glossary` - 用語集を書いてよいか
/// * `history` - 履歴を書いてよいか
///
/// # Returns
/// * `Option<String>` - 1 件以上ブロックされているときの説明
pub(super) fn persist_blocked_banner(
    config: bool,
    glossary: bool,
    history: bool,
) -> Option<String> {
    let mut parts = Vec::new();
    if !config {
        parts.push("設定ファイルが壊れているため変更を保存しません");
    }
    if !glossary {
        parts.push("用語集ファイルが壊れているため変更を保存しません");
    }
    if !history {
        parts.push("履歴ファイルが壊れているため変更を保存しません");
    }
    (!parts.is_empty()).then(|| parts.join("。"))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use lokutrans::{DEFAULT_BEAM_SIZE, GlossaryScope, Language};

    use super::*;

    /// beam 幅の選択肢が下限から上限まで並び、既定に添え書きが付くこと
    #[test]
    fn beam_options_cover_range() {
        let options = beam_options();
        assert_eq!(options.len(), MAX_BEAM_SIZE - MIN_BEAM_SIZE + 1);
        assert_eq!(
            options.first().map(|option| option.value),
            Some(MIN_BEAM_SIZE)
        );
        assert_eq!(
            options.last().map(|option| option.value),
            Some(MAX_BEAM_SIZE)
        );
        let default = options
            .iter()
            .find(|option| option.value == DEFAULT_BEAM_SIZE)
            .expect("既定の beam 幅");
        assert!(default.label.contains("標準"));
    }

    /// Hy-MT3 では beam 幅を変えさせず、他の系統はファイル翻訳中だけ止めること
    #[test]
    fn beam_blocker_disables_for_hy_mt3() {
        // Hy-MT3 はファイル翻訳の有無によらず止める
        assert!(beam_blocker(ModelFamily::HyMt3, false).is_some());
        assert!(beam_blocker(ModelFamily::HyMt3, true).is_some());
        // CTranslate2 の系統はファイル翻訳中だけ止める
        for family in [ModelFamily::FuguMt, ModelFamily::QuickMt] {
            assert_eq!(beam_blocker(family, false), None);
            assert!(beam_blocker(family, true).is_some());
        }
    }

    /// 翻訳モデルの選択肢がすべての系統を説明付きで並べること
    #[test]
    fn model_options_list_all_families() {
        let options = model_options();
        let values: Vec<_> = options.iter().map(|option| option.value).collect();
        assert_eq!(values, ModelFamily::ALL);
        assert!(options.iter().all(|option| option.description.is_some()));
    }

    /// 訳している途中は差し替えと取り消しを案内すること
    #[test]
    fn footer_hint_mentions_cancel_while_translating() {
        let idle = footer_hint(false, "Ctrl+Alt+C");
        assert!(idle.starts_with("Ctrl+Enter で翻訳"));
        assert!(idle.contains("Ctrl+Alt+C"));
        let busy = footer_hint(true, "Ctrl+Alt+C");
        assert!(busy.contains("差し替え"));
        assert!(busy.contains("Esc で取り消し"));
    }

    /// 保存できないストアだけバナーに載ること
    #[test]
    fn persist_blocked_banner_lists_unwritable_stores() {
        assert!(persist_blocked_banner(true, true, true).is_none());
        let config = persist_blocked_banner(false, true, true).expect("config");
        assert!(config.contains("設定"));
        assert!(!config.contains("用語集"));
        assert!(!config.contains("履歴"));
        let all = persist_blocked_banner(false, false, false).expect("all");
        assert!(all.contains("設定"));
        assert!(all.contains("用語集"));
        assert!(all.contains("履歴"));
    }

    fn term(source: &str, target: &str, scope: GlossaryScope) -> GlossaryEntry {
        let (source_language, target_language) = match scope {
            GlossaryScope::JaEn => (Language::Ja, Language::En),
            GlossaryScope::EnJa | GlossaryScope::Both => (Language::En, Language::Ja),
        };
        GlossaryEntry {
            source: source.to_owned(),
            target: target.to_owned(),
            source_language,
            target_language,
            bidirectional: scope == GlossaryScope::Both,
        }
    }

    /// 用語の行に語句・訳・方向を載せ、件数を上限と並べること
    #[test]
    fn glossary_view_lists_terms_with_scope() {
        let entries = [
            term("OpenAI", "オープンエーアイ", GlossaryScope::Both),
            term("東京", "Tokyo", GlossaryScope::JaEn),
        ];
        let view = glossary_view(&entries, true, Some("用語を追加しました"), 3);
        assert_eq!(view.count_label, format!("2/{MAX_GLOSSARY_ENTRIES}"));
        assert!(!view.full);
        assert!(view.blocked.is_none());
        assert_eq!(view.message.as_deref(), Some("用語を追加しました"));
        assert_eq!(view.added_count, 3);
        let row = &view.entries[1];
        assert_eq!(row.source, "東京");
        assert_eq!(row.target, "Tokyo");
        assert_eq!(row.key, "ja-en-one-way");
        assert_eq!(row.scope_label, "日本語 → 英語");
        assert_eq!(view.entries[0].scope_label, "英語 ⇄ 日本語");
        // 向きの選択肢は既定の両方向を先頭に置き、言語は英語から日本語を初期値にする
        let ways: Vec<_> = view
            .way_options
            .iter()
            .map(|option| option.value.as_str())
            .collect();
        assert_eq!(ways, [GLOSSARY_BOTH, GLOSSARY_ONE_WAY]);
        assert_eq!(view.language_options.len(), Language::ALL.len());
        assert_eq!(view.default_source_language, "en");
        assert_eq!(view.default_target_language, "ja");
    }

    /// 上限に達したら満杯とし、保存できないときは警告を出すこと
    #[test]
    fn glossary_view_reports_full_and_blocked() {
        let entries: Vec<_> = (0..MAX_GLOSSARY_ENTRIES)
            .map(|i| term(&format!("w{i}"), "x", GlossaryScope::Both))
            .collect();
        let view = glossary_view(&entries, false, None, 0);
        assert!(view.full);
        assert!(view.blocked.is_some_and(|text| text.contains("用語集")));
    }

    fn entry(input: &str, output: &str, unix_secs: u64) -> HistoryEntry {
        HistoryEntry {
            input: input.to_owned(),
            output: output.to_owned(),
            direction: lokutrans::TranslationDirection::EnJa,
            unix_secs,
        }
    }

    /// 履歴の行に方向・経過時間・抜粋・時刻を載せ、件数を上限と並べること
    #[test]
    fn history_view_lists_rows_with_age_and_count() {
        let config = AppConfig::default();
        let entries = [entry(
            "Hello
world",
            "こんにちは",
            1_000,
        )];
        let view = history_view(&config, &entries, true, None, 1_000 + 120);
        assert_eq!(view.count_label, format!("1/{MAX_HISTORY_ENTRIES}"));
        let row = &view.entries[0];
        assert_eq!(row.direction, "英→日");
        assert_eq!(row.age, "2分前");
        // 改行は 1 行の抜粋で空白になる
        assert_eq!(row.input, "Hello world");
        assert_eq!(row.output, "こんにちは");
        assert_eq!(row.key, entries[0].key());
    }

    /// 同じ秒の別の記録は別のキーになること
    #[test]
    fn history_key_differs_for_same_second_entries() {
        let first = entry("Hello", "こんにちは", 1_000);
        let second = entry("Bye", "さようなら", 1_000);
        assert_ne!(first.key(), second.key());
        assert_eq!(first.key(), entry("Hello", "こんにちは", 1_000).key());
    }

    /// 保存できないときは警告を出し、保存失敗のメッセージは出さないこと
    #[test]
    fn history_view_prefers_blocked_banner_over_message() {
        let config = AppConfig::default();
        let view = history_view(&config, &[], true, Some("保存に失敗"), 0);
        assert_eq!(view.message.as_deref(), Some("保存に失敗"));
        assert!(view.blocked.is_none());
        let view = history_view(&config, &[], false, Some("保存に失敗"), 0);
        assert!(view.blocked.is_some());
        assert!(view.message.is_none());
    }

    /// 記録の ON / OFF で説明と空一覧の文言が変わること
    #[test]
    fn history_view_follows_record_flag() {
        let on = AppConfig {
            record_history: true,
            ..AppConfig::default()
        };
        let off = AppConfig {
            record_history: false,
            ..AppConfig::default()
        };
        let on = history_view(&on, &[], true, None, 0);
        let off = history_view(&off, &[], true, None, 0);
        assert_ne!(on.hint, off.hint);
        assert_ne!(on.empty_label, off.empty_label);
    }

    /// 自動判定で入力が空なら訳し先を決めないこと
    #[test]
    fn target_name_waits_for_input_in_auto() {
        assert_eq!(target_name(DirectionMode::Auto, "", false), "—");
        assert_eq!(target_name(DirectionMode::EnJa, "", false), "日本語");
        assert_eq!(target_name(DirectionMode::JaEn, "", false), "英語");
        assert_eq!(
            target_name(DirectionMode::Into(Language::Fr), "", true),
            "—"
        );
        assert_eq!(
            target_name(
                DirectionMode::Into(Language::Fr),
                "Hello there, friend.",
                true
            ),
            "フランス語"
        );
    }
}
