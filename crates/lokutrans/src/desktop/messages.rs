//! 翻訳結果のステータス・トースト・入力欄ヒント・途中経過の一覧の文言

use std::fmt::Write as _;

use lokutrans::models::{self, ModelFamily};
use lokutrans::resume::CheckpointInfo;
use lokutrans::{
    DEFAULT_BEAM_SIZE, DirectionMode, MAX_BEAM_SIZE, MIN_BEAM_SIZE, TextLayout,
    TranslationDirection, TranslationOutput, count_long_sentences, resolve_direction_in,
    resolve_language_in, resolve_lines_into,
};

use super::status::StatusTone;

// ======================================================================
// 関数
// ======================================================================

/// 自動判定の入力欄ヒントを返す
///
/// 手動方向や空入力では出さない
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向
/// * `input` - 入力欄の文字列
///
/// # Returns
/// * `Option<String>` - 出すときの文言
pub(crate) fn auto_detection_hint(
    mode: DirectionMode,
    input: &str,
    multilingual: bool,
) -> Option<String> {
    let mode = if multilingual { mode } else { mode.bilingual() };
    if mode.fixed().is_some() {
        return None;
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let guess = resolve_language_in(mode, trimmed, multilingual);
    let whole = resolve_direction_in(mode, trimmed, multilingual);
    let (language, direction) = match mode {
        // 訳し先の言語の行は残すので、実際に訳す行の方向を出す
        DirectionMode::Into(target) if multilingual => {
            let layout = TextLayout::parse_lines(trimmed);
            let (primary, lines) = resolve_lines_into(target, &layout.sentences(), whole);
            if lines.iter().any(Option::is_some) && primary != whole {
                (primary.source_language(), primary)
            } else {
                (guess.language, whole)
            }
        }
        _ => (guess.language, whole),
    };
    let mut hint = format!("判定: {} → {}", language.label(), direction.label());
    if guess.confidence.is_low() && language == guess.language {
        hint.push_str(" · 不確か");
    }
    Some(hint)
}

/// 訳す前の長い文注意を返す
///
/// # Arguments
/// * `input` - 入力欄の文字列
///
/// # Returns
/// * `Option<String>` - 長い文があるときだけ文言
pub(crate) fn input_length_risk_hint(input: &str, multilingual: bool) -> Option<String> {
    // 段落ごとに訳す Hy-MT3 は長い段落を自分で分けるため、文の長さで切れない
    if multilingual {
        return None;
    }
    let count = count_long_sentences(input);
    match count {
        0 => None,
        1 => Some("区切りの無い長い文があります。訳すと後半が切れることがあります".to_owned()),
        n => Some(format!(
            "区切りの無い長い文が {n} 件あります。訳すと後半が切れることがあります"
        )),
    }
}

/// 翻訳完了のステータス文言と色を返す
///
/// # Arguments
/// * `output` - 翻訳結果
/// * `copied` - クリップボードへ書き戻したか
///
/// # Returns
/// * `(String, StatusTone)` - 文言と色。切り捨て疑いか、用語を適用できない文があれば注意色
pub(crate) fn translation_done_status(
    output: &TranslationOutput,
    copied: bool,
) -> (String, StatusTone) {
    let mut text = if copied {
        format!("{}で翻訳してコピーしました", output.direction_label())
    } else {
        format!("{}で翻訳しました", output.direction_label())
    };
    let mut tone = StatusTone::Ok;
    if output.is_truncated() {
        text.push('。');
        if output.truncated_sentences == 1 {
            text.push_str("長い文や段落の後半が切れている可能性");
        } else {
            let _ = write!(
                text,
                "長い文や段落 {} 件の後半が切れている可能性",
                output.truncated_sentences
            );
        }
        tone = StatusTone::Warn;
    }
    if output.glossary_missed_sentences > 0 {
        push_glossary_missed(&mut text, output.glossary_missed_sentences);
        tone = StatusTone::Warn;
    }
    if output.changed_literal_sentences > 0 {
        push_changed_literals(&mut text, output.changed_literal_sentences);
        tone = StatusTone::Warn;
    }
    (text, tone)
}

/// ホットキー翻訳を書き戻したときのトースト見出しを返す
///
/// # Arguments
/// * `output` - 翻訳結果
///
/// # Returns
/// * `String` - 方向と、切り捨て疑いや用語を適用できない文や URL が変わった文があればその旨
pub(crate) fn hotkey_done_toast_title(output: &TranslationOutput) -> String {
    let mut title = format!("翻訳完了 · {}", output.direction_label());
    if output.is_truncated() {
        title.push_str(" · 長い文が切れています");
    }
    if output.glossary_missed_sentences > 0 {
        title.push_str(" · 用語集を適用できない文あり");
    }
    if output.changed_literal_sentences > 0 {
        title.push_str(" · URL が変わった可能性");
    }
    title
}

/// クリップボードが変わって書き戻さなかったときのステータス文言を返す
///
/// # Arguments
/// * `output` - 翻訳結果
///
/// # Returns
/// * `String` - 方向と書き戻していない理由
pub(crate) fn skipped_write_back_status(output: &TranslationOutput) -> String {
    let mut message = format!(
        "{}で翻訳しました。クリップボードが変わったため書き戻していません",
        output.direction_label()
    );
    if output.is_truncated() {
        message.push_str("。長い文や段落の後半が切れている可能性");
    }
    if output.glossary_missed_sentences > 0 {
        push_glossary_missed(&mut message, output.glossary_missed_sentences);
    }
    if output.changed_literal_sentences > 0 {
        push_changed_literals(&mut message, output.changed_literal_sentences);
    }
    message
}

/// クリップボードが変わって書き戻さなかったときのトースト本文を返す
///
/// # Arguments
/// * `truncated` - 切り捨て疑いの文があるか
///
/// # Returns
/// * `&'static str` - 結果をウィンドウへ出した旨
pub(crate) const fn skipped_write_back_toast(truncated: bool) -> &'static str {
    if truncated {
        "クリップボードが変わったため、翻訳結果はウィンドウへ出しました。長い文や段落の後半が切れている可能性があります"
    } else {
        "クリップボードが変わったため、翻訳結果はウィンドウへ出しました"
    }
}

