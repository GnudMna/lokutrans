//! ファイル翻訳 (PDF・テキスト・Markdown・字幕・HTML・Word) の依頼と進行状態
//!
//! 選んだファイル (複数可)・進行中ジョブ・結果を `FileSession` に置き、別スレッドで 1 つずつ
//! `translate_pdf` / `translate_text_file` / `translate_html_file` / `translate_word_file` を回す (起床は呼び出し側が渡す)
//! 推論スレッドはテキスト翻訳と共有するため、ファイル翻訳中はテキスト翻訳とモデル再取得を受け付けない
//! 選択・保存先は `inputs`、ジョブは `job`、画面に出す文言は `labels` に置く

mod checkpoints;
mod inputs;
mod job;
mod labels;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use lokutrans::filesize::SizeWarning;
use lokutrans::htmlfile::{self, HtmlFormat};
use lokutrans::pdf::{self, PdfProgress, PdfSummary};
use lokutrans::resume::{self, CheckpointInfo, ResumePolicy, ResumeStart, ResumeStore};
use lokutrans::textfile::{self, TextProgress, TextSummary};
use lokutrans::wordfile;
use lokutrans::{Error, TranslationDirection};

pub(crate) use checkpoints::CheckpointScan;
pub(crate) use inputs::{output_dir, pick_output_dir};
pub(crate) use job::FilePoll;
pub(crate) use labels::{
    FORMAT_DETAILS, FORMAT_DETAILS_LABEL, LAYOUT_CHOICES, OUTPUT_CHOICES, RowState,
    direction_label, resume_note, saved_label, summary_warnings,
};

// ======================================================================
// 定数
// ======================================================================

/// ファイル選択ダイアログに出す、翻訳できる拡張子すべて
const SUPPORTED_EXTENSIONS: [&str; 13] = [
    "pdf", "txt", "md", "markdown", "srt", "vtt", "html", "htm", "xhtml", "xht", "mhtml", "mht",
    "docx",
];
/// PDF の拡張子
const PDF_EXTENSIONS: [&str; 1] = ["pdf"];
/// テキスト・Markdown の拡張子
const TEXT_EXTENSIONS: [&str; 3] = ["txt", "md", "markdown"];
/// 字幕 (SRT・WebVTT) の拡張子
const SUBTITLE_EXTENSIONS: [&str; 2] = ["srt", "vtt"];
/// HTML・XHTML・MHTML の拡張子
const HTML_EXTENSIONS: [&str; 6] = ["html", "htm", "xhtml", "xht", "mhtml", "mht"];
/// Word 文書の拡張子
const WORD_EXTENSIONS: [&str; 1] = ["docx"];

// ======================================================================
// 型
// ======================================================================

/// 翻訳できるファイルの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    /// PDF
    Pdf,
    /// テキスト・Markdown・字幕
    Text,
    /// HTML・XHTML・MHTML
    Html(HtmlFormat),
    /// Word 文書 (`.docx`)
    Word,
}

impl FileKind {
    /// 拡張子からファイルの種類を決める
    ///
    /// # Arguments
    /// * `path` - ファイルのパス
    ///
    /// # Returns
    /// * `Option<FileKind>` - 翻訳できる種類。対応していなければ `None`
    pub(crate) fn of(path: &Path) -> Option<Self> {
        if pdf::is_pdf(path) {
            Some(Self::Pdf)
        } else if textfile::is_text_file(path) {
            Some(Self::Text)
        } else if wordfile::is_word_file(path) {
            Some(Self::Word)
        } else {
            HtmlFormat::from_path(path).map(Self::Html)
        }
    }

