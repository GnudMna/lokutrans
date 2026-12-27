//! テキスト・HTML・Word ファイルの翻訳の共通の流れ
//!
//! 「読み込む → 訳す単位に分ける → 翻訳する → 書き戻す → 保存する」を `run` が受け持つ
//! 形式ごとの違い (単位の分け方・記法の戻し方・書き出し方) は `FileHandler` と `LoadedFile` を実装して差し込む
//! 書き戻した結果は `Outcome` で受け、件数は `Tally` が数えて `TextSummary` にまとめる

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::detect::{DirectionMode, TranslationDirection};
use crate::error::{Error, TextFileError};
use crate::glossary::Glossary;
use crate::output::{OutputPaths, OutputSpec};
use crate::source::SourceFile;
use crate::textfile::{TextProgress, TextSummary, store};
use crate::translator::{SegmentsOutput, TranslatorService};

// ======================================================================
// 型
// ======================================================================

/// 訳文を書き戻した結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 記法も含めて書き戻した
    Translated,
    /// 戻せなかった記法を外して書き戻した (リンクや書式の一部が消える)
    Simplified,
    /// 記法を戻せないため、記法の間の語句ごとに訳し直す (`LoadedFile::retry_segments`)
    Retry,
    /// 戻せないため原文のまま残した
    Kept,
}

/// 書き戻した結果の件数
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// 書き戻した単位の数 (記法を外したものを含む)
    pub translated: usize,
    /// 戻せなかった記法を外して書き戻した単位の数
    pub simplified: usize,
    /// 戻せず原文のまま残した単位の数 (訳し直しに回ったまま戻せなかったものを含む)
    pub kept_original: usize,
}

/// 保存するファイルの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendering {
    /// 訳文だけのファイル
    Translated,
    /// 原文と訳文を並べたファイル (対訳)
    SideBySide,
}

/// 読み込み時に守る上限
///
/// 細工されたファイルでメモリを使い切らないための歯止め。形式によっては使わない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadLimits {
    /// ZIP の部品 1 つを展開してよい上限 (バイト。Word 文書で使う)
    pub max_part_bytes: u64,
}

/// ファイルの形式ごとの読み込みと保存先
///
/// 形式を表す型 (値を持たない) に実装する
pub trait FileHandler {
    /// 読み込んだファイル (元のバイト列を借りてよい)
    type File<'a>: LoadedFile;

    /// ファイルの内容から、訳す単位を持つ文書を作る
    ///
    /// # Arguments
    /// * `input` - 翻訳するファイル (種類の判別に使う)
    /// * `bytes` - ファイルの内容
    /// * `limits` - 読み込み時に守る上限
    ///
    /// # Returns
    /// * `Result<Self::File<'a>, Error>` - 読み込んだ文書
    ///
    /// # Errors
    /// 文字コードを判別できない、形式として読めない場合
    fn load<'a>(input: &Path, bytes: &'a [u8], limits: LoadLimits)
    -> Result<Self::File<'a>, Error>;

    /// 出力形式と保存先から、保存するファイルのパスを決める
    ///
    /// # Arguments
    /// * `input` - 翻訳するファイル
    /// * `output` - 保存先と出力形式
    /// * `direction` - 翻訳方向
    ///
    /// # Returns
    /// * `OutputPaths` - 訳文・対訳の保存先
    fn output_paths(
        input: &Path,
        output: &OutputSpec,
        direction: TranslationDirection,
    ) -> OutputPaths;
}

/// 訳す単位を持つ、読み込んだファイル
pub trait LoadedFile {
    /// モデルへ渡す文字列を、単位の順に返す
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    ///
    /// # Returns
    /// * `Vec<String>` - 訳す文字列。空なら訳す文字が無い
    fn segments(&self) -> Vec<String>;

    /// エンジンの訳を文書へ書き戻す
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    /// * `texts` - `segments` と同じ順のエンジンの訳
    ///
    /// # Returns
    /// * `Vec<Outcome>` - `segments` と同じ順の結果
    fn apply(&mut self, texts: &[String]) -> Vec<Outcome>;

    /// 語句ごとに訳し直すときにモデルへ渡す文字列を返す
    ///
    /// `apply` が `Outcome::Retry` を返した単位だけに呼ぶ。訳し直しの無い形式は既定のままでよい
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    /// * `index` - 単位の番号
    ///
    /// # Returns
    /// * `Vec<String>` - 記法の間の語句
    fn retry_segments(&self, _index: usize) -> Vec<String> {
        Vec::new()
    }

    /// 語句ごとの訳を書き戻す
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    /// * `index` - 単位の番号
    /// * `texts` - `retry_segments` と同じ順の訳
    ///
    /// # Returns
    /// * `Outcome` - 書き戻した結果
    fn apply_retry(&mut self, _index: usize, _texts: &[String]) -> Outcome {
        Outcome::Kept
    }

