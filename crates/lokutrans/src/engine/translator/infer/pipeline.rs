//! 判定・分割・バッチ推論・結合までの推論経路
//!
//! モデル読み込みと 1 バッチの推論は `InferenceBackend` に任せ、経路だけを持つ
//! 改行・空行・行頭記号は `TextLayout` で保ち、取り消しはバッチの合間で見る (推論の途中で止められる裏側は推論中も見る)
//! 自動判定は文ごとに行い、方向ごとにまとめて訳す。訳し先の言語で書かれた文は訳さずに残す
//! 長い文は `SegmentPlan` で節に分けて訳し、文ごとにまとめ直す

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use super::super::segment::SegmentPlan;
use super::super::{
    SegmentsOutput, TRANSLATE_SPLIT_TOKENS, TranslationOutput, is_cancel_requested,
};
use crate::detect::{
    DirectionMode, TranslationDirection, resolve_direction_in, resolve_lines_into,
    resolve_sentence_direction_in,
};
use crate::error::{Error, TranslateError};
use crate::glossary::{Glossary, GlossaryRestore};
use crate::layout::TextLayout;
use crate::resume::ResumeStore;

// ======================================================================
// 定数
// ======================================================================

/// 1 つの作業単位 (複製 1 つが一度に処理する塊) に載せる文の上限
///
/// `FuguMT` 本体の対話向け mini-batch (6) に近い。`CTranslate2` の `max_batch_size` にも使う
/// 1 回の `translate_batch` には、複製の数だけこの単位を載せる。取り消しはバッチの合間
pub(super) const TRANSLATE_BATCH_SENTENCES: usize = 8;
/// 1 つの作業単位の目安文字数。長い文が続くときのメモリと待ちを抑える
const TRANSLATE_BATCH_CHARS: usize = 2_000;
/// 段落ごとに訳すとき、これを超える段落は読点・カンマ・セミコロンで分けて訳す
///
/// 出力の上限 (原文の 3 倍・最大 4096) と文脈 8192 トークンに収まる目安
const PARAGRAPH_SPLIT_TOKENS: usize = 1_024;

// ======================================================================
// 推論の単位
// ======================================================================

/// 推論へ渡す単位
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Granularity {
    /// 文ごと。`CTranslate2` の翻訳モデル向けで、複数の文をまとめて推論する
    Sentence,
    /// 論理行 (段落) ごと。文脈を使える LLM (Hy-MT3) 向けで、1 件ずつ推論して取り消しも件ごとに見る
    Paragraph,
}

impl Granularity {
    /// 入力を行構成に分解する
    fn layout(self, text: &str) -> TextLayout {
        match self {
            Self::Sentence => TextLayout::parse(text),
            Self::Paragraph => TextLayout::parse_lines(text),
        }
    }

    /// これを超える単位は節に分けて訳す (トークン数)
    const fn split_tokens(self) -> usize {
        match self {
            Self::Sentence => TRANSLATE_SPLIT_TOKENS,
            Self::Paragraph => PARAGRAPH_SPLIT_TOKENS,
        }
    }

    /// 区切りの無い長い節を強制的に分けるか
    ///
    /// 文脈の上限を超えると推論が失敗する LLM だけが分ける
    const fn forces_split(self) -> bool {
        matches!(self, Self::Paragraph)
    }

    /// 複製 1 つが一度に推論する件数と目安文字数
    const fn batch_limits(self) -> (usize, usize) {
        match self {
            Self::Sentence => (TRANSLATE_BATCH_SENTENCES, TRANSLATE_BATCH_CHARS),
            Self::Paragraph => (1, 1),
        }
    }
}

// ======================================================================
// 推論バックエンド
// ======================================================================

/// 判定・分割・バッチ推論・結合を担う裏側
///
/// 本番は `CTranslate2`、テストは固定応答で経路だけを見る
pub(super) trait InferenceBackend {
    /// 指定方向の翻訳器をメモリへ載せる
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 載せる方向
    /// * `cancel` - 取得待ちの取り消し印
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 取り消し、取得失敗、または読み込み失敗
    fn ensure_loaded(
        &mut self,
        direction: TranslationDirection,
        cancel: &AtomicBool,
    ) -> Result<(), Error>;

