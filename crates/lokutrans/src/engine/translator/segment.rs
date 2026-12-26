//! 長い文を節に分けてモデルへ渡す断片を作る
//!
//! 上限に届きそうな文だけを読点・カンマ・セミコロンで分け、上限に収まるよう詰め直す
//! 断片の訳は元の文ごとにまとめ直し、行構成へ戻す側には文単位で渡す

use super::{TRANSLATE_MAX_DECODING_LENGTH, TRANSLATE_MAX_INPUT_LENGTH};
use crate::detect::{Language, TranslationDirection};
use crate::sentence::split_clauses;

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

/// 断片の訳を直前の断片へつなぐ方法
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// 節の区切りで分けた。文末記号を読点・カンマに置き換えてつなぐ
    Clause,
    /// 空白の位置で強制的に分けた。記号は足さず、空白を挟む言語では空白でつなぐ
    Word,
    /// 単語の途中などで強制的に分けた。記号も空白も足さずにつなぐ
    Raw,
}

/// 文をモデルへ渡す断片に分けた結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SegmentPlan<'a> {
    /// モデルへ渡す断片 (分けなかった文はそのまま 1 断片)
    pieces: Vec<&'a str>,
    /// 断片ごとの、直前の断片とのつなぎ方
    joins: Vec<Join>,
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
    /// `force` が真なら、区切りの無い長い節を文字数で強制的に分け、どの断片も `max_tokens` に収める
    /// 偽なら区切りの無い長い節はそのまま 1 断片にする
    ///
    /// # Arguments
    /// * `sentences` - 分割済みの文
    /// * `max_tokens` - 1 断片の目安トークン数
    /// * `force` - 区切りの無い長い節を強制的に分けるか
    /// * `count_tokens` - 文字列のトークン数を返す関数
    ///
    /// # Returns
    /// * `SegmentPlan` - 断片と元の文の対応
    pub(super) fn new(
        sentences: &[&'a str],
        max_tokens: usize,
        force: bool,
        count_tokens: impl Fn(&str) -> usize,
    ) -> Self {
        let mut pieces = Vec::with_capacity(sentences.len());
        let mut joins = Vec::with_capacity(sentences.len());
        let mut owners = Vec::with_capacity(sentences.len());
        for (index, sentence) in sentences.iter().enumerate() {
            if count_tokens(sentence) <= max_tokens {
                pieces.push(*sentence);
                joins.push(Join::Clause);
                owners.push(index);
                continue;
            }
            for (piece, join) in pack_clauses(sentence, max_tokens, force, &count_tokens) {
                pieces.push(piece);
                joins.push(join);
                owners.push(index);
            }
        }
        Self {
            pieces,
            joins,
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
    /// 節で分けた文は途中の断片の文末記号を読点・カンマに置き換えてつなぐ
    /// 強制分割した断片は記号を足さずにつなぐ
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `direction` - 翻訳方向
    /// * `parts` - `pieces` と同じ順の訳
    ///
    /// # Returns
    /// * `Vec<String>` - 元の文と同じ順の訳
    pub(super) fn merge(&self, direction: TranslationDirection, parts: &[String]) -> Vec<String> {
        let mut grouped: Vec<Vec<(&str, Join)>> = vec![Vec::new(); self.sentence_count];
        for ((owner, join), part) in self.owners.iter().zip(&self.joins).zip(parts) {
            grouped[*owner].push((part, *join));
        }
        grouped
            .into_iter()
            .map(|fragments| join_fragments(direction, &fragments))
            .collect()
    }

    /// 入力または出力の上限で切れた疑いがある元の文を調べる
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
    /// * `Vec<bool>` - 元の文ごとに、上限に届いたか
    pub(super) fn truncated_sentences(
        &self,
        parts: &[String],
        count_input: impl Fn(&str) -> usize,
        count_output: impl Fn(&str) -> usize,
    ) -> Vec<bool> {
        let mut flagged = vec![false; self.sentence_count];
        for ((owner, piece), part) in self.owners.iter().zip(&self.pieces).zip(parts) {
            if flagged[*owner] {
                continue;
            }
            flagged[*owner] = count_input(piece) >= TRANSLATE_MAX_INPUT_LENGTH
                || count_output(part) >= TRANSLATE_MAX_DECODING_LENGTH;
        }
        flagged
    }

    /// 推論側が切れたと返した断片を持つ元の文を調べる
    ///
    /// # Arguments
    /// * `self` - 分割結果
    /// * `cut` - `pieces` と同じ順の、切れたかどうか
    ///
    /// # Returns
    /// * `Vec<bool>` - 元の文ごとに、1 断片でも切れたか
    pub(super) fn flagged_sentences(&self, cut: &[bool]) -> Vec<bool> {
        let mut flagged = vec![false; self.sentence_count];
        for (owner, hit) in self.owners.iter().zip(cut) {
            flagged[*owner] |= *hit;
        }
        flagged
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
/// * `force` - 区切りの無い長い節を強制的に分けるか
/// * `count_tokens` - 文字列のトークン数を返す関数
///
/// # Returns
/// * `Vec<(&str, Join)>` - 前後の空白を落とした断片と、直前の断片とのつなぎ方
fn pack_clauses<'a>(
    sentence: &'a str,
    max_tokens: usize,
    force: bool,
    count_tokens: &impl Fn(&str) -> usize,
) -> Vec<(&'a str, Join)> {
    let mut pieces = Vec::new();
    let mut start = 0_usize;
    let mut end = 0_usize;
    let mut tokens = 0_usize;
    for clause in split_clauses(sentence) {
        let clause_tokens = count_tokens(clause);
        if force && clause_tokens > max_tokens {
            // 区切りの無い長い節は、詰めている断片を閉じてから文字数で強制的に分ける
            push_trimmed(&mut pieces, &sentence[start..end], Join::Clause);
            split_forced(&mut pieces, clause, max_tokens, count_tokens);
            end += clause.len();
            start = end;
            tokens = 0;
            continue;
        }
        if end > start && tokens.saturating_add(clause_tokens) > max_tokens {
            push_trimmed(&mut pieces, &sentence[start..end], Join::Clause);
            start = end;
            tokens = 0;
        }
        // 節は連続したスライスなので、長さを足せば元の文の範囲になる
        end += clause.len();
        tokens = tokens.saturating_add(clause_tokens);
    }
    push_trimmed(&mut pieces, &sentence[start..end], Join::Clause);
    pieces
}

/// 区切りの無い節を、`max_tokens` に収まる最長の文字列へ前から強制的に分ける
///
/// 空白があればその直後で切り、英字の連なり (単語・用語集のプレースホルダ) の途中では切らない
/// 1 文字でも上限を超える場合は、進めなくならないよう 1 文字を 1 断片にする
///
/// # Arguments
/// * `pieces` - 断片の追加先
/// * `clause` - 分ける節
/// * `max_tokens` - 1 断片の目安トークン数
/// * `count_tokens` - 文字列のトークン数を返す関数
fn split_forced<'a>(
    pieces: &mut Vec<(&'a str, Join)>,
    clause: &'a str,
    max_tokens: usize,
    count_tokens: &impl Fn(&str) -> usize,
) {
    let boundaries: Vec<usize> = clause
        .char_indices()
        .map(|(index, _)| index)
        .skip(1)
        .chain(std::iter::once(clause.len()))
        .collect();
    let mut from = 0_usize;
    let mut first = 0_usize;
    // 先頭の断片は、直前の節から続く (節の区切りで閉じ済み)
    let mut join = Join::Clause;
    while first < boundaries.len() {
        // 上限以内の最長の末尾を探す。先に探索の幅を倍々に広げ、1 断片の長さに比例する回数の計数で済ませる
        let (mut low, mut high) = (first, boundaries.len());
        let mut step = 1_usize;
        while low < boundaries.len() {
            let probe = first.saturating_add(step).min(boundaries.len());
            if count_tokens(&clause[from..boundaries[probe - 1]]) <= max_tokens {
                low = probe;
                step = step.saturating_mul(2);
            } else {
                high = probe - 1;
                break;
            }
        }
        // `low` は収まる位置、`high` は収まらない位置の手前。この間を二分探索で詰める
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if count_tokens(&clause[from..boundaries[mid - 1]]) <= max_tokens {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let (to, cut) = retreat_cut(clause, from, boundaries[low.max(first + 1) - 1]);
        push_trimmed(pieces, &clause[from..to], join);
        join = cut;
        from = to;
        first = boundaries.partition_point(|&boundary| boundary <= to);
    }
}

/// 切る位置が単語や用語集のプレースホルダの途中なら、手前の切れ目まで戻す
///
/// 直前の空白の後ろへ戻せればそこで切り、無ければ英字の連なりの先頭へ戻す
/// 戻す先が `from` 以前なら、そのまま切る
///
/// # Arguments
/// * `clause` - 分けている節
/// * `from` - 今の断片の開始位置
/// * `to` - 上限から決めた切る位置
///
/// # Returns
/// * `(usize, Join)` - 実際に切る位置と、その次の断片とのつなぎ方
fn retreat_cut(clause: &str, from: usize, to: usize) -> (usize, Join) {
    let Some(next) = clause[to..].chars().next() else {
        return (to, Join::Raw);
    };
    let prev = clause[..to].chars().next_back();
    if next.is_whitespace() || prev.is_some_and(char::is_whitespace) {
        return (to, Join::Word);
    }
    if let Some((pos, space)) = clause[from..to]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
    {
        let cut = from + pos + space.len_utf8();
        if cut > from {
            return (cut, Join::Word);
        }
    }
    if next.is_ascii_alphabetic() && prev.is_some_and(|ch| ch.is_ascii_alphabetic()) {
        let run_start = clause[from..to]
            .char_indices()
            .rev()
            .find(|(_, ch)| !ch.is_ascii_alphabetic())
            .map_or(from, |(pos, ch)| from + pos + ch.len_utf8());
        if run_start > from {
            return (run_start, Join::Raw);
        }
    }
    (to, Join::Raw)
}

fn push_trimmed<'a>(pieces: &mut Vec<(&'a str, Join)>, piece: &'a str, join: Join) {
    let trimmed = piece.trim();
    if !trimmed.is_empty() {
        pieces.push((trimmed, join));
    }
}

/// 1 文分の断片の訳をつなぐ
///
/// 節の区切りで分けた断片は、途中の断片の文末記号を落とし、区切りが無ければ読点・カンマを足す
/// 強制分割した断片は文の途中なので、記号を足さず、空白を挟む言語でも空白で分けた所だけ空白を入れる
///
/// # Arguments
/// * `direction` - 英日なら `、`、日英なら `,` を足す
/// * `fragments` - 1 文分の断片の訳と、直前の断片とのつなぎ方
///
/// # Returns
/// * `String` - つないだ訳
fn join_fragments(direction: TranslationDirection, fragments: &[(&str, Join)]) -> String {
    let separator = match direction.target_language() {
        Language::Ja => '、',
        Language::ZhHans | Language::ZhHant => '，',
        _ => ',',
    };
    let space = if direction.target_language().joins_without_space() {
        ""
    } else {
        " "
    };
    let mut out = String::new();
    for (index, (fragment, join)) in fragments.iter().enumerate() {
        let closes_clause = fragments
            .get(index + 1)
            .is_some_and(|(_, next)| *next == Join::Clause);
        let text = if closes_clause {
            // 途中の断片はモデルが付けた文末記号を落とし、区切りが無ければ足す
            let mut text = fragment
                .trim_end()
                .trim_end_matches(FRAGMENT_ENDERS)
                .trim_end()
                .to_owned();
            if !text.is_empty() && !text.ends_with(FRAGMENT_SEPARATORS) {
                text.push(separator);
            }
            text
        } else {
            (*fragment).to_owned()
        };
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() && *join != Join::Raw {
            out.push_str(space);
        }
        out.push_str(&text);
    }
    out
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(flags: &[bool]) -> usize {
        flags.iter().filter(|&&hit| hit).count()
    }

    /// 1 文字 1 トークンとして数える
    fn chars(text: &str) -> usize {
        text.chars().filter(|ch| !ch.is_whitespace()).count()
    }

    /// 上限以下の文は分けないこと
    #[test]
    fn plan_keeps_short_sentences_whole() {
        let plan = SegmentPlan::new(&["短い、文。", "次。"], 10, true, chars);
        assert_eq!(plan.pieces(), ["短い、文。", "次。"]);
    }

    /// 上限を超える文を節で分け、上限まで前から詰めること
    #[test]
    fn plan_packs_clauses_up_to_limit() {
        let plan = SegmentPlan::new(&["あいう、えお、かきくけ、こ。", "短い。"], 8, true, chars);
        assert_eq!(
            plan.pieces(),
            ["あいう、えお、", "かきくけ、こ。", "短い。"]
        );
        assert_eq!(plan.owners, vec![0, 0, 1]);
    }

    /// 強制分割しないときは、区切りの無い長い節をそのまま 1 断片にすること
    #[test]
    fn plan_keeps_unsplittable_clause_without_force() {
        let plan = SegmentPlan::new(&["あいうえおかきくけこ、さ。"], 4, false, chars);
        assert_eq!(plan.pieces(), ["あいうえおかきくけこ、", "さ。"]);
    }

    /// 区切りの無い長い節を上限の文字数で強制的に分けること
    #[test]
    fn plan_forces_split_of_unsplittable_clause() {
        let plan = SegmentPlan::new(&["あいうえおかきくけこ、さ。"], 4, true, chars);
        assert_eq!(plan.pieces(), ["あいうえ", "おかきく", "けこ、", "さ。"]);
        assert_eq!(plan.owners, vec![0, 0, 0, 0]);
    }

    /// 強制分割は空白があればその位置で切り、単語を分けないこと
    #[test]
    fn forced_split_prefers_whitespace() {
        let pieces = pack_clauses("aaaa bbbb cccc dddd", 10, true, &chars);
        let texts: Vec<&str> = pieces.iter().map(|(piece, _)| *piece).collect();
        assert_eq!(texts, ["aaaa bbbb", "cccc dddd"]);
        assert_eq!(pieces[1].1, Join::Word);
    }

    /// 非常に長い入力でも、計数の回数が断片の長さに比例して収まること
    #[test]
    fn forced_split_counts_in_proportion_to_piece_length() {
        let text = "a".repeat(20_000);
        let calls = std::cell::Cell::new(0_usize);
        let counted = |piece: &str| {
            calls.set(calls.get() + 1);
            chars(piece)
        };
        let pieces = pack_clauses(&text, 100, true, &counted);
        assert_eq!(pieces.len(), 200);
        // 1 断片あたり 2 * log2(100) 回ほど。残り全体を数えるなら桁違いに増える
        assert!(calls.get() < 200 * 20, "計数の回数: {}", calls.get());
    }

    /// 強制分割した断片をつなぐと元の文字列に戻ること
    ///
    /// 上限が 1 トークンでも進み、多バイト文字の途中で切らない
    #[test]
    fn forced_split_covers_all_text() {
        let text = "a".repeat(10) + &"い".repeat(7);
        for max in [1, 3, 5] {
            let pieces: Vec<&str> = pack_clauses(&text, max, true, &chars)
                .into_iter()
                .map(|(piece, _)| piece)
                .collect();
            assert_eq!(pieces.concat(), text);
            assert!(pieces.iter().all(|piece| chars(piece) <= max));
        }
    }

    /// 英文のカンマで分けた断片の前後の空白を落とすこと
    #[test]
    fn plan_trims_english_pieces() {
        let plan = SegmentPlan::new(&["aaaa bbbb, cccc dddd."], 9, true, chars);
        assert_eq!(plan.pieces(), ["aaaa bbbb,", "cccc dddd."]);
    }

    /// 断片の訳を元の文ごとにまとめ、途中の文末記号を区切りに置き換えること
    #[test]
    fn merge_joins_fragments_per_sentence() {
        let plan = SegmentPlan::new(&["あいう、えお。", "か。"], 4, true, chars);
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
            join_fragments(
                TranslationDirection::EnJa,
                &[("晴れていた。", Join::Clause), ("出かけた。", Join::Clause)]
            ),
            "晴れていた、出かけた。"
        );
        assert_eq!(
            join_fragments(
                TranslationDirection::EnJa,
                &[("晴れていて、", Join::Clause), ("出かけた。", Join::Clause)]
            ),
            "晴れていて、出かけた。"
        );
        assert_eq!(join_fragments(TranslationDirection::EnJa, &[]), "");
    }

    /// 強制分割した断片は、文末記号や区切りを足さずにつなぐこと
    ///
    /// 空白で分けた所だけ、空白を挟む言語では空白でつなぐ
    #[test]
    fn join_fragments_joins_forced_pieces_without_punctuation() {
        let raw = [
            ("https://example.com/a.", Join::Clause),
            ("b/c.", Join::Raw),
        ];
        assert_eq!(
            join_fragments(TranslationDirection::JaEn, &raw),
            "https://example.com/a.b/c."
        );
        let word = [("one two.", Join::Clause), ("three.", Join::Word)];
        assert_eq!(
            join_fragments(TranslationDirection::JaEn, &word),
            "one two. three."
        );
        assert_eq!(
            join_fragments(TranslationDirection::EnJa, &word),
            "one two.three."
        );
    }

    /// 切る位置が英字の連なり (用語集のプレースホルダなど) の途中なら、手前で切ること
    #[test]
    fn forced_split_keeps_placeholder_whole() {
        let pieces = pack_clauses("あいうえおZxqaかきくけこ", 8, true, &chars);
        let texts: Vec<&str> = pieces.iter().map(|(piece, _)| *piece).collect();
        assert_eq!(texts, ["あいうえお", "Zxqaかきくけ", "こ"]);
        assert_eq!(texts.concat(), "あいうえおZxqaかきくけこ");
    }

    /// どれか 1 断片でも上限に届いた文を 1 文と数えること
    #[test]
    fn count_truncated_counts_sentences_not_pieces() {
        let long = "あ".repeat(TRANSLATE_MAX_DECODING_LENGTH);
        let sentence = format!("{long}、{long}。");
        let plan = SegmentPlan::new(&[sentence.as_str(), "短い。"], 600, true, chars);
        assert_eq!(plan.pieces().len(), 3);
        let parts = vec![long.clone(), long, "short".to_owned()];
        assert_eq!(hits(&plan.truncated_sentences(&parts, chars, chars)), 1);

        let fine = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(hits(&plan.truncated_sentences(&fine, chars, chars)), 0);
    }

    /// 入力が上限以上の断片も切り捨て疑いと数えること
    #[test]
    fn count_truncated_flags_input_cap() {
        let source = "い".repeat(TRANSLATE_MAX_INPUT_LENGTH);
        let plan = SegmentPlan::new(&[source.as_str()], usize::MAX, true, chars);
        assert_eq!(
            hits(&plan.truncated_sentences(&["x".to_owned()], chars, chars)),
            1
        );
    }

    /// 訳は出力側の数え方で上限を見ること
    #[test]
    fn count_truncated_uses_output_counter_for_parts() {
        let plan = SegmentPlan::new(&["短い。"], usize::MAX, true, chars);
        let parts = vec!["x".to_owned()];
        // 入力側の数え方では届かなくても、出力側で上限なら数える
        let at_cap = |_: &str| TRANSLATE_MAX_DECODING_LENGTH;
        assert_eq!(hits(&plan.truncated_sentences(&parts, chars, at_cap)), 1);
        assert_eq!(hits(&plan.truncated_sentences(&parts, at_cap, chars)), 0);
    }

    /// 強制分割しないときは、区切りの無い長い文を出力上限超えと数えること
    #[test]
    fn count_oversized_flags_unsplittable_without_force() {
        let unsplittable = "い".repeat(TRANSLATE_MAX_DECODING_LENGTH);
        let plan = SegmentPlan::new(
            &[unsplittable.as_str()],
            TRANSLATE_MAX_DECODING_LENGTH / 2,
            false,
            chars,
        );
        assert_eq!(plan.count_oversized(chars), 1);
    }

    /// 区切りの無い文も強制分割で出力上限未満に収まること
    #[test]
    fn count_oversized_is_zero_after_forced_split() {
        let half = "あ".repeat(TRANSLATE_MAX_DECODING_LENGTH / 2);
        let splittable = format!("{half}、{half}、{half}。");
        let unsplittable = "い".repeat(TRANSLATE_MAX_DECODING_LENGTH * 3);
        let plan = SegmentPlan::new(
            &[splittable.as_str(), unsplittable.as_str()],
            TRANSLATE_MAX_DECODING_LENGTH / 2,
            true,
            chars,
        );
        assert_eq!(plan.count_oversized(chars), 0);
    }

    /// 上限が出力上限以上なら、分けられない文を数えること
    #[test]
    fn count_oversized_flags_pieces_over_output_cap() {
        let unsplittable = "い".repeat(TRANSLATE_MAX_DECODING_LENGTH);
        let plan = SegmentPlan::new(&[unsplittable.as_str()], usize::MAX, true, chars);
        assert_eq!(plan.count_oversized(chars), 1);
    }
}