    /// 訳文と並べたファイルの、元のファイルの隣での既定の保存先を返す
    ///
    /// # Arguments
    /// * `self` - ファイルの種類
    /// * `input` - 元のファイル
    /// * `direction` - 翻訳方向
    ///
    /// # Returns
    /// * `(PathBuf, PathBuf)` - (訳文, 並べたファイル) の保存先
    pub(crate) fn output_paths(
        self,
        input: &Path,
        direction: TranslationDirection,
    ) -> (PathBuf, PathBuf) {
        match self {
            Self::Pdf => {
                let translated = pdf::default_output_path(input, direction);
                let side_by_side = pdf::side_by_side_path(&translated);
                (translated, side_by_side)
            }
            Self::Text => {
                let translated = textfile::default_output_path(input, direction);
                let bilingual = textfile::bilingual_path(&translated);
                (translated, bilingual)
            }
            Self::Html(_) => {
                let translated = htmlfile::default_output_path(input, direction);
                let side_by_side = htmlfile::side_by_side_path(&translated);
                (translated, side_by_side)
            }
            Self::Word => {
                let translated = wordfile::default_output_path(input, direction);
                let bilingual = wordfile::bilingual_path(&translated);
                (translated, bilingual)
            }
        }
    }

    /// 訳文の保存先から、並べたファイル (テキスト・Word では対訳ファイル) の保存先を返す
    ///
    /// # Arguments
    /// * `self` - ファイルの種類
    /// * `translated` - 訳文の保存先
    ///
    /// # Returns
    /// * `PathBuf` - 並べたファイルの保存先
    pub(crate) fn side_by_side_path(self, translated: &Path) -> PathBuf {
        match self {
            Self::Pdf => pdf::side_by_side_path(translated),
            Self::Text => textfile::bilingual_path(translated),
            Self::Html(_) => htmlfile::side_by_side_path(translated),
            Self::Word => wordfile::bilingual_path(translated),
        }
    }
}

/// 進行中のファイルの進み具合
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileProgress {
    /// PDF の進み具合
    Pdf(PdfProgress),
    /// テキスト・Markdown・字幕・HTML・Word の進み具合
    Text(TextProgress),
}

impl FileProgress {
    /// 全体を 100 としたおおよその進み具合を返す
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `u8` - 0 から 100
    #[must_use]
    pub(crate) fn percent(self) -> u8 {
        match self {
            Self::Pdf(progress) => progress.percent(),
            Self::Text(progress) => progress.percent(),
        }
    }

    /// ステータス表示の文言を返す
    ///
    /// # Arguments
    /// * `self` - 進み具合
    ///
    /// # Returns
    /// * `String` - 段階を表す文言
    #[must_use]
    pub(crate) fn label(self) -> String {
        match self {
            Self::Pdf(progress) => progress.label(),
            Self::Text(progress) => progress.label(),
        }
    }
}

/// 訳し終えたファイルの結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileSummary {
    /// PDF の結果
    Pdf(PdfSummary),
    /// テキスト・Markdown・字幕・HTML・Word の結果
    Text(TextSummary),
}

impl FileSummary {
    /// 保存したファイルのパスを返す
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `&[PathBuf]` - 保存したパス
    #[must_use]
    pub(crate) fn outputs(&self) -> &[PathBuf] {
        match self {
            Self::Pdf(summary) => &summary.outputs,
            Self::Text(summary) => &summary.outputs,
        }
    }

    /// 主に使った翻訳方向を返す
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `TranslationDirection` - 翻訳方向
    #[must_use]
    pub(crate) const fn direction(&self) -> TranslationDirection {
        match self {
            Self::Pdf(summary) => summary.direction,
            Self::Text(summary) => summary.direction,
        }
    }

    /// 長すぎて後半が切れた疑いがある文の数を返す
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `usize` - 文の数
    #[must_use]
    pub(crate) const fn truncated_sentences(&self) -> usize {
        match self {
            Self::Pdf(summary) => summary.truncated_sentences,
            Self::Text(summary) => summary.truncated_sentences,
        }
    }

    /// 用語集の指定訳を適用できなかった文の数を返す
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `usize` - 文の数
    #[must_use]
    pub(crate) const fn glossary_missed_sentences(&self) -> usize {
        match self {
            Self::Pdf(summary) => summary.glossary_missed_sentences,
            Self::Text(summary) => summary.glossary_missed_sentences,
        }
    }