    /// 1 バッチを訳す
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 使う方向
    /// * `batch` - このバッチの文
    ///
    /// # Returns
    /// * `Result<Vec<String>, Error>` - 文ごとの翻訳
    ///
    /// # Errors
    /// モデル未読み込み、件数不一致、または推論失敗
    fn translate_batch(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<String>, Error>;

    /// 1 バッチを訳し、件ごとに出力上限で切れたかも返す
    ///
    /// 既定は `translate_batch` の結果をそのまま使い、切れた件は無いものとする
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 使う方向
    /// * `batch` - このバッチの文
    /// * `cancel` - 取り消し印。推論の途中で止められる裏側だけが見る
    ///
    /// # Returns
    /// * `Result<Vec<(String, bool)>, Error>` - 文ごとの翻訳と、切れたか
    ///
    /// # Errors
    /// `translate_batch` と同じ。推論の途中で取り消された場合は `Cancelled`
    fn translate_batch_flagged(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
        _cancel: &AtomicBool,
    ) -> Result<Vec<(String, bool)>, Error> {
        Ok(self
            .translate_batch(direction, batch)?
            .into_iter()
            .map(|text| (text, false))
            .collect())
    }

    /// 出力上限で切れたかを推論側が返すか
    ///
    /// `true` なら `translate_batch_flagged` の結果で数え、固定の上限値による判定はしない
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    ///
    /// # Returns
    /// * `bool` - 既定は `false` (トークン数と固定の上限値で判定する)
    fn reports_truncation(&self) -> bool {
        false
    }

    /// 指定方向のモデルの複製数を返す
    ///
    /// 1 回の `translate_batch` には、複製の数だけ作業単位を載せて並列に処理させる
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 使う方向
    ///
    /// # Returns
    /// * `usize` - 複製数。複製しない、または読み込み前なら 1
    fn replicas(&self, _direction: TranslationDirection) -> usize {
        1
    }

    /// 推論へ渡す単位を返す
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    ///
    /// # Returns
    /// * `Granularity` - 既定は文ごと
    fn granularity(&self) -> Granularity {
        Granularity::Sentence
    }

    /// 英語・日本語以外も訳せるか
    ///
    /// `true` なら方向の自動判定で、訳せる言語の中から原文の言語を推定する
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    ///
    /// # Returns
    /// * `bool` - 既定は `false` (英日・日英だけ)
    fn multilingual(&self) -> bool {
        false
    }

    /// 読み込み済みのトークナイザで文字列のトークン数を数える
    ///
    /// 文末の `</s>` は含めない
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 使う方向
    /// * `text` - 数える文字列
    ///
    /// # Returns
    /// * `usize` - トークン数。数えられないときは見積もり
    fn count_tokens(&self, direction: TranslationDirection, text: &str) -> usize;

    /// 読み込み済みの出力側トークナイザで訳文のトークン数を数える
    ///
    /// 入力側と出力側で `SentencePiece` が違う系統のために分ける。既定は `count_tokens` と同じ数え方
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `direction` - 使う方向
    /// * `text` - 数える訳文
    ///
    /// # Returns
    /// * `usize` - トークン数。数えられないときは見積もり
    fn count_output_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.count_tokens(direction, text)
    }

    /// 複数文のときの進捗を出す
    ///
    /// # Arguments
    /// * `self` - 推論バックエンド
    /// * `from` - このバッチの先頭 (1 始まり)
    /// * `to` - このバッチの末尾 (1 始まり)
    /// * `total` - 全文数
    fn on_progress(&mut self, from: usize, to: usize, total: usize);
}

// ======================================================================
// 関数
// ======================================================================