/// 系統の特徴・取得容量・ライセンスを 1 文にまとめる
///
/// # Arguments
/// * `family` - モデルの系統
///
/// # Returns
/// * `String` - 設定と翻訳ウィンドウに出す説明
pub(crate) fn model_family_description(family: ModelFamily) -> String {
    // 両方向で同じモデルを使う系統は 1 回分だけ数える
    let directions: &[TranslationDirection] = if family.shares_directions() {
        &[TranslationDirection::EnJa]
    } else {
        &[TranslationDirection::EnJa, TranslationDirection::JaEn]
    };
    let bytes: u64 = directions
        .iter()
        .map(|direction| models::spec(family, *direction).pinned_total_size())
        .sum();
    let megabytes = bytes / (1024 * 1024);
    let (traits, license) = match family {
        ModelFamily::FuguMt => ("軽く、メモリが少ない", "CC BY-SA 4.0"),
        ModelFamily::QuickMt => ("訳が正確。メモリは FuguMT の約 3 倍", "CC BY 4.0"),
        ModelFamily::HyMt3 => (
            "訳抜けと誤訳が最も少なく、30 言語を訳せる。FuguMT より約 6 倍遅い",
            "Apache-2.0",
        ),
    };
    format!("{traits}。取得は両方向で約 {megabytes} MB、ライセンスは {license}")
}

/// beam 幅の選択肢に出す表示を返す
///
/// 下限は最速、既定は標準、上限は高精度と添える
///
/// # Arguments
/// * `value` - beam 幅
///
/// # Returns
/// * `String` - 選択肢の表示
pub(crate) fn beam_option_label(value: usize) -> String {
    if value == DEFAULT_BEAM_SIZE {
        format!("{value} (標準)")
    } else if value == MIN_BEAM_SIZE {
        format!("{value} (最速)")
    } else if value == MAX_BEAM_SIZE {
        format!("{value} (高精度)")
    } else {
        value.to_string()
    }
}

/// 訳し先の言語として選ばれている方向を返す
///
/// 自動判定では入力から決める。入力が空ならまだ決まらない
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向
/// * `input` - 入力欄の文字列
///
/// # Returns
/// * `Option<TranslationDirection>` - 決まっていれば方向
pub(crate) fn target_direction(
    mode: DirectionMode,
    input: &str,
    multilingual: bool,
) -> Option<TranslationDirection> {
    let mode = if multilingual { mode } else { mode.bilingual() };
    mode.fixed().or_else(|| {
        let trimmed = input.trim();
        (!trimmed.is_empty()).then(|| resolve_direction_in(mode, trimmed, multilingual))
    })
}

/// 訳し先コンボボックスの表示名を返す
///
/// # Arguments
/// * `target` - `target_direction` の結果
///
/// # Returns
/// * `&'static str` - 訳文の言語の名前。未決定なら `—`
pub(crate) fn target_label(target: Option<TranslationDirection>) -> &'static str {
    target.map_or("—", |direction| direction.target_language().label())
}