    /// URL やメールアドレスが原文のまま残らなかった文の数を返す
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `usize` - 文の数
    #[must_use]
    pub(crate) const fn changed_literal_sentences(&self) -> usize {
        match self {
            Self::Pdf(summary) => summary.changed_literal_sentences,
            Self::Text(summary) => summary.changed_literal_sentences,
        }
    }

    /// 利用者に注意を促す点があるか
    ///
    /// # Arguments
    /// * `self` - 結果
    ///
    /// # Returns
    /// * `bool` - 枠に収まらない段落・切れた疑いのある文・用語を適用できなかった文・URL が変わった文・原文のまま残した段落があれば `true`
    #[must_use]
    pub(crate) const fn has_warning(&self) -> bool {
        if self.changed_literal_sentences() > 0 {
            return true;
        }
        match self {
            Self::Pdf(summary) => {
                summary.overflow_blocks > 0
                    || summary.truncated_sentences > 0
                    || summary.glossary_missed_sentences > 0
            }
            Self::Text(summary) => {
                summary.kept_original_blocks > 0
                    || summary.simplified_blocks > 0
                    || summary.truncated_sentences > 0
                    || summary.glossary_missed_sentences > 0
            }
        }
    }
}

/// 翻訳スレッドから届く知らせ
enum FileEvent {
    /// 位置 (0 始まり) のファイルの翻訳を始めた
    Started(usize),
    /// 位置 (0 始まり) のファイルの途中経過を開いた
    Resume(usize, ResumeStart, ResumeStore),
    /// 進行中のファイルの進み具合
    Progress(FileProgress),
    /// 位置 (0 始まり) のファイルの完了 (成功・失敗・取り消し)
    FileDone(usize, Result<FileSummary, Error>),
    /// 残りのファイルを含め、すべて終わった
    Finished,
}

/// 進行中のファイル翻訳
pub(crate) struct FileJob {
    /// 取り消し印
    cancel: Arc<AtomicBool>,
    /// スレッドからの知らせ
    events: Receiver<FileEvent>,
    /// 進行中のファイルの途中経過。終了時に書き出す
    resume: Option<ResumeStore>,
}

/// 1 つのファイルの結果
pub(crate) enum FileStatus {
    /// 保存できた
    Done(FileSummary),
    /// 失敗した
    Failed(String),
    /// 取り消した、または取り消しで始めなかった
    Cancelled,
}

/// ファイル翻訳の選択・進行・結果
#[derive(Default)]
pub(crate) struct FileSession {
    /// 訳すファイル (選んだ順)
    pub inputs: Vec<PathBuf>,
    /// 進行中のジョブ
    pub job: Option<FileJob>,
    /// 進行中のファイルの直近の進み具合
    pub progress: Option<FileProgress>,
    /// 進行中のファイルの位置 (0 始まり)
    pub current: usize,
    /// 終えたファイルの結果 (`inputs` の先頭から順に並ぶ)
    pub results: Vec<FileStatus>,
    /// 取り消しを依頼済みか
    pub cancelling: bool,
    /// 大きさが目安を超えたファイルの警告。翻訳は止めない
    pub size_warnings: HashMap<PathBuf, SizeWarning>,
    /// 前回の途中経過が残っているファイル
    pub resumable: HashSet<PathBuf>,
    /// 今回の翻訳で途中経過をどう使ったか (`inputs` での位置ごと)
    pub resume_starts: HashMap<usize, ResumeStart>,
    /// 条件が違って使わなかった前回の途中経過が、上書きされずに残っているファイルの位置
    pub kept_previous: HashSet<usize>,
    /// 残っている途中経過の一覧 (設定画面に出す。開いたときと変化したときに読み直す)
    pub checkpoints: Vec<CheckpointInfo>,
    /// 一覧の読み直し
    pub checkpoint_scan: CheckpointScan,
}

impl FileSession {
    /// ファイル翻訳が進行中か
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `bool` - 進行中なら `true`
    #[must_use]
    pub(crate) const fn is_running(&self) -> bool {
        self.job.is_some()
    }

    /// 複数のファイルをまとめて訳す状態か
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `bool` - 選んだファイルが 2 つ以上なら `true`
    #[must_use]
    pub(crate) const fn is_batch(&self) -> bool {
        self.inputs.len() > 1
    }

