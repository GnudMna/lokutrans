//! ファイル翻訳の入力・出力設定
//!
//! ファイルの選択と追加・保存先のフォルダ・保存するパスの計画を扱う

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use lokutrans::filesize::{self};
use lokutrans::output::{self, OutputPaths};
use lokutrans::{
    AppConfig, DirectionMode, FileLayout, FileOutputMode, Language, TranslationDirection,
};

use super::{
    FileKind, FileSession, HTML_EXTENSIONS, PDF_EXTENSIONS, SUBTITLE_EXTENSIONS,
    SUPPORTED_EXTENSIONS, TEXT_EXTENSIONS, WORD_EXTENSIONS,
};
use crate::desktop::status::StatusTone;

// ======================================================================
// 操作
// ======================================================================

impl FileSession {
    /// ファイル選択ダイアログで PDF・テキスト・Markdown・字幕・HTML・Word を選ばせる (複数選択できる)
    ///
    /// 直前に選んだファイルのフォルダから開く
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    ///
    /// # Returns
    /// * `Option<Vec<PathBuf>>` - 選ばれたファイル。取り消しは `None`
    pub(crate) fn ask_files(&self) -> Option<Vec<PathBuf>> {
        let mut dialog = rfd::FileDialog::new()
            .set_title("翻訳するファイルを選択 (複数選択できます)")
            .add_filter("翻訳できるファイル", &SUPPORTED_EXTENSIONS)
            .add_filter("PDF", &PDF_EXTENSIONS)
            .add_filter("テキスト / Markdown", &TEXT_EXTENSIONS)
            .add_filter("字幕 (SRT / WebVTT)", &SUBTITLE_EXTENSIONS)
            .add_filter("HTML / XHTML / MHTML", &HTML_EXTENSIONS)
            .add_filter("Word (.docx)", &WORD_EXTENSIONS);
        if let Some(dir) = self.inputs.last().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_files()
    }

    /// 訳すファイルを一覧へ加える
    ///
    /// 対応していない形式のファイルは除き、同じファイルの重複も 1 つにまとめる
    /// 前回の結果が残っているときは、新しい翻訳として一覧を選び直す
    /// 翻訳中とファイルが 1 つも加わらないときは一覧を変えない
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `paths` - 選ばれた、またはドロップされたファイル
    ///
    /// # Returns
    /// * `(String, StatusTone)` - ステータス行へ出す結果
    pub(crate) fn add_inputs(&mut self, paths: Vec<PathBuf>) -> (String, StatusTone) {
        if self.is_running() {
            return (
                "ファイルを翻訳しています。完了するか取り消してから選び直してください".to_owned(),
                StatusTone::Busy,
            );
        }
        // 結果が出たあとの選択は新しい翻訳として扱い、前回の一覧を引き継がない
        let current = if self.results.is_empty() {
            self.inputs.clone()
        } else {
            Vec::new()
        };
        let total = paths.len();
        let inputs = merge_supported(&current, paths);
        let added = inputs.len() - current.len();
        if added == 0 {
            return (
                "追加できるファイルがありません (PDF・テキスト・Markdown・字幕・HTML・Word 以外、または重複です)".to_owned(),
                StatusTone::Error,
            );
        }
        let skipped = total - added;
        let ready = if inputs.len() > 1 {
            format!("{} 件のファイルの準備ができました", inputs.len())
        } else {
            "翻訳の準備ができました".to_owned()
        };
        self.size_warnings = inputs
            .iter()
            .filter_map(|path| Some((path.clone(), filesize::size_warning(path)?)))
            .collect();
        let large = self.size_warnings.len();
        self.inputs = inputs;
        self.clear_results();
        self.refresh_resumable();
        let mut notes = Vec::new();
        if skipped > 0 {
            notes.push(format!(
                "対応していない形式または重複の {skipped} 件は除きました"
            ));
        }
        if large > 0 {
            notes.push(format!(
                "大きいファイルが {large} 件あります。時間とメモリを多く使うため、メモリが足りないと失敗することがあります"
            ));
        }
        if notes.is_empty() {
            (ready, StatusTone::Neutral)
        } else {
            (format!("{ready} ({})", notes.join("。")), StatusTone::Warn)
        }
    }

    /// 一覧から 1 つのファイルを外す
    ///
    /// 翻訳中と範囲外の位置は受け付けない
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `index` - 一覧での位置 (0 始まり)
    pub(crate) fn remove_input(&mut self, index: usize) {
        if self.is_running() || index >= self.inputs.len() {
            return;
        }
        let removed = self.inputs.remove(index);
        self.size_warnings.remove(&removed);
        self.resumable.remove(&removed);
        self.clear_results();
    }

    /// 選んだファイルと結果を消す
    ///
    /// 翻訳中は受け付けない
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    pub(crate) fn clear(&mut self) {
        if self.is_running() {
            return;
        }
        self.inputs.clear();
        self.size_warnings.clear();
        self.resumable.clear();
        self.clear_results();
    }

    /// 選んだファイルそれぞれを保存するパスを、翻訳の前に見積もる
    ///
    /// # Arguments
    /// * `self` - ファイル翻訳の状態
    /// * `config` - 保存先・出力形式・翻訳方向を読む設定
    ///
    /// # Returns
    /// * `Option<Vec<OutputPaths>>` - `inputs` と同じ順の保存先。保存先のフォルダが決まっていなければ `None`
    pub(crate) fn planned_outputs(&self, config: &AppConfig) -> Option<Vec<OutputPaths>> {
        let dir = output_dir(config).ok()?;
        Some(plan_outputs(
            &self.inputs,
            dir,
            config.file_layout,
            plan_direction(config.direction, config.model.uses_llama()),
        ))
    }

