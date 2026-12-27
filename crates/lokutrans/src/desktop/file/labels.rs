//! ファイル翻訳の画面に出す文言
//!
//! 選択肢の説明・対応形式の案内・一覧の状況・結果の一言と注意を置く

use lokutrans::resume::ResumeStart;
use lokutrans::{DirectionMode, FileLayout, FileOutputMode};

use super::{FileStatus, FileSummary};

// ======================================================================
// 定数
// ======================================================================

/// 出力形式の選択肢 (値、表示名、説明)
pub(crate) const LAYOUT_CHOICES: [(FileLayout, &str, Option<&str>); 3] = [
    (
        FileLayout::Translated,
        FileLayout::Translated.label(),
        Some(
            "PDF は訳文に置き換えたページだけ、テキスト・Markdown・字幕・HTML は訳文だけを保存します",
        ),
    ),
    (
        FileLayout::SideBySide,
        FileLayout::SideBySide.label(),
        Some(
            "PDF は左に原文のページ、右に訳したページを並べて保存します。テキスト・Markdown・Word は段落ごとに原文と訳文を交互に置いた対訳ファイル、字幕は各キューに原文と訳文を 2 行で置いたファイル、HTML は原文と訳文を左右の枠に並べたページを保存します",
        ),
    ),
    (
        FileLayout::Both,
        FileLayout::Both.label(),
        Some("訳文だけのファイルと、並べたファイルの 2 つを保存します"),
    ),
];
/// 保存先の選択肢 (値、表示名、説明)
pub(crate) const OUTPUT_CHOICES: [(FileOutputMode, &str, Option<&str>); 2] = [
    (
        FileOutputMode::BesideInput,
        FileOutputMode::BesideInput.label(),
        Some("同名のファイルがあるときは番号を付けて、上書きしません"),
    ),
    (
        FileOutputMode::Ask,
        FileOutputMode::Ask.label(),
        Some("選んだフォルダへ保存します。同名のファイルがあるときは番号を付けて、上書きしません"),
    ),
];
/// 対応形式と注意点の案内の文言
pub(crate) const FORMAT_DETAILS_LABEL: &str = "対応形式と注意点";
/// 対応形式と注意点。常に出すと長いので、案内の hover とクリックで出す
pub(crate) const FORMAT_DETAILS: &str = "PDF: 文字情報のあるものを見た目のまま訳し、図・罫線・画像はそのまま残します。スキャンした画像だけの PDF とパスワード付きの PDF は翻訳できません。図の中の文字やページ上下の見出しは訳しません\n\nテキスト (.txt)・Markdown (.md): 段落ごとに訳します。Markdown のコードブロック・フロントマター・HTML・リンク先は訳さずに残します\n\n字幕 (.srt)・WebVTT (.vtt): タイムコードや番号を残し、字幕の文だけをキューごとに訳します。装飾のタグも残します\n\nHTML (.html)・XHTML (.xhtml)・MHTML (.mhtml): 本文と画像の説明などを訳し、タグ・スクリプト・コードは残します\n\nWord (.docx): 本文・表・ヘッダー・フッター・脚注を段落ごとに訳し、書式・画像・表の構成は残します。パスワード付きの文書と古い形式 (.doc) は翻訳できません\n\n文字コード: UTF-8・UTF-16・Shift_JIS を読み、UTF-8 で保存します";

// ======================================================================
// 型
// ======================================================================

/// 一覧の 1 行に出す、そのファイルの状況
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub(crate) enum RowState {
    /// 保存できた
    Done,
    /// 失敗した
    Failed,
    /// 取り消した
    Cancelled,
    /// 訳している途中
    Translating,
    /// 順番を待っている
    Waiting,
}

impl RowState {
    /// 状況の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 状況
    ///
    /// # Returns
    /// * `&'static str` - 一覧の行に出す一言
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Done => "保存しました",
            Self::Failed => "失敗しました",
            Self::Cancelled => "取り消しました",
            Self::Translating => "翻訳中…",
            Self::Waiting => "待機中",
        }
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 方向モードの表示名を返す
///
/// # Arguments
/// * `mode` - 方向モード
///
/// # Returns
/// * `String` - 矢印で向きを示した名前
pub(crate) fn direction_label(mode: DirectionMode) -> String {
    match (mode.source_choice(), mode.target_choice()) {
        (Some(source), Some(target)) => format!("{} → {}", source.label(), target.label()),
        (None, Some(target)) => format!("自動 → {}", target.label()),
        _ => "自動".to_owned(),
    }
}