/// 判定・分割・バッチ推論・結合までの推論経路を進める
///
/// 自動判定は文ごとに行い、方向ごとにまとめて訳す
/// 判定の根拠が弱い文は文書全体の方向に従う。用語集も文ごとの方向で退避・復元する
/// 訳し先だけを固定したときは、ほかに訳す文があれば、訳し先の言語で書かれた文を原文のまま残す
/// 方向が混在するときは、モデルの入れ替えを減らすため文書全体の方向を最後に訳す
/// モデル読み込みと 1 バッチの推論は `backend` に任せる
///
/// # Arguments
/// * `text` - 翻訳する入力
/// * `mode` - ユーザーが選んだ方向モード
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `backend` - 読み込みとバッチ推論
///
/// # Returns
/// * `Result<TranslationOutput, Error>` - 結合した翻訳結果
///
/// # Errors
/// 取り消し、空入力、読み込み失敗、件数不一致、または推論失敗
pub(super) fn run_inference_path(
    text: &str,
    mode: DirectionMode,
    glossary: &Glossary,
    cancel: &AtomicBool,
    backend: &mut impl InferenceBackend,
) -> Result<TranslationOutput, Error> {
    if is_cancel_requested(cancel) {
        return Err(Error::Cancelled);
    }

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(TranslateError::EmptyInput.into());
    }

    let layout = backend.granularity().layout(text);
    let sentences = layout.sentences();
    if sentences.is_empty() {
        return Err(TranslateError::EmptyInput.into());
    }

    let plan = DirectionPlan::new(mode, trimmed, &sentences, backend.multilingual());
    let primary = plan.primary;

    let order = plan.order();
    let mut parts = plan.initial_parts(&sentences);
    let mut truncated_sentences = 0_usize;
    let mut glossary_missed_sentences = 0_usize;
    let mut changed_literal_sentences = 0_usize;
    for &direction in &order {
        let indices = plan.indices(direction);
        if indices.is_empty() {
            continue;
        }
        if is_cancel_requested(cancel) {
            return Err(Error::Cancelled);
        }
        let group: Vec<&str> = indices.iter().map(|&index| sentences[index]).collect();
        let translated = translate_group(direction, &group, glossary, cancel, None, backend)?;
        truncated_sentences += translated.truncated;
        glossary_missed_sentences += count_flags(&translated.missed);
        changed_literal_sentences += count_flags(&translated.changed);
        for (index, part) in indices.into_iter().zip(translated.parts) {
            parts[index] = part;
        }
    }
    Ok(TranslationOutput {
        text: layout.render_directed(&plan.directions, &parts),
        direction: primary,
        // `order` は主な方向を最後に置くので、それを除いた残りが混在した方向
        other_directions: order[..order.len() - 1].to_vec(),
        truncated_sentences,
        glossary_missed_sentences,
        changed_literal_sentences,
    })
}

/// 段落の並びを、段落ごとの行構成を保って訳す
///
/// 全段落の文を 1 つの並びにして方向ごとにまとめて訳し、段落ごとに組み直す
/// 方向の決め方と混在時の順序は `run_inference_path` と同じ。進捗は全段落の文の通し番号で出す
/// 途中経過があれば、そこにある断片は推論せずに使い、訳した断片を足していく
///
/// # Arguments
/// * `segments` - 訳す段落
/// * `mode` - ユーザーが選んだ方向モード
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `resume` - 訳を覚え、覚えた訳を使う途中経過
/// * `backend` - 読み込みとバッチ推論
///
/// # Returns
/// * `Result<SegmentsOutput, Error>` - 段落ごとの訳。訳す文が無い段落は記号などを残す
///
/// # Errors
/// 取り消し、読み込み失敗、件数不一致、または推論失敗
pub(super) fn run_segments_path(
    segments: &[String],
    mode: DirectionMode,
    glossary: &Glossary,
    cancel: &AtomicBool,
    resume: Option<&ResumeStore>,
    backend: &mut impl InferenceBackend,
) -> Result<SegmentsOutput, Error> {
    if is_cancel_requested(cancel) {
        return Err(Error::Cancelled);
    }

    let granularity = backend.granularity();
    let layouts: Vec<TextLayout> = segments
        .iter()
        .map(|segment| granularity.layout(segment))
        .collect();
    let per_segment: Vec<Vec<&str>> = layouts.iter().map(TextLayout::sentences).collect();
    let sentences: Vec<&str> = per_segment.iter().flatten().copied().collect();
    if sentences.is_empty() {
        return Ok(SegmentsOutput {
            texts: layouts
                .iter()
                .map(|layout| layout.render_directed(&[], &[]))
                .collect(),
            direction: None,
            truncated_sentences: 0,
            glossary_missed: vec![0; layouts.len()],
            changed_literals: vec![0; layouts.len()],
        });
    }

    let plan = DirectionPlan::new(
        mode,
        &sentences.join("\n"),
        &sentences,
        backend.multilingual(),
    );
    let primary = plan.primary;

    let mut parts = plan.initial_parts(&sentences);
    let total = plan.translated_count();
    let mut truncated_sentences = 0_usize;
    let mut missed = vec![false; sentences.len()];
    let mut changed = vec![false; sentences.len()];
    let mut offset = 0_usize;
    for direction in plan.order() {
        let indices = plan.indices(direction);
        if indices.is_empty() {
            continue;
        }
        if is_cancel_requested(cancel) {
            return Err(Error::Cancelled);
        }
        let group: Vec<&str> = indices.iter().map(|&index| sentences[index]).collect();
        let mut shifted = ProgressOffset {
            inner: &mut *backend,
            offset,
            total,
        };
        let translated =
            translate_group(direction, &group, glossary, cancel, resume, &mut shifted)?;
        offset += group.len();
        truncated_sentences += translated.truncated;
        for (((index, part), miss), change) in indices
            .into_iter()
            .zip(translated.parts)
            .zip(translated.missed)
            .zip(translated.changed)
        {
            parts[index] = part;
            missed[index] = miss;
            changed[index] = change;
        }
    }

    let mut texts = Vec::with_capacity(layouts.len());
    let mut glossary_missed = Vec::with_capacity(layouts.len());
    let mut changed_literals = Vec::with_capacity(layouts.len());
    let mut start = 0_usize;
    for (layout, own) in layouts.iter().zip(&per_segment) {
        let end = start + own.len();
        glossary_missed.push(count_flags(&missed[start..end]));
        changed_literals.push(count_flags(&changed[start..end]));
        texts.push(layout.render_directed(&plan.directions[start..end], &parts[start..end]));
        start = end;
    }
    Ok(SegmentsOutput {
        texts,
        direction: Some(primary),
        truncated_sentences,
        glossary_missed,
        changed_literals,
    })
}