/// 履歴の画面上部の説明を返す
///
/// # Arguments
/// * `record_history` - 新規を残すか
///
/// # Returns
/// * `&'static str` - 記録 ON / OFF の説明
pub(crate) const fn history_hint(record_history: bool) -> &'static str {
    if record_history {
        "成功した翻訳だけを残します。行をクリックすると入力と結果を戻します"
    } else {
        "記録はオフです。新しい翻訳は残しません。既存の履歴は消えません"
    }
}

/// 履歴が空のときの文言を返す
///
/// # Arguments
/// * `record_history` - 新規を残すか
///
/// # Returns
/// * `&'static str` - 空一覧の説明
pub(crate) const fn history_empty_label(record_history: bool) -> &'static str {
    if record_history {
        "まだ履歴はありません"
    } else {
        "履歴の記録はオフです"
    }
}

/// 途中経過 1 つの、翻訳していたファイルの名前
///
/// # Arguments
/// * `info` - 途中経過
///
/// # Returns
/// * `String` - ファイル名。読めない途中経過ならその旨
pub(crate) fn checkpoint_name(info: &CheckpointInfo) -> String {
    info.input.as_deref().map_or_else(
        || "読めない途中経過".to_owned(),
        |input| {
            input.file_name().map_or_else(
                || input.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        },
    )
}

/// 途中経過 1 つの、訳した文の数と書き出した時期
///
/// # Arguments
/// * `info` - 途中経過
/// * `now_unix` - 経過時間を数える現在時刻
///
/// # Returns
/// * `String` - `N 文を訳済み・M分前` など
pub(crate) fn checkpoint_detail(info: &CheckpointInfo, now_unix: u64) -> String {
    let age = info.age_label(now_unix);
    if info.input.is_none() {
        format!("中身を読めません (別のユーザーや PC で作られた可能性があります)・{age}")
    } else {
        format!("{} 文を訳済み・{age}", info.sentences)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 用語集の指定訳を適用できなかった文の数を文言の末尾へ足す
fn push_glossary_missed(text: &mut String, count: usize) {
    let _ = write!(text, "。{count} 文は用語集の指定訳を適用できていません");
}

/// URL やメールアドレスが変わった可能性のある文の数を文言の末尾へ足す
fn push_changed_literals(text: &mut String, count: usize) {
    let _ = write!(
        text,
        "。{count} 文は URL やメールアドレスが変わった可能性があります"
    );
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lokutrans::Language;

    use super::*;

    /// 途中経過の名前と内訳が、読めるものと読めないもので変わること
    #[test]
    fn checkpoint_labels_distinguish_unreadable() {
        let readable = CheckpointInfo {
            path: PathBuf::from("resume/a.bin"),
            input: Some(PathBuf::from(r"C:\docs\report.txt")),
            sentences: 12,
            saved_unix_secs: 1_000,
        };
        assert_eq!(checkpoint_name(&readable), "report.txt");
        assert!(checkpoint_detail(&readable, 1_000 + 120).starts_with("12 文を訳済み・"));

        let unreadable = CheckpointInfo {
            input: None,
            ..readable
        };
        assert_eq!(checkpoint_name(&unreadable), "読めない途中経過");
        assert!(checkpoint_detail(&unreadable, 1_000).starts_with("中身を読めません"));
    }

    /// 長い文の注意が 0 件で無し、1 件と複数件で文言が分かれること
    #[test]
    fn length_risk_hint_covers_each_count() {
        let long = "あ".repeat(512);
        assert_eq!(input_length_risk_hint("短い文です。", false), None);
        assert_eq!(
            input_length_risk_hint(&long, false).as_deref(),
            Some("区切りの無い長い文があります。訳すと後半が切れることがあります")
        );
        assert_eq!(
            input_length_risk_hint(&format!("{long}。{long}。"), false).as_deref(),
            Some("区切りの無い長い文が 2 件あります。訳すと後半が切れることがあります")
        );
    }

    /// 手動方向は入力に関わらずその訳し先になること
    #[test]
    fn manual_direction_fixes_target() {
        for input in ["", "Hello", "こんにちは"] {
            assert_eq!(
                target_direction(DirectionMode::EnJa, input, false),
                Some(TranslationDirection::EnJa)
            );
            assert_eq!(
                target_direction(DirectionMode::JaEn, input, false),
                Some(TranslationDirection::JaEn)
            );
        }
    }

    /// 自動判定は入力の言語から訳し先を決め、空なら未決定とすること
    #[test]
    fn auto_direction_follows_input_language() {
        assert_eq!(target_direction(DirectionMode::Auto, " \t\n ", false), None);
        assert_eq!(
            target_direction(DirectionMode::Auto, "This is an English sentence.", false),
            Some(TranslationDirection::EnJa)
        );
        assert_eq!(
            target_direction(DirectionMode::Auto, "これは日本語の文です。", false),
            Some(TranslationDirection::JaEn)
        );
    }

    /// Hy-MT3 では原文の言語を推定して訳し先を決め、長い文の注意は出さないこと
    #[test]
    fn multilingual_direction_guesses_source_language() {
        let french = "Il fait beau aujourd'hui, allons nous promener dans le parc.";
        assert_eq!(
            target_direction(DirectionMode::Auto, french, true),
            TranslationDirection::between(Language::Fr, Language::Ja)
        );
        assert_eq!(
            target_direction(
                DirectionMode::Into(Language::De),
                "これは日本語の文です。",
                true
            ),
            TranslationDirection::between(Language::Ja, Language::De)
        );
        // 英語と日本語だけを訳す系統では、フランス語を英語として扱う
        assert_eq!(
            target_direction(DirectionMode::Auto, french, false),
            Some(TranslationDirection::EnJa)
        );
        assert_eq!(input_length_risk_hint(&"あ".repeat(512), true), None);
        assert_eq!(
            auto_detection_hint(DirectionMode::Auto, french, true).as_deref(),
            Some("判定: フランス語 → フランス語→日本語")
        );
    }

    /// beam 幅の選択肢が下限・既定・上限を添えて並ぶこと
    #[test]
    fn beam_option_label_marks_special_values() {
        assert_eq!(beam_option_label(MIN_BEAM_SIZE), "1 (最速)");
        assert_eq!(beam_option_label(DEFAULT_BEAM_SIZE), "4 (標準)");
        assert_eq!(beam_option_label(MAX_BEAM_SIZE), "8 (高精度)");
        assert_eq!(beam_option_label(2), "2");
    }

    /// 訳し先の表示名が方向と対応すること
    #[test]
    fn target_label_names_language() {
        assert_eq!(target_label(Some(TranslationDirection::EnJa)), "日本語");
        assert_eq!(target_label(Some(TranslationDirection::JaEn)), "英語");
        assert_eq!(target_label(None), "—");
    }

    /// 記録 OFF のときは新規を残さない説明になること
    #[test]
    fn history_hint_explains_when_recording_is_off() {
        assert!(history_hint(true).contains("成功した翻訳"));
        assert!(history_hint(false).contains("記録はオフ"));
    }

    /// 空一覧は記録の ON / OFF で文言が分かれること
    #[test]
    fn history_empty_label_depends_on_recording() {
        assert_eq!(history_empty_label(true), "まだ履歴はありません");
        assert_eq!(history_empty_label(false), "履歴の記録はオフです");
    }

    /// 訳し先の言語が多い文章では、残さず訳す行の方向をヒントに出すこと
    #[test]
    fn detection_hint_follows_translated_lines() {
        let input = "Il fait beau aujourd'hui, allons nous promener dans le parc.
Il fait très froid ce matin, mais le soleil brille sur la ville.
The weather is nice today, so let's go for a walk.";
        let hint = auto_detection_hint(DirectionMode::Into(Language::Fr), input, true);
        assert_eq!(hint.as_deref(), Some("判定: 英語 → 英語→フランス語"));
    }

    /// 指定訳を適用できなかった文があれば、件数を知らせて注意色にすること
    #[test]
    fn glossary_missed_sentences_are_reported() {
        let output = TranslationOutput {
            text: "訳".to_owned(),
            direction: TranslationDirection::EnJa,
            other_directions: Vec::new(),
            truncated_sentences: 0,
            glossary_missed_sentences: 2,
            changed_literal_sentences: 0,
        };
        let note = "2 文は用語集の指定訳を適用できていません";
        let (status, tone) = translation_done_status(&output, false);
        assert!(status.ends_with(note), "{status}");
        assert_eq!(tone, StatusTone::Warn);
        assert!(skipped_write_back_status(&output).ends_with(note));
        assert!(hotkey_done_toast_title(&output).ends_with("用語集を適用できない文あり"));
    }

    /// URL が変わった可能性のある文があれば、件数を知らせて注意色にすること
    #[test]
    fn changed_literal_sentences_are_reported() {
        let output = TranslationOutput {
            text: "訳".to_owned(),
            direction: TranslationDirection::EnJa,
            other_directions: Vec::new(),
            truncated_sentences: 0,
            glossary_missed_sentences: 0,
            changed_literal_sentences: 1,
        };
        let note = "1 文は URL やメールアドレスが変わった可能性があります";
        let (status, tone) = translation_done_status(&output, false);
        assert!(status.ends_with(note), "{status}");
        assert_eq!(tone, StatusTone::Warn);
        assert!(skipped_write_back_status(&output).ends_with(note));
        assert!(hotkey_done_toast_title(&output).ends_with("URL が変わった可能性"));
    }
}