/// 途中経過について利用者に伝える一言を返す
///
/// # Arguments
/// * `status` - そのファイルの結果
/// * `start` - 今回の翻訳で途中経過をどう使ったか
/// * `resumable` - 途中経過が残っているか
/// * `kept_previous` - 条件が違って使わなかった前回の途中経過が、上書きされずに残っているか
///
/// # Returns
/// * `Option<&'static str>` - 伝えることが無ければ `None`
pub(crate) fn resume_note(
    status: &FileStatus,
    start: Option<ResumeStart>,
    resumable: bool,
    kept_previous: bool,
) -> Option<&'static str> {
    match (status, start) {
        (FileStatus::Done(_), Some(ResumeStart::Resumed(_))) => {
            Some("前回の途中経過から続けて訳しました")
        }
        (_, Some(ResumeStart::Restarted)) if !resumable => Some(
            "ファイルか翻訳の条件 (翻訳方向・用語集・beam 幅) が前回と違うため、途中経過を使わずに最初から訳しました",
        ),
        (FileStatus::Failed(_) | FileStatus::Cancelled, _) if kept_previous => Some(
            "ファイルか翻訳の条件 (翻訳方向・用語集・beam 幅) が前回と違うため、途中経過を使わずに訳しました。前回の途中経過は残してあり、条件を戻すと続きから再開できます",
        ),
        (FileStatus::Failed(_) | FileStatus::Cancelled, _) if resumable => {
            Some("訳し終えた文は途中経過として残しました。「続きから再開」で続きから訳せます")
        }
        _ => None,
    }
}

/// 保存できたファイルの一言を返す
///
/// # Arguments
/// * `summary` - 結果
///
/// # Returns
/// * `String` - ページ数・段落数・方向を添えた一言
pub(crate) fn saved_label(summary: &FileSummary) -> String {
    let direction = summary.direction().label();
    match summary {
        FileSummary::Pdf(pdf) if pdf.kept_blocks > 0 => format!(
            "保存しました ({} ページ・{} 段落・{direction}・ヘッダーや記号など {} 段落は訳さず残しました)",
            pdf.pages, pdf.translated_blocks, pdf.kept_blocks
        ),
        FileSummary::Pdf(pdf) => format!(
            "保存しました ({} ページ・{} 段落・{direction})",
            pdf.pages, pdf.translated_blocks
        ),
        FileSummary::Text(text) => format!(
            "保存しました ({} 段落・{direction})",
            text.translated_blocks
        ),
    }
}

/// 保存できたファイルについて、利用者に伝える注意を返す
///
/// # Arguments
/// * `summary` - 結果
///
/// # Returns
/// * `Vec<String>` - 注意。無ければ空
pub(crate) fn summary_warnings(summary: &FileSummary) -> Vec<String> {
    let mut warnings = Vec::new();
    match summary {
        FileSummary::Pdf(pdf) if pdf.overflow_blocks > 0 => warnings.push(format!(
            "{} 段落は枠に収まりきらず、ほかの文字と重なっている可能性があります",
            pdf.overflow_blocks
        )),
        FileSummary::Pdf(_) => {}
        FileSummary::Text(text) => {
            if text.kept_original_blocks > 0 {
                warnings.push(format!(
                    "{} 段落は訳文にコード・リンク・画像などの残す部分を戻せなかったため、原文のまま残しました",
                    text.kept_original_blocks
                ));
            }
            if text.simplified_blocks > 0 {
                warnings.push(format!(
                    "{} 段落は訳文にリンクや強調などの書式を戻せなかったため、その書式を外しました",
                    text.simplified_blocks
                ));
            }
        }
    }
    if summary.truncated_sentences() > 0 {
        warnings.push(format!(
            "{} 文は長すぎて後半が切れている可能性があります",
            summary.truncated_sentences()
        ));
    }
    if summary.glossary_missed_sentences() > 0 {
        warnings.push(format!(
            "{} 文は用語集の指定訳を適用できませんでした",
            summary.glossary_missed_sentences()
        ));
    }
    if summary.changed_literal_sentences() > 0 {
        warnings.push(format!(
            "{} 文は URL やメールアドレスが変わった可能性があります",
            summary.changed_literal_sentences()
        ));
    }
    warnings
}