/// 文ごとの翻訳方向と、訳す順序の元になる主な方向
struct DirectionPlan {
    /// 主な方向。どの文も文書全体の方向と違うときは、先頭の文の方向
    primary: TranslationDirection,
    /// 文ごとの方向 (文の並びと同じ順)。残す文は主な方向
    directions: Vec<TranslationDirection>,
    /// 訳さずに原文を残す文か (文の並びと同じ順)
    kept: Vec<bool>,
}

impl DirectionPlan {
    /// 方向モードから、文書全体と文ごとの方向を決める
    ///
    /// # Arguments
    /// * `mode` - ユーザーが選んだ方向モード
    /// * `whole_text` - 文書全体の方向の判定に使う入力
    /// * `sentences` - 方向を決める文 (1 文以上)
    /// * `multilingual` - 訳せる言語の中から原文の言語を推定するか
    ///
    /// # Returns
    /// * `DirectionPlan` - 主な方向と文ごとの方向
    fn new(mode: DirectionMode, whole_text: &str, sentences: &[&str], multilingual: bool) -> Self {
        let whole = resolve_direction_in(mode, whole_text, multilingual);
        // 全文が訳し先の言語なら、残すと何も訳さないので自動の訳し先で訳す
        if let DirectionMode::Into(target) = mode
            && multilingual
            && let (primary, into) = resolve_lines_into(target, sentences, whole)
            && into.iter().any(Option::is_some)
        {
            // 残す文は訳し先の言語なので、行の結合では主な方向と同じ扱いにする
            let (directions, kept) = into
                .into_iter()
                .map(|own| (own.unwrap_or(primary), own.is_none()))
                .unzip();
            return Self {
                primary,
                directions,
                kept,
            };
        }
        let directions: Vec<TranslationDirection> = sentences
            .iter()
            .map(|sentence| resolve_sentence_direction_in(mode, sentence, whole, multilingual))
            .collect();
        let primary = if directions.contains(&whole) {
            whole
        } else {
            directions[0]
        };
        Self {
            primary,
            kept: vec![false; directions.len()],
            directions,
        }
    }

    /// 訳の並びの初期値を返す。残す文は原文、訳す文は空
    fn initial_parts(&self, sentences: &[&str]) -> Vec<String> {
        sentences
            .iter()
            .zip(&self.kept)
            .map(|(sentence, &keep)| {
                if keep {
                    (*sentence).to_owned()
                } else {
                    String::new()
                }
            })
            .collect()
    }

    /// 訳す文の数を返す
    fn translated_count(&self) -> usize {
        self.kept.iter().filter(|&&keep| !keep).count()
    }

    /// 方向ごとに訳す順序を返す
    ///
    /// 文に現れる方向を現れた順に並べ、モデルの入れ替えを減らすため主な方向を最後にする
    fn order(&self) -> Vec<TranslationDirection> {
        let mut order: Vec<TranslationDirection> = Vec::new();
        for (direction, &keep) in self.directions.iter().zip(&self.kept) {
            if !keep && *direction != self.primary && !order.contains(direction) {
                order.push(*direction);
            }
        }
        order.push(self.primary);
        order
    }