    /// 前回の結果と進み具合を消す
    fn clear_results(&mut self) {
        self.results.clear();
        self.resume_starts.clear();
        self.kept_previous.clear();
        self.progress = None;
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 今の設定で保存するフォルダを返す
///
/// # Arguments
/// * `config` - 保存先の決め方とフォルダを読む設定
///
/// # Returns
/// * `Result<Option<&Path>, &'static str>` - 元のファイルの隣なら `Ok(None)`、指定したフォルダなら
///   `Ok(Some(dir))`。フォルダを選んでいない・見つからないときは理由
pub(crate) fn output_dir(config: &AppConfig) -> Result<Option<&Path>, &'static str> {
    match config.file_output {
        FileOutputMode::BesideInput => Ok(None),
        FileOutputMode::Ask => match config.file_output_dir.as_deref() {
            None => Err("保存先のフォルダを選んでください"),
            Some(dir) if !dir.is_dir() => {
                Err("保存先のフォルダが見つかりません。選び直してください")
            }
            Some(dir) => Ok(Some(dir)),
        },
    }
}

/// フォルダ選択ダイアログで、翻訳したファイルを保存するフォルダを選ばせる
///
/// 前に選んだフォルダ、無ければ最初のファイルのフォルダから開く
///
/// # Arguments
/// * `config` - 前に選んだフォルダを読む設定
/// * `inputs` - 選んでいるファイル
///
/// # Returns
/// * `Option<PathBuf>` - 選ばれたフォルダ。取り消しは `None`
pub(crate) fn pick_output_dir(config: &AppConfig, inputs: &[PathBuf]) -> Option<PathBuf> {
    let start = config.file_output_dir.clone().or_else(|| {
        inputs
            .first()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf)
    });
    let mut dialog = rfd::FileDialog::new().set_title("翻訳したファイルを保存するフォルダ");
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 翻訳に対応したファイルか (PDF・テキスト・Markdown・字幕・HTML・Word)
fn is_supported(path: &Path) -> bool {
    FileKind::of(path).is_some()
}

/// 既に選んだファイルの後ろへ、新しいファイルを重複なしで足す
///
/// 対応していない形式は足さず、順は選んだ順を保つ
/// Windows のパスは大文字小文字と区切り文字 (`/` と `\`) を区別しないので、区別せずに重複を判定する
pub(super) fn merge_supported(current: &[PathBuf], paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut inputs = current.to_vec();
    let mut seen: HashSet<String> = inputs.iter().map(|path| path_key(path)).collect();
    for path in paths {
        if is_supported(&path) && seen.insert(path_key(&path)) {
            inputs.push(path);
        }
    }
    inputs
}

/// パスの同一判定に使う、大文字小文字と区切り文字を揃えた比較用の文字列
fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('/', "\\")
}

/// 保存先の見積もりに使う方向を返す
///
/// 自動判定ではファイルを読むまで方向が決まらないため、英→日とみなす
/// 訳し先だけを決めたモードは、その言語へ訳すとみなす (保存するファイル名は訳し先の言語コードで決まる)
/// 英語と日本語だけを訳す系統では、ほかの言語を含むモードを直してから見積もる
pub(super) fn plan_direction(mode: DirectionMode, multilingual: bool) -> TranslationDirection {
    let mode = if multilingual { mode } else { mode.bilingual() };
    mode.fixed().unwrap_or_else(|| match mode {
        DirectionMode::Into(Language::En) => TranslationDirection::JaEn,
        DirectionMode::Into(target) => TranslationDirection::between(Language::En, target)
            .unwrap_or(TranslationDirection::EnJa),
        _ => TranslationDirection::EnJa,
    })
}

/// 各ファイルを保存するパスを、翻訳スレッドと同じ決め方で見積もる
///
/// 翻訳は 1 つずつ順に保存するため、先のファイルが使う名前は後のファイルでは使えないものとして番号を進める
/// Windows のパスは大文字小文字を区別しないので、使用済みの名前も区別せずに比べる
///
/// # Arguments
/// * `inputs` - 訳すファイル (訳す順)
/// * `dir` - 保存するフォルダ。`None` なら元のファイルの隣
/// * `layout` - 出力形式
/// * `direction` - 名前に付ける翻訳方向
///
/// # Returns
/// * `Vec<OutputPaths>` - `inputs` と同じ順の保存先
pub(super) fn plan_outputs(
    inputs: &[PathBuf],
    dir: Option<&Path>,
    layout: FileLayout,
    direction: TranslationDirection,
) -> Vec<OutputPaths> {
    let key = |path: &Path| path_key(path);
    let mut claimed = HashSet::new();
    inputs
        .iter()
        .map(|input| {
            let kind = FileKind::of(input).unwrap_or(FileKind::Text);
            let (beside, _) = kind.output_paths(input, direction);
            let base = match dir {
                Some(dir) => dir.join(beside.file_name().unwrap_or_default()),
                None => beside,
            };
            let paths_at = |number: u32| {
                let translated = output::numbered(&base, number);
                OutputPaths {
                    side_by_side: layout
                        .writes_side_by_side()
                        .then(|| kind.side_by_side_path(&translated)),
                    translated: layout.writes_translated().then_some(translated),
                }
            };
            let paths = output::first_free(paths_at, |paths| {
                paths
                    .translated
                    .iter()
                    .chain(&paths.side_by_side)
                    .all(|path| !path.exists() && !claimed.contains(&key(path)))
            });
            claimed.extend(
                paths
                    .translated
                    .iter()
                    .chain(&paths.side_by_side)
                    .map(|path| key(path)),
            );
            paths
        })
        .collect()
}
