//! 長い文を節に分けてモデルへ渡す断片を作る
//!
//! 上限に届きそうな文だけを読点・カンマ・セミコロンで分け、上限に収まるよう詰め直す
//! 断片の訳は元の文ごとにまとめ直し、行構成へ戻す側には文単位で渡す

use super::{TRANSLATE_MAX_DECODING_LENGTH, TRANSLATE_MAX_INPUT_LENGTH};
use crate::detect::{Language, TranslationDirection};
use crate::sentence::{join_translations, split_clauses};

// ======================================================================
// 定数
// ======================================================================

/// 途中の断片の訳から落とす文末記号
const FRAGMENT_ENDERS: [char; 3] = ['.', '。', '．'];
/// 途中の断片の訳がこれで終わっていれば区切りを足さない
const FRAGMENT_SEPARATORS: [char; 6] = [',', '、', '，', ';', '；', ':'];

// ======================================================================
// 型
// ======================================================================

/// 文をモデルへ渡す断片に分けた結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SegmentPlan<'a> {
    /// モデルへ渡す断片 (分けなかった文はそのまま 1 断片)
    pieces: Vec<&'a str>,
    /// 断片ごとの元の文の番号
    owners: Vec<usize>,
    /// 元の文の数
    sentence_count: usize,
}

// ======================================================================
// 関数
// ======================================================================

impl<'a> SegmentPlan<'a> {
    /// 上限を超える文だけを節に分けて断片を作る
    ///
    /// 節は前から詰め、`max_tokens` を超える手前で次の断片にする
    /// 区切りの無い長い節はそのまま 1 断片にする
    ///
    /// # Arguments
    /// * `sentences` - 分割済みの文
    /// * `max_tokens` - 1 断片の目安トークン数
    /// * `count_tokens` - 文字列のトークン数を返す関数
    ///
    /// # Returns
    /// * `SegmentPlan` - 断片と元の文の対応
    pub(super) fn new(
        sentences: &[&'a str],
        max_tokens: usize,
        count_tokens: impl Fn(&str) -> usize,
    ) -> Self {
        let mut pieces = Vec::with_capacity(sentences.len());
        let mut owners = Vec::with_capacity(sentences.len());
        for (index, sentence) in sentences.iter().enumerate() {
            if count_tokens(sentence) <= max_tokens {
                pieces.push(*sentence);
                owners.push(index);
                continue;
            }
            for piece in pack_clauses(sentence, max_tokens, &count_tokens) {
                pieces.push(piece);
                owners.push(index);
            }
        }
        Self {
            pieces,
            owners,
            sentence_count: sentences.len(),
        }
    }

    /// モデルへ渡す断片を返す
    ///
    /// # Arguments
    /// * `self` - 分割結果
    ///
    /// # Returns
    /// * `&[&str]` - 断片
    pub(super) fn pieces(&self) -> &[&'a str] {
        &self.pieces
    }

    /// 断片の訳を元の文ごとにまとめる
    ///
    /// 分けた文は途中の断片の文末記号を読点・カンマに置き換えてつなぐ
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `direction` - 翻訳方向
    /// * `parts` - `pieces` と同じ順の訳
    ///
    /// # Returns
    /// * `Vec<String>` - 元の文と同じ順の訳
    pub(super) fn merge(&self, direction: TranslationDirection, parts: &[String]) -> Vec<String> {
        let mut grouped: Vec<Vec<&str>> = vec![Vec::new(); self.sentence_count];
        for (owner, part) in self.owners.iter().zip(parts) {
            grouped[*owner].push(part);
        }
        grouped
            .into_iter()
            .map(|fragments| join_fragments(direction, &fragments))
            .collect()
    }

    /// 入力または出力の上限で切れた疑いがある元の文の数を数える
    ///
    /// 分けた文はどれか 1 断片でも上限に届いていれば 1 文と数える
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `parts` - `pieces` と同じ順の訳
    /// * `count_input` - 断片のトークン数を返す関数
    /// * `count_output` - 訳のトークン数を返す関数
    ///
    /// # Returns
    /// * `usize` - 上限に届いた元の文の数
    pub(super) fn count_truncated(
        &self,
        parts: &[String],
        count_input: impl Fn(&str) -> usize,
        count_output: impl Fn(&str) -> usize,
    ) -> usize {
        let mut flagged = vec![false; self.sentence_count];
        for ((owner, piece), part) in self.owners.iter().zip(&self.pieces).zip(parts) {
            if flagged[*owner] {
                continue;
            }
            flagged[*owner] = count_input(piece) >= TRANSLATE_MAX_INPUT_LENGTH
                || count_output(part) >= TRANSLATE_MAX_DECODING_LENGTH;
        }
        flagged.into_iter().filter(|hit| *hit).count()
    }

    /// 推論側が切れたと返した断片を持つ元の文の数を数える
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `cut` - `pieces` と同じ順の、切れたかどうか
    ///
    /// # Returns
    /// * `usize` - 1 断片でも切れた元の文の数
    pub(super) fn count_flagged(&self, cut: &[bool]) -> usize {
        let mut flagged = vec![false; self.sentence_count];
        for (owner, hit) in self.owners.iter().zip(cut) {
            flagged[*owner] |= *hit;
        }
        flagged.into_iter().filter(|hit| *hit).count()
    }

    /// 分けても出力上限に届きそうな元の文の数を数える
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `count_tokens` - 文字列のトークン数を返す関数
    ///
    /// # Returns
    /// * `usize` - 区切りの無い部分が出力上限以上の元の文の数
    pub(super) fn count_oversized(&self, count_tokens: impl Fn(&str) -> usize) -> usize {
        let mut flagged = vec![false; self.sentence_count];
        for (owner, piece) in self.owners.iter().zip(&self.pieces) {
            if !flagged[*owner] {
                flagged[*owner] = count_tokens(piece) >= TRANSLATE_MAX_DECODING_LENGTH;
            }
        }
        flagged.into_iter().filter(|hit| *hit).count()
    }
}

/// 1 文を節に分け、`max_tokens` に収まるよう前から詰める
///
/// # Arguments
/// * `sentence` - 分ける 1 文
/// * `max_tokens` - 1 断片の目安トークン数
/// * `count_tokens` - 文字列のトークン数を返す関数
///
/// # Returns
/// * `Vec<&str>` - 前後の空白を落とした断片
fn pack_clauses<'a>(
    sentence: &'a str,
    max_tokens: usize,
    count_tokens: &impl Fn(&str) -> usize,
) -> Vec<&'a str> {
    let mut pieces = Vec::new();
    let mut start = 0_usize;
    let mut end = 0_usize;
    let mut tokens = 0_usize;
    for clause in split_clauses(sentence) {
        let clause_tokens = count_tokens(clause);
        if end > start && tokens.saturating_add(clause_tokens) > max_tokens {
            push_trimmed(&mut pieces, &sentence[start..end]);
            start = end;
            tokens = 0;
        }
        // 節は連続したスライスなので、長さを足せば元の文の範囲になる
        end += clause.len();
        tokens = tokens.saturating_add(clause_tokens);
    }
    push_trimmed(&mut pieces, &sentence[start..end]);
    pieces
}