    /// 指定した方向に訳す文の番号を返す
    fn indices(&self, direction: TranslationDirection) -> Vec<usize> {
        self.directions
            .iter()
            .zip(&self.kept)
            .enumerate()
            .filter_map(|(index, (own, &keep))| (!keep && *own == direction).then_some(index))
            .collect()
    }
}

/// 方向ごとの進捗を全体の通し番号へずらす推論バックエンドの包み
///
/// 方向グループの中の番号に、前のグループまでの文数を足して渡す
struct ProgressOffset<'a, B> {
    /// 本来の推論バックエンド
    inner: &'a mut B,
    /// 前のグループまでに訳した文数
    offset: usize,
    /// 全段落の文数
    total: usize,
}

impl<B: InferenceBackend> InferenceBackend for ProgressOffset<'_, B> {
    fn ensure_loaded(
        &mut self,
        direction: TranslationDirection,
        cancel: &AtomicBool,
    ) -> Result<(), Error> {
        self.inner.ensure_loaded(direction, cancel)
    }

    fn translate_batch(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<String>, Error> {
        self.inner.translate_batch(direction, batch)
    }

    fn translate_batch_flagged(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
        cancel: &AtomicBool,
    ) -> Result<Vec<(String, bool)>, Error> {
        self.inner.translate_batch_flagged(direction, batch, cancel)
    }

    fn reports_truncation(&self) -> bool {
        self.inner.reports_truncation()
    }

    fn replicas(&self, direction: TranslationDirection) -> usize {
        self.inner.replicas(direction)
    }

    fn granularity(&self) -> Granularity {
        self.inner.granularity()
    }

    fn multilingual(&self) -> bool {
        self.inner.multilingual()
    }

    fn count_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.inner.count_tokens(direction, text)
    }

    fn count_output_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.inner.count_output_tokens(direction, text)
    }

    fn on_progress(&mut self, from: usize, to: usize, _total: usize) {
        self.inner
            .on_progress(self.offset + from, self.offset + to, self.total);
    }
}

/// 1 方向分の訳と件数
struct GroupOutput {
    /// 文ごとの訳
    parts: Vec<String>,
    /// 切り捨て疑いの文の数
    truncated: usize,
    /// 文ごとの、用語集の指定訳を適用できなかったか
    missed: Vec<bool>,
    /// 文ごとの、URL やメールアドレスが原文のまま残らなかったか
    changed: Vec<bool>,
}

/// 立っている印の数を返す
fn count_flags(flags: &[bool]) -> usize {
    flags.iter().filter(|&&flag| flag).count()
}

/// 同じ方向の文をまとめて訳す
///
/// 方向のモデルを読み込み、用語と URL・メールアドレスを退避してから訳して戻す
/// プレースホルダが崩れて戻せない文は、用語を退避せずに訳し直す
///
/// # Arguments
/// * `direction` - この文たちを訳す方向
/// * `sentences` - 同じ方向の文 (原文)
/// * `glossary` - 適用する用語集
/// * `cancel` - 取り消し印
/// * `resume` - 訳を覚え、覚えた訳を使う途中経過
/// * `backend` - 読み込みとバッチ推論
///
/// # Returns
/// * `Result<GroupOutput, Error>` - 文ごとの訳と件数
///
/// # Errors
/// 取り消し、読み込み失敗、件数不一致、または推論失敗
fn translate_group(
    direction: TranslationDirection,
    sentences: &[&str],
    glossary: &Glossary,
    cancel: &AtomicBool,
    resume: Option<&ResumeStore>,
    backend: &mut impl InferenceBackend,
) -> Result<GroupOutput, Error> {
    backend.ensure_loaded(direction, cancel)?;

    let protected: Vec<(String, GlossaryRestore)> = sentences
        .iter()
        .map(|sentence| glossary.protect(sentence, direction))
        .collect();
    let protected_sentences: Vec<&str> = protected.iter().map(|(text, _)| text.as_str()).collect();
    let (translated, mut truncated) = infer_sentences(
        direction,
        &protected_sentences,
        cancel,
        resume,
        true,
        backend,
    )?;

    let mut broken = Vec::new();
    let mut parts: Vec<String> = Vec::with_capacity(translated.len());
    for (index, (part, (_, restore))) in translated.iter().zip(&protected).enumerate() {
        // URL とメールアドレスだけの文は、モデルの出力を使わず原文のまま残す
        if restore.is_literal_only() {
            truncated[index] = false;
            parts.push(sentences[index].to_owned());
            continue;
        }
        parts.push(restore.restore(part).unwrap_or_else(|| {
            broken.push(index);
            String::new()
        }));
    }

    let mut missed = vec![false; sentences.len()];
    let mut changed = vec![false; sentences.len()];
    if !broken.is_empty() {
        let originals: Vec<&str> = broken.iter().map(|&index| sentences[index]).collect();
        // 文数の進捗は 1 回目で数え終えているので、訳し直しでは出さない
        let (retried, retried_truncated) =
            infer_sentences(direction, &originals, cancel, resume, false, backend)?;
        for ((index, part), cut) in broken.into_iter().zip(retried).zip(retried_truncated) {
            let (text, applied) = protected[index].1.apply_unprotected(&part);
            changed[index] = !protected[index].1.keeps_literals(&text);
            parts[index] = text;
            truncated[index] = cut;
            missed[index] = !applied;
        }
    }
    Ok(GroupOutput {
        parts,
        truncated: truncated.into_iter().filter(|&hit| hit).count(),
        missed,
        changed,
    })
}