    /// 翻訳方向が決まったあと、保存の前に文書へ施す仕上げ (言語の宣言など)
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    /// * `direction` - 翻訳方向
    fn finish(&mut self, _direction: TranslationDirection) {}

    /// 保存するファイルの内容を作る
    ///
    /// # Arguments
    /// * `self` - 読み込んだファイル
    /// * `rendering` - 保存するファイルの種類
    /// * `path` - 保存先 (失敗の報告に使う)
    ///
    /// # Returns
    /// * `Result<Vec<u8>, TextFileError>` - ファイルの内容
    ///
    /// # Errors
    /// 内容を組み立てられない場合
    fn render(&self, rendering: Rendering, path: &Path) -> Result<Vec<u8>, TextFileError>;
}

/// 翻訳の依頼に共通する設定
struct Job<'a> {
    /// 翻訳エンジン
    engine: &'a TranslatorService,
    /// 方向モード
    mode: DirectionMode,
    /// 適用する用語集
    glossary: Glossary,
    /// 取り消し印
    cancel: &'a Arc<AtomicBool>,
}

/// 語句ごとの訳し直しで出た注意の件数
#[derive(Default)]
struct RetryCounts {
    /// 切れた疑いがある文の数
    truncated: usize,
    /// 用語集の指定訳を適用できなかった文の数
    glossary_missed: usize,
    /// URL やメールアドレスが原文のまま残らなかった文の数
    changed_literals: usize,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// ファイルを翻訳して保存する
///
/// 読み込み・翻訳・保存の順に進め、`on_progress` へ進み具合を渡す
/// `cancel` が立つと、翻訳のバッチの合間で止める
///
/// # Arguments
/// * `input` - 翻訳するファイル (読み込み済み)
/// * `output` - 保存先と出力形式
/// * `engine` - 翻訳エンジン
/// * `mode` - 方向モード
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `on_progress` - 進み具合を受け取る関数
///
/// # Returns
/// * `Result<TextSummary, Error>` - 保存したパスと件数
///
/// # Errors
/// 形式として読めない、訳す文字が無い、翻訳に失敗した、保存できない、または取り消した場合
pub fn run<H: FileHandler>(
    input: &SourceFile,
    output: &OutputSpec,
    engine: &TranslatorService,
    mode: DirectionMode,
    glossary: Glossary,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(TextProgress),
) -> Result<TextSummary, Error> {
    on_progress(TextProgress::Reading);
    let mut file = H::load(
        input.path(),
        input.bytes(),
        LoadLimits {
            max_part_bytes: input.max_part_bytes(),
        },
    )?;
    let segments = file.segments();
    if segments.is_empty() {
        return Err(TextFileError::NoText.into());
    }
    let job = Job {
        engine,
        mode,
        glossary,
        cancel,
    };
    job.check_cancelled()?;

    let mut first_total = 0;
    let translated = job.run(segments, |done, total| {
        first_total = total;
        on_progress(TextProgress::Translating { done, total });
    })?;
    let direction = translated.direction.ok_or(TextFileError::NoText)?;
    let mut outcomes = file.apply(&translated.texts);
    // 訳し直しで結果が置き換わる前に、訳を使う単位の件数を数える
    let missed = used_count(&outcomes, &translated.glossary_missed);
    let changed = used_count(&outcomes, &translated.changed_literals);
    let retried = retry_by_phrase(&mut file, &mut outcomes, &job, |done, total| {
        on_progress(TextProgress::Translating {
            done: first_total + done,
            total: first_total + total,
        });
    })?;
    let tally = Tally::count(&outcomes);
    file.finish(direction);

    job.check_cancelled()?;
    on_progress(TextProgress::Writing);
    let paths = H::output_paths(input.path(), output, direction);
    // 書き出しの前に全形式を生成し、生成の失敗で片方だけ残る状態を避ける
    let mut rendered = Vec::new();
    for (path, rendering) in [
        (paths.translated, Rendering::Translated),
        (paths.side_by_side, Rendering::SideBySide),
    ] {
        if let Some(path) = path {
            let bytes = file.render(rendering, &path)?;
            rendered.push((path, bytes));
        }
    }
    let mut written = Vec::new();
    for (path, bytes) in &rendered {
        if let Err(error) = store(path, bytes) {
            // 失敗した実行の結果に載らない新規ファイルを残さない
            for created in &written {
                crate::persist::remove_file_best_effort(created);
            }
            return Err(error.into());
        }
        written.push(path);
    }
    let outputs: Vec<PathBuf> = rendered.into_iter().map(|(path, _)| path).collect();

    Ok(TextSummary {
        outputs,
        translated_blocks: tally.translated,
        direction,
        truncated_sentences: translated.truncated_sentences + retried.truncated,
        glossary_missed_sentences: missed + retried.glossary_missed,
        changed_literal_sentences: changed + retried.changed_literals,
        kept_original_blocks: tally.kept_original,
        simplified_blocks: tally.simplified,
    })
}

impl Tally {
    /// 書き戻した結果を数える
    ///
    /// # Arguments
    /// * `outcomes` - 単位ごとの結果
    ///
    /// # Returns
    /// * `Tally` - 種類ごとの件数
    #[must_use]
    pub fn count(outcomes: &[Outcome]) -> Self {
        let mut tally = Self::default();
        for outcome in outcomes {
            match outcome {
                Outcome::Translated => tally.translated += 1,
                Outcome::Simplified => {
                    tally.translated += 1;
                    tally.simplified += 1;
                }
                Outcome::Retry | Outcome::Kept => tally.kept_original += 1,
            }
        }
        tally
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

impl Job<'_> {
    /// 文字列の並びを訳し終えるまで待つ
    ///
    /// `on_progress` へ (推論に回した文の数, 全文数) を渡す
    fn run(
        &self,
        segments: Vec<String>,
        mut on_progress: impl FnMut(usize, usize),
    ) -> Result<SegmentsOutput, Error> {
        self.engine.translate_segments_wait(
            segments,
            self.mode,
            self.glossary.clone(),
            self.cancel,
            |progress| on_progress(progress.done, progress.total),
        )
    }

    /// 取り消し印が立っていれば `Error::Cancelled` を返す
    fn check_cancelled(&self) -> Result<(), Error> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// 語句ごとの訳し直しに回った単位を訳して書き戻す
///
/// 訳し直す単位が無ければエンジンを呼ばない
///
/// # Returns
/// * `Result<RetryCounts, Error>` - 訳し直した語句の注意の件数
fn retry_by_phrase(
    file: &mut impl LoadedFile,
    outcomes: &mut [Outcome],
    job: &Job<'_>,
    on_progress: impl FnMut(usize, usize),
) -> Result<RetryCounts, Error> {
    let retry: Vec<(usize, Vec<String>)> = outcomes
        .iter()
        .enumerate()
        .filter(|(_, outcome)| **outcome == Outcome::Retry)
        .map(|(index, _)| (index, file.retry_segments(index)))
        .collect();
    if retry.is_empty() {
        return Ok(RetryCounts::default());
    }
    job.check_cancelled()?;
    let phrases = retry
        .iter()
        .flat_map(|(_, texts)| texts.iter().cloned())
        .collect();
    let translated = job.run(phrases, on_progress)?;
    let mut cursor = 0;
    let mut glossary_missed = 0;
    let mut changed_literals = 0;
    for (index, texts) in &retry {
        let end = cursor + texts.len();
        outcomes[*index] = file.apply_retry(
            *index,
            translated.texts.get(cursor..end).unwrap_or_default(),
        );
        let used = vec![outcomes[*index]; texts.len()];
        glossary_missed += used_count(
            &used,
            translated
                .glossary_missed
                .get(cursor..end)
                .unwrap_or_default(),
        );
        changed_literals += used_count(
            &used,
            translated
                .changed_literals
                .get(cursor..end)
                .unwrap_or_default(),
        );
        cursor = end;
    }
    Ok(RetryCounts {
        truncated: translated.truncated_sentences,
        glossary_missed,
        changed_literals,
    })
}

/// 訳を文書に使った単位の、注意が要る文の数を返す
///
/// 原文のまま残す単位と、訳し直す単位の訳は使わないので数えない
fn used_count(outcomes: &[Outcome], counts: &[usize]) -> usize {
    outcomes
        .iter()
        .zip(counts)
        .filter(|(outcome, _)| matches!(outcome, Outcome::Translated | Outcome::Simplified))
        .map(|(_, count)| count)
        .sum()
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 書き戻した結果を種類ごとに数えること
    ///
    /// 記法を外したものは書き戻した数にも含め、訳し直しのまま戻せなかったものは原文のまま残した数に含める
    #[test]
    fn tally_counts_outcomes() {
        let tally = Tally::count(&[
            Outcome::Translated,
            Outcome::Simplified,
            Outcome::Kept,
            Outcome::Retry,
        ]);
        assert_eq!(
            tally,
            Tally {
                translated: 2,
                simplified: 1,
                kept_original: 2,
            }
        );
    }

    /// 訳を使った単位だけ、注意が要る文を数えること
    #[test]
    fn used_count_skips_unused_translations() {
        let outcomes = [
            Outcome::Translated,
            Outcome::Simplified,
            Outcome::Kept,
            Outcome::Retry,
        ];
        assert_eq!(used_count(&outcomes, &[1, 2, 4, 8]), 3);
    }
}