fn push_trimmed<'a>(pieces: &mut Vec<&'a str>, piece: &'a str) {
    let trimmed = piece.trim();
    if !trimmed.is_empty() {
        pieces.push(trimmed);
    }
}

/// 1 文分の断片の訳をつなぐ
///
/// 途中の断片はモデルが付けた文末記号を落とし、区切りが無ければ読点・カンマを足す
///
/// # Arguments
/// * `direction` - 英日なら `、`、日英なら `,` を足す
/// * `fragments` - 1 文分の断片の訳
///
/// # Returns
/// * `String` - つないだ訳
fn join_fragments(direction: TranslationDirection, fragments: &[&str]) -> String {
    let Some((last, init)) = fragments.split_last() else {
        return String::new();
    };
    if init.is_empty() {
        return (*last).to_owned();
    }
    let separator = match direction.target_language() {
        Language::Ja => '、',
        Language::ZhHans | Language::ZhHant => '，',
        _ => ',',
    };
    let mut parts: Vec<String> = init
        .iter()
        .map(|fragment| {
            let mut text = fragment
                .trim_end()
                .trim_end_matches(FRAGMENT_ENDERS)
                .trim_end()
                .to_owned();
            if !text.is_empty() && !text.ends_with(FRAGMENT_SEPARATORS) {
                text.push(separator);
            }
            text
        })
        .filter(|text| !text.is_empty())
        .collect();
    parts.push((*last).to_owned());
    join_translations(direction, &parts)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 文字 1 トークンとして数える
    fn chars(text: &str) -> usize {
        text.chars().filter(|ch| !ch.is_whitespace()).count()
    }

    /// 上限以下の文は分けないこと
    #[test]
    fn plan_keeps_short_sentences_whole() {
        let plan = SegmentPlan::new(&["短い、文。", "次。"], 10, chars);
        assert_eq!(plan.pieces(), ["短い、文。", "次。"]);
    }

    /// 上限を超える文を節で分け、上限まで前から詰めること
    #[test]
    fn plan_packs_clauses_up_to_limit() {
        let plan = SegmentPlan::new(&["あいう、えお、かきくけ、こ。", "短い。"], 8, chars);
        assert_eq!(
            plan.pieces(),
            ["あいう、えお、", "かきくけ、こ。", "短い。"]
        );
        assert_eq!(plan.owners, vec![0, 0, 1]);
    }

    /// 区切りの無い長い節はそのまま 1 断片にすること
    #[test]
    fn plan_keeps_unsplittable_clause() {
        let plan = SegmentPlan::new(&["あいうえおかきくけこ、さ。"], 4, chars);
        assert_eq!(plan.pieces(), ["あいうえおかきくけこ、", "さ。"]);
    }

    /// 英文のカンマで分けた断片の前後の空白を落とすこと
    #[test]
    fn plan_trims_english_pieces() {
        let plan = SegmentPlan::new(&["aaaa bbbb, cccc dddd."], 9, chars);
        assert_eq!(plan.pieces(), ["aaaa bbbb,", "cccc dddd."]);
    }

    /// 断片の訳を元の文ごとにまとめ、途中の文末記号を区切りに置き換えること
    #[test]
    fn merge_joins_fragments_per_sentence() {
        let plan = SegmentPlan::new(&["あいう、えお。", "か。"], 3, chars);
        assert_eq!(plan.pieces(), ["あいう、", "えお。", "か。"]);
        let parts = vec![
            "It is sunny.".to_owned(),
            "we went out.".to_owned(),
            "Done.".to_owned(),
        ];
        assert_eq!(
            plan.merge(TranslationDirection::JaEn, &parts),
            vec!["It is sunny, we went out.".to_owned(), "Done.".to_owned()]
        );
    }

    /// 英日では途中の句点を読点に置き換え、既にある区切りは重ねないこと
    #[test]
    fn join_fragments_uses_japanese_comma() {
        assert_eq!(
            join_fragments(TranslationDirection::EnJa, &["晴れていた。", "出かけた。"]),
            "晴れていた、出かけた。"
        );
        assert_eq!(
            join_fragments(TranslationDirection::EnJa, &["晴れていて、", "出かけた。"]),
            "晴れていて、出かけた。"
        );
        assert_eq!(join_fragments(TranslationDirection::EnJa, &[]), "");
    }

    /// どれか 1 断片でも上限に届いた文を 1 文と数えること
    #[test]
    fn count_truncated_counts_sentences_not_pieces() {
        let long = "あ".repeat(TRANSLATE_MAX_DECODING_LENGTH);
        let sentence = format!("{long}、{long}。");
        let plan = SegmentPlan::new(&[sentence.as_str(), "短い。"], 600, chars);
        assert_eq!(plan.pieces().len(), 3);
        let parts = vec![long.clone(), long, "short".to_owned()];
        assert_eq!(plan.count_truncated(&parts, chars, chars), 1);

        let fine = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(plan.count_truncated(&fine, chars, chars), 0);
    }

    /// 入力が上限以上の断片も切り捨て疑いと数えること
    #[test]
    fn count_truncated_flags_input_cap() {
        let source = "い".repeat(TRANSLATE_MAX_INPUT_LENGTH);
        let plan = SegmentPlan::new(&[source.as_str()], usize::MAX, chars);
        assert_eq!(plan.count_truncated(&["x".to_owned()], chars, chars), 1);
    }

    /// 訳は出力側の数え方で上限を見ること
    #[test]
    fn count_truncated_uses_output_counter_for_parts() {
        let plan = SegmentPlan::new(&["短い。"], usize::MAX, chars);
        let parts = vec!["x".to_owned()];
        // 入力側の数え方では届かなくても、出力側で上限なら数える
        let at_cap = |_: &str| TRANSLATE_MAX_DECODING_LENGTH;
        assert_eq!(plan.count_truncated(&parts, chars, at_cap), 1);
        assert_eq!(plan.count_truncated(&parts, at_cap, chars), 0);
    }

    /// 分けても出力上限以上の部分が残る文だけを数えること
    #[test]
    fn count_oversized_ignores_splittable_sentences() {
        let half = "あ".repeat(TRANSLATE_MAX_DECODING_LENGTH / 2);
        let splittable = format!("{half}、{half}、{half}。");
        let unsplittable = "い".repeat(TRANSLATE_MAX_DECODING_LENGTH);
        let plan = SegmentPlan::new(
            &[splittable.as_str(), unsplittable.as_str()],
            TRANSLATE_MAX_DECODING_LENGTH / 2,
            chars,
        );
        assert_eq!(plan.count_oversized(chars), 1);
    }
}