/// 文の並びを分割してバッチで推論し、文ごとの訳と切り捨て疑いを返す
///
/// 同じ断片は 1 回だけ推論し、訳と切れたかを現れた全箇所へ使う
/// 進捗の番号はこの呼び出しの断片だけで数え、途中経過にあった断片と重複する断片は済んだものとして先に数える
///
/// # Arguments
/// * `direction` - 翻訳方向 (モデルは読み込み済み)
/// * `sentences` - モデルへ渡す文
/// * `cancel` - 取り消し印
/// * `resume` - 訳を覚え、覚えた訳を使う途中経過
/// * `report` - 進捗を出すか
/// * `backend` - バッチ推論
///
/// # Returns
/// * `Result<(Vec<String>, Vec<bool>), Error>` - 文ごとの訳と、切り捨て疑いがあるか
///
/// # Errors
/// 取り消し、件数不一致、または推論失敗
fn infer_sentences(
    direction: TranslationDirection,
    sentences: &[&str],
    cancel: &AtomicBool,
    resume: Option<&ResumeStore>,
    report: bool,
    backend: &mut impl InferenceBackend,
) -> Result<(Vec<String>, Vec<bool>), Error> {
    let granularity = backend.granularity();
    let plan = SegmentPlan::new(
        sentences,
        granularity.split_tokens(),
        granularity.forces_split(),
        |sentence| backend.count_tokens(direction, sentence),
    );
    let pieces = plan.pieces();
    let known: Vec<Option<String>> = pieces
        .iter()
        .map(|piece| resume.and_then(|store| store.lookup(direction, piece)))
        .collect();
    let (missing, slots) = unique_missing(pieces, &known);
    let reused = pieces.len() - missing.len();
    let replicas = backend.replicas(direction).max(1);
    let (batch_sentences, batch_chars) = granularity.batch_limits();
    let batches = chunk_sentences(
        &missing,
        batch_sentences.saturating_mul(replicas),
        batch_chars.saturating_mul(replicas),
    );
    let translated =
        map_batches_cancellable(&batches, missing.len(), cancel, |from, to, _, batch| {
            if report {
                backend.on_progress(reused + from, reused + to, pieces.len());
            }
            let flagged = backend.translate_batch_flagged(direction, batch, cancel)?;
            // 切れた訳は途中経過に残さず、再開時に訳し直す
            if let Some(store) = resume
                && flagged.len() == batch.len()
                && flagged.iter().all(|(_, cut)| !cut)
            {
                let parts: Vec<String> = flagged.iter().map(|(text, _)| text.clone()).collect();
                store.record(direction, batch, &parts);
            }
            Ok(flagged)
        })?;
    let (piece_parts, piece_cut): (Vec<String>, Vec<bool>) = known
        .into_iter()
        .zip(slots)
        .map(|(part, slot)| {
            part.map(|text| (text, false))
                .or_else(|| slot.and_then(|slot| translated.get(slot).cloned()))
                .unwrap_or_default()
        })
        .unzip();
    let truncated = if backend.reports_truncation() {
        plan.flagged_sentences(&piece_cut)
    } else {
        plan.truncated_sentences(
            &piece_parts,
            |text| backend.count_tokens(direction, text),
            |text| backend.count_output_tokens(direction, text),
        )
    };
    Ok((plan.merge(direction, &piece_parts), truncated))
}