    /// 選んだファイルに前回の途中経過が残っているか
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `bool` - 1 つでも残っていれば `true`
    #[must_use]
    pub(crate) fn can_resume(&self) -> bool {
        self.inputs
            .iter()
            .any(|input| self.resumable.contains(input))
    }

    /// 主ボタンと `Ctrl+Enter` で使う、途中経過の扱いを返す
    ///
    /// 途中経過が残っているときは、確認なしに捨てないよう続きから訳す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `ResumePolicy` - 途中経過があれば `Resume`、無ければ `Fresh`
    #[must_use]
    pub(crate) fn main_policy(&self) -> ResumePolicy {
        if self.can_resume() {
            ResumePolicy::Resume
        } else {
            ResumePolicy::Fresh
        }
    }

    /// 選んだファイルのうち、途中経過が残っているものを調べ直す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    pub(crate) fn refresh_resumable(&mut self) {
        let dir = resume::default_dir();
        self.resumable = self
            .inputs
            .iter()
            .filter(|input| resume::has_checkpoint(&dir, input))
            .cloned()
            .collect();
    }

    /// 消した途中経過を、読み直しを待たずに一覧から外す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `path` - 消した途中経過
    pub(crate) fn forget_checkpoint(&mut self, path: &Path) {
        self.checkpoints.retain(|info| info.path != path);
    }

    /// すべて消した途中経過を、読み直しを待たずに一覧から外す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    pub(crate) fn forget_all_checkpoints(&mut self) {
        self.checkpoints.clear();
    }

    /// 全ファイルを通した進み具合を返す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `u8` - 0 から 100。終えたファイルの数と進行中のファイルの進み具合から求める
    #[must_use]
    pub(crate) fn percent(&self) -> u8 {
        let total = self.inputs.len().max(1);
        let current = self
            .progress
            .map_or(0, |progress| usize::from(progress.percent()));
        let overall = (self.current.min(total) * 100 + current) / total;
        u8::try_from(overall).unwrap_or(100)
    }

    /// 進み具合の文言を返す
    ///
    /// 複数のファイルでは `(2/5) name.pdf: 翻訳中 3/10 文` のように、何件目かとファイル名を添える
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `String` - 進行中のファイルの段階を表す文言
    #[must_use]
    pub(crate) fn label(&self) -> String {
        let stage = self
            .progress
            .map_or_else(|| "ファイルを開いています…".to_owned(), FileProgress::label);
        if !self.is_batch() {
            return stage;
        }
        let name = self
            .inputs
            .get(self.current)
            .map_or_default(|path| file_name(path));
        format!(
            "({}/{}) {name}: {stage}",
            self.current + 1,
            self.inputs.len()
        )
    }

    /// 一覧の 1 行に出す、そのファイルの状況を返す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `index` - 一覧での位置 (0 始まり)
    ///
    /// # Returns
    /// * `RowState` - 結果が出ていればその結果、無ければ翻訳中か待機中
    #[must_use]
    pub(crate) fn row_state(&self, index: usize) -> RowState {
        match self.results.get(index) {
            Some(FileStatus::Done(_)) => RowState::Done,
            Some(FileStatus::Failed(_)) => RowState::Failed,
            Some(FileStatus::Cancelled) => RowState::Cancelled,
            None if self.is_running() && index == self.current => RowState::Translating,
            None => RowState::Waiting,
        }
    }

    /// 選んだファイルがすべて同じフォルダにあるときの、そのフォルダを返す
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `Option<&Path>` - 共通のフォルダ。ばらばらか空なら `None`
    #[must_use]
    pub(crate) fn common_dir(&self) -> Option<&Path> {
        let dir = self.inputs.first()?.parent()?;
        self.inputs
            .iter()
            .all(|path| path.parent() == Some(dir))
            .then_some(dir)
    }
}

// ======================================================================
// 関数
// ======================================================================

/// パスのファイル名を返す
///
/// # Arguments
/// * `path` - パス
///
/// # Returns
/// * `String` - 最後の要素。無ければパス全体
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