/// 推論が要る断片を、重複を除いて現れた順に集める
///
/// # Arguments
/// * `pieces` - モデルへ渡す断片
/// * `known` - `pieces` と同じ順の、途中経過にあった訳
///
/// # Returns
/// * `(Vec<&str>, Vec<Option<usize>>)` - 推論する断片と、`pieces` と同じ順のその中の番号 (訳がある断片は `None`)
fn unique_missing<'a>(
    pieces: &[&'a str],
    known: &[Option<String>],
) -> (Vec<&'a str>, Vec<Option<usize>>) {
    let mut unique = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let slots = pieces
        .iter()
        .zip(known)
        .map(|(&piece, part)| {
            part.is_none().then(|| {
                *seen.entry(piece).or_insert_with(|| {
                    unique.push(piece);
                    unique.len() - 1
                })
            })
        })
        .collect();
    (unique, slots)
}

/// 文を件数と文字数でバッチに分ける
///
/// 1 文が文字数上限を超えても単独のバッチにする
///
/// # Arguments
/// * `sentences` - 分割済みの文
/// * `max_sentences` - 1 バッチの最大件数
/// * `max_chars` - 1 バッチの目安文字数
///
/// # Returns
/// * `Vec<Vec<&str>>` - 推論へ渡すバッチ
fn chunk_sentences<'a>(
    sentences: &[&'a str],
    max_sentences: usize,
    max_chars: usize,
) -> Vec<Vec<&'a str>> {
    let max_sentences = max_sentences.max(1);
    let mut batches = Vec::new();
    let mut current = Vec::new();
    let mut chars = 0_usize;

    for sentence in sentences {
        let next_chars = sentence.chars().count();
        let overflow_count = current.len() >= max_sentences;
        let overflow_chars = !current.is_empty() && chars.saturating_add(next_chars) > max_chars;
        if overflow_count || overflow_chars {
            batches.push(std::mem::take(&mut current));
            chars = 0;
        }
        current.push(*sentence);
        chars = chars.saturating_add(next_chars);
    }

    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

/// バッチごとに処理し、取り消し印があれば次のバッチの前で中断する
///
/// `from` / `to` は 1 始まりの文番号 (そのバッチの範囲)
///
/// # Arguments
/// * `batches` - 文のバッチ
/// * `sentence_total` - 全文数
/// * `cancel` - 取り消し印
/// * `map_batch` - 1 バッチを処理する関数
///
/// # Returns
/// * `Result<Vec<T>, Error>` - 全文の結果。取り消し時は `Cancelled`
///
/// # Errors
/// 取り消し、件数不一致、または `map_batch` が失敗した場合
fn map_batches_cancellable<T>(
    batches: &[Vec<&str>],
    sentence_total: usize,
    cancel: &AtomicBool,
    mut map_batch: impl FnMut(usize, usize, usize, &[&str]) -> Result<Vec<T>, Error>,
) -> Result<Vec<T>, Error> {
    let mut out = Vec::with_capacity(sentence_total);
    let mut done = 0_usize;
    for batch in batches {
        if is_cancel_requested(cancel) {
            return Err(Error::Cancelled);
        }
        let from = done.saturating_add(1);
        let to = done.saturating_add(batch.len());
        let mapped = map_batch(from, to, sentence_total, batch)?;
        if mapped.len() != batch.len() {
            return Err(TranslateError::CountMismatch.into());
        }
        done = to;
        out.extend(mapped);
    }
    if is_cancel_requested(cancel) {
        return Err(Error::Cancelled);
    }
    Ok(out)
}

/// 複数文のときの進捗文言を返す
///
/// # Arguments
/// * `from` - このバッチの先頭 (1 始まり)
/// * `to` - このバッチの末尾 (1 始まり)
/// * `total` - 全文数
///
/// # Returns
/// * `String` - `翻訳中 {from}/{total}…` または範囲付き
pub(super) fn translate_progress_text(from: usize, to: usize, total: usize) -> String {
    if from == to {
        format!("翻訳中 {from}/{total}…")
    } else {
        format!("翻訳中 {from}-{to}/{total}…")
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
