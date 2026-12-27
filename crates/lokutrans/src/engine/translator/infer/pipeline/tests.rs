//! `pipeline` のテスト

use std::sync::atomic::Ordering;

use super::*;
use crate::detect::Language;
use crate::glossary::GlossaryScope;
use crate::translator::estimate_spm_tokens;

/// 件数上限でバッチを分けること
#[test]
fn chunk_sentences_splits_by_count() {
    let batches = chunk_sentences(&["a", "b", "c", "d"], 2, 10_000);
    assert_eq!(batches, vec![vec!["a", "b"], vec!["c", "d"]]);
}

/// 文字数上限でバッチを分けること
#[test]
fn chunk_sentences_splits_by_chars() {
    let batches = chunk_sentences(&["あい", "うえ", "お"], 8, 2);
    assert_eq!(batches, vec![vec!["あい"], vec!["うえ"], vec!["お"]]);
}

/// 文字数上限を超える 1 文は単独バッチにすること
#[test]
fn chunk_sentences_keeps_oversized_sentence() {
    let batches = chunk_sentences(&["あいうえお", "か"], 8, 3);
    assert_eq!(batches, vec![vec!["あいうえお"], vec!["か"]]);
}

/// 進捗文言が単一文と範囲で分かれること
#[test]
fn translate_progress_text_uses_range_for_batch() {
    assert_eq!(translate_progress_text(3, 3, 10), "翻訳中 3/10…");
    assert_eq!(translate_progress_text(1, 8, 20), "翻訳中 1-8/20…");
}

/// 取り消し印があれば最初のバッチの前で中断すること
#[test]
fn map_batches_stops_before_first_when_cancelled() {
    let batches = vec![vec!["a"], vec!["b"]];
    let cancel = AtomicBool::new(true);
    let mut calls = 0_usize;
    let result = map_batches_cancellable(&batches, 2, &cancel, |_, _, _, batch| {
        calls += 1;
        Ok(batch.iter().map(|text| (*text).to_owned()).collect())
    });
    assert!(result.expect_err("cancelled").is_cancelled());
    assert_eq!(calls, 0);
}

/// 途中で取り消すとそれ以降のバッチを訳さないこと
#[test]
fn map_batches_stops_after_cancel_midway() {
    let batches = vec![vec!["a", "b"], vec!["c"]];
    let cancel = AtomicBool::new(false);
    let mut calls = 0_usize;
    let result = map_batches_cancellable(&batches, 3, &cancel, |from, _, _, batch| {
        calls += 1;
        if from == 1 {
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(batch.iter().map(|text| (*text).to_owned()).collect())
    });
    assert!(result.expect_err("cancelled").is_cancelled());
    assert_eq!(calls, 1);
}

/// 取り消しが無ければ全文を順に返すこと
#[test]
fn map_batches_translates_all_when_not_cancelled() {
    let batches = vec![vec!["a", "b"], vec!["c"]];
    let cancel = AtomicBool::new(false);
    let result = map_batches_cancellable(&batches, 3, &cancel, |_, _, _, batch| {
        Ok(batch.iter().map(|text| (*text).to_owned()).collect())
    })
    .expect("ok");
    assert_eq!(result, vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]);
}

/// バッチ結果の件数が入力と違うときは失敗すること
#[test]
fn map_batches_rejects_mismatched_output_count() {
    let batches = vec![vec!["a", "b"]];
    let cancel = AtomicBool::new(false);
    let result = map_batches_cancellable(&batches, 2, &cancel, |_, _, _, _| {
        Ok(vec!["only-one".to_owned()])
    });
    assert!(result.is_err());
    assert!(!result.expect_err("count").is_cancelled());
}

/// モック推論の失敗モード
#[derive(Clone, Copy)]
enum MockFail {
    /// 成功
    None,
    /// 読み込み失敗
    Ensure,
    /// 推論失敗
    Inference,
    /// バッチ件数不一致
    CountMismatch,
}

/// 固定応答の推論バックエンド
struct MockBackend {
    fail: MockFail,
    /// 文ごとに返す上書き。`None` なら方向タグ付きの原文
    output_override: Option<String>,
    /// 読み込みを求められた方向 (順)
    loaded: Vec<TranslationDirection>,
    seen_batches: Vec<(TranslationDirection, Vec<String>)>,
    progress: Vec<(usize, usize, usize)>,
    /// 報告するモデルの複製数
    replicas: usize,
    /// 報告する推論の単位
    granularity: Granularity,
    /// 英語・日本語以外も訳せると報告するか
    multilingual: bool,
    /// `Some(切れたか)` なら推論側が切れを返す推論として振る舞う
    reported_cut: Option<bool>,
    /// 訳に含まれる綴りを壊す (置き換え前, 置き換え後)
    mangle: Option<(&'static str, &'static str)>,
}

impl MockBackend {
    fn new(fail: MockFail) -> Self {
        Self {
            reported_cut: None,
            fail,
            output_override: None,
            loaded: Vec::new(),
            seen_batches: Vec::new(),
            progress: Vec::new(),
            replicas: 1,
            granularity: Granularity::Sentence,
            multilingual: false,
            mangle: None,
        }
    }

    fn with_output(output: impl Into<String>) -> Self {
        Self {
            reported_cut: None,
            fail: MockFail::None,
            output_override: Some(output.into()),
            loaded: Vec::new(),
            seen_batches: Vec::new(),
            progress: Vec::new(),
            replicas: 1,
            granularity: Granularity::Sentence,
            multilingual: false,
            mangle: None,
        }
    }
}

impl InferenceBackend for MockBackend {
    fn ensure_loaded(
        &mut self,
        direction: TranslationDirection,
        _cancel: &AtomicBool,
    ) -> Result<(), Error> {
        self.loaded.push(direction);
        if matches!(self.fail, MockFail::Ensure) {
            return Err(TranslateError::ModelNotLoaded(direction).into());
        }
        Ok(())
    }

    fn translate_batch(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
    ) -> Result<Vec<String>, Error> {
        self.seen_batches.push((
            direction,
            batch
                .iter()
                .map(|sentence| (*sentence).to_owned())
                .collect(),
        ));
        match self.fail {
            MockFail::Inference => {
                Err(TranslateError::Inference("mock inference".to_owned()).into())
            }
            MockFail::CountMismatch => Ok(vec!["only-one".to_owned()]),
            MockFail::Ensure | MockFail::None => {
                if let Some(output) = &self.output_override {
                    return Ok(batch.iter().map(|_| output.clone()).collect());
                }
                Ok(batch
                    .iter()
                    .map(|sentence| {
                        let tagged = tag_sentence(direction, sentence);
                        match self.mangle {
                            Some((from, to)) => tagged.replace(from, to),
                            None => tagged,
                        }
                    })
                    .collect())
            }
        }
    }

    fn translate_batch_flagged(
        &mut self,
        direction: TranslationDirection,
        batch: &[&str],
        _cancel: &AtomicBool,
    ) -> Result<Vec<(String, bool)>, Error> {
        let cut = self.reported_cut.unwrap_or(false);
        Ok(self
            .translate_batch(direction, batch)?
            .into_iter()
            .map(|text| (text, cut))
            .collect())
    }

    fn reports_truncation(&self) -> bool {
        self.reported_cut.is_some()
    }

    fn replicas(&self, _direction: TranslationDirection) -> usize {
        self.replicas
    }

    fn granularity(&self) -> Granularity {
        self.granularity
    }

    fn multilingual(&self) -> bool {
        self.multilingual
    }

    fn count_tokens(&self, _direction: TranslationDirection, text: &str) -> usize {
        estimate_spm_tokens(text)
    }

    fn on_progress(&mut self, from: usize, to: usize, total: usize) {
        self.progress.push((from, to, total));
    }
}

/// 方向が入れ替わっていないことを見やすくするタグ付き原文
fn tag_sentence(direction: TranslationDirection, sentence: &str) -> String {
    match direction {
        TranslationDirection::EnJa => format!("日:{sentence}"),
        TranslationDirection::JaEn => format!("En:{sentence}"),
        TranslationDirection::Other(_) => format!("{}:{sentence}", direction.target_code()),
    }
}

fn infer(
    text: &str,
    mode: DirectionMode,
    backend: &mut MockBackend,
) -> Result<TranslationOutput, Error> {
    run_inference_path(
        text,
        mode,
        &Glossary::default(),
        &AtomicBool::new(false),
        backend,
    )
}

/// 空と空白だけの入力は翻訳しないこと
#[test]
fn inference_path_rejects_empty_input() {
    let mut backend = MockBackend::new(MockFail::None);
    let empty = infer("", DirectionMode::Auto, &mut backend).expect_err("empty");
    assert!(matches!(
        empty,
        Error::Translate(TranslateError::EmptyInput)
    ));
    let blank = infer("   \n\t  ", DirectionMode::EnJa, &mut backend).expect_err("blank");
    assert!(matches!(
        blank,
        Error::Translate(TranslateError::EmptyInput)
    ));
    assert_eq!(backend.seen_batches.len(), 0);
}

/// 開始前の取り消しは読み込みも推論もしないこと
#[test]
fn inference_path_cancels_before_ensure() {
    let mut backend = MockBackend::new(MockFail::None);
    let cancel = AtomicBool::new(true);
    let error = run_inference_path(
        "Hello.",
        DirectionMode::Auto,
        &Glossary::default(),
        &cancel,
        &mut backend,
    )
    .expect_err("cancelled");
    assert!(error.is_cancelled());
    assert_eq!(backend.seen_batches.len(), 0);
}

/// 自動判定の英語は英日になり、結果が空にならないこと
#[test]
fn inference_path_auto_english_is_en_ja_and_not_empty() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer("Hello.", DirectionMode::Auto, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::EnJa);
    assert_eq!(output.text, "日:Hello.");
    assert_ne!(output.text, "");
    assert_eq!(output.truncated_sentences, 0);
    assert_eq!(backend.seen_batches.len(), 1);
    assert_eq!(backend.seen_batches[0].0, TranslationDirection::EnJa);
}

/// 自動判定の日本語は日英になり、結果が空にならないこと
#[test]
fn inference_path_auto_japanese_is_ja_en_and_not_empty() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer("こんにちは。", DirectionMode::Auto, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::JaEn);
    assert_eq!(output.text, "En:こんにちは。");
    assert_ne!(output.text, "");
    assert_eq!(backend.seen_batches[0].0, TranslationDirection::JaEn);
}

/// 日本語の文書中の英語の段落は、英日で訳すこと
///
/// 文書全体の方向 (日英) を主とし、モデルの入れ替えを減らすため英日を先に訳す
#[test]
fn inference_path_auto_translates_each_paragraph_by_its_language() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "これは日本語の段落です。\n\nThis is an English paragraph.\n\n次も日本語です。";
    let output = infer(text, DirectionMode::Auto, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::JaEn);
    assert!(output.is_mixed());
    assert_eq!(
        output.text,
        "En:これは日本語の段落です。\n\n日:This is an English paragraph.\n\nEn:次も日本語です。"
    );
    assert_eq!(
        backend.loaded,
        vec![TranslationDirection::EnJa, TranslationDirection::JaEn]
    );
    assert_eq!(backend.seen_batches.len(), 2);
    assert_eq!(backend.seen_batches[0].0, TranslationDirection::EnJa);
    assert_eq!(
        backend.seen_batches[0].1,
        vec!["This is an English paragraph."]
    );
    assert_eq!(
        backend.seen_batches[1].1,
        vec!["これは日本語の段落です。", "次も日本語です。"]
    );
}

/// 同じ行の日英混在は、文ごとの方向に応じた区切りでつなぐこと
#[test]
fn inference_path_auto_joins_mixed_sentences_in_a_line() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "これは日本語の文です。This is an English sentence.";
    let output = infer(text, DirectionMode::Auto, &mut backend).expect("ok");
    assert!(output.is_mixed());
    assert_eq!(
        output.text,
        "En:これは日本語の文です。 日:This is an English sentence."
    );
}

/// 判定の根拠が弱い文は文書全体の方向に従うこと
#[test]
fn inference_path_auto_weak_sentences_follow_whole_direction() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "これは日本語の文です。\n\nRust\n\n東京都庁";
    let output = infer(text, DirectionMode::Auto, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::JaEn);
    assert!(!output.is_mixed());
    assert_eq!(
        output.text,
        "En:これは日本語の文です。\n\nEn:Rust\n\nEn:東京都庁"
    );
    assert_eq!(backend.loaded, vec![TranslationDirection::JaEn]);
}

/// 手動方向では文の言語によらず一方向で訳すこと
#[test]
fn inference_path_manual_direction_is_never_mixed() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "これは日本語の文です。\n\nThis is an English sentence.";
    let output = infer(text, DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::JaEn);
    assert!(!output.is_mixed());
    assert_eq!(backend.loaded, vec![TranslationDirection::JaEn]);
}

/// 用語集は文ごとの方向で退避し、訳したあとに戻すこと
#[test]
fn inference_path_applies_glossary_by_sentence_direction() {
    let mut glossary = Glossary::default();
    glossary
        .add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
        .expect("add");
    let mut backend = MockBackend::new(MockFail::None);
    let text = "これは日本語の文です。\n\nUse OpenAI in this English sentence.";
    let output = run_inference_path(
        text,
        DirectionMode::Auto,
        &glossary,
        &AtomicBool::new(false),
        &mut backend,
    )
    .expect("ok");
    assert!(output.is_mixed());
    // 英語の段落は英日の向きで退避され、モデルには語句が渡らない
    let en_ja_batch = &backend.seen_batches[0];
    assert_eq!(en_ja_batch.0, TranslationDirection::EnJa);
    assert!(!en_ja_batch.1[0].contains("OpenAI"));
    assert_eq!(
        output.text,
        "En:これは日本語の文です。\n\n日:Use オープンエーアイ in this English sentence."
    );
}

/// 手動方向は入力言語で入れ替えないこと
#[test]
fn inference_path_manual_direction_is_not_swapped() {
    let mut backend = MockBackend::new(MockFail::None);
    let ja_on_english = infer("Hello.", DirectionMode::JaEn, &mut backend).expect("ja-en");
    assert_eq!(ja_on_english.direction, TranslationDirection::JaEn);
    assert_eq!(ja_on_english.text, "En:Hello.");

    let en_on_japanese = infer("こんにちは。", DirectionMode::EnJa, &mut backend).expect("en-ja");
    assert_eq!(en_on_japanese.direction, TranslationDirection::EnJa);
    assert_eq!(en_on_japanese.text, "日:こんにちは。");
}

/// 英日は文を空文字でつなぎ、日英は空白でつなぐこと
#[test]
fn inference_path_joins_sentences_by_direction() {
    let mut backend = MockBackend::new(MockFail::None);
    let en_ja = infer("Hello. World.", DirectionMode::EnJa, &mut backend).expect("en-ja");
    assert_eq!(en_ja.direction, TranslationDirection::EnJa);
    assert_eq!(en_ja.text, "日:Hello.日:World.");

    let ja_en = infer("こんにちは。世界。", DirectionMode::JaEn, &mut backend).expect("ja-en");
    assert_eq!(ja_en.direction, TranslationDirection::JaEn);
    assert_eq!(ja_en.text, "En:こんにちは。 En:世界。");
}

/// 改行・空行・箇条書きの記号を訳文に残すこと
#[test]
fn inference_path_keeps_line_breaks_and_bullets() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "手順です。

- 開く。閉じる。
- 終える";
    let output = infer(text, DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(
        output.text,
        "En:手順です。

- En:開く。 En:閉じる。
- En:終える"
    );
    // 行頭記号はモデルへ渡さない
    assert_eq!(
        backend.seen_batches[0].1,
        vec!["手順です。", "開く。", "閉じる。", "終える"]
    );
}

/// 文数がバッチ上限を超えたら複数回推論すること
#[test]
fn inference_path_splits_over_batch_sentence_limit() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "あ。い。う。え。お。か。き。く。け。";
    let output = infer(text, DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::EnJa);
    assert_eq!(backend.seen_batches.len(), 2);
    assert_eq!(backend.seen_batches[0].1.len(), TRANSLATE_BATCH_SENTENCES);
    assert_eq!(backend.seen_batches[1].1.len(), 1);
    assert!(output.text.starts_with("日:あ。"));
    assert!(output.text.ends_with("日:け。"));
    assert!(!output.text.contains(' '));
}

/// 複製があるときは複製の数だけ作業単位を 1 回の推論に載せること
#[test]
fn inference_path_scales_batch_with_replicas() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.replicas = 2;
    // 17 文は 8 x 2 = 16 文と残り 1 文に分かれる
    let text = (0..=2 * TRANSLATE_BATCH_SENTENCES)
        .map(|index| format!("文{index}。"))
        .collect::<Vec<_>>()
        .concat();
    infer(&text, DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(backend.seen_batches.len(), 2);
    assert_eq!(
        backend.seen_batches[0].1.len(),
        2 * TRANSLATE_BATCH_SENTENCES
    );
    assert_eq!(backend.seen_batches[1].1.len(), 1);
}

/// 複製があるとき、文字数の目安も複製の数だけ広げること
#[test]
fn inference_path_scales_char_limit_with_replicas() {
    // 1 文 1000 字を 3 文: 1 つなら 2000 字で 2 文と 1 文、2 つなら 4000 字で 3 文
    let text = ["あ", "い", "う"]
        .map(|ch| format!("{}。", ch.repeat(TRANSLATE_BATCH_CHARS / 2 - 1)))
        .concat();
    let mut single = MockBackend::new(MockFail::None);
    infer(&text, DirectionMode::EnJa, &mut single).expect("ok");
    assert_eq!(single.seen_batches.len(), 2);
    let mut pair = MockBackend::new(MockFail::None);
    pair.replicas = 2;
    infer(&text, DirectionMode::EnJa, &mut pair).expect("ok");
    assert_eq!(pair.seen_batches.len(), 1);
}

/// 複数文では進捗が 1 始まりの範囲で出ること
#[test]
fn inference_path_reports_progress_for_multiple_sentences() {
    let mut backend = MockBackend::new(MockFail::None);
    infer("Hello. World.", DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(backend.progress, vec![(1, 2, 2)]);
}

/// 読み込み失敗は推論しないこと
#[test]
fn inference_path_stops_when_ensure_fails() {
    let mut backend = MockBackend::new(MockFail::Ensure);
    let error = infer("Hello.", DirectionMode::Auto, &mut backend).expect_err("ensure");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::ModelNotLoaded(TranslationDirection::EnJa))
    ));
    assert_eq!(backend.seen_batches.len(), 0);
}

/// 推論失敗をそのまま返すこと
#[test]
fn inference_path_propagates_inference_error() {
    let mut backend = MockBackend::new(MockFail::Inference);
    let error = infer("Hello.", DirectionMode::EnJa, &mut backend).expect_err("inference");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::Inference(_))
    ));
    assert_eq!(error.to_string(), "翻訳に失敗しました: mock inference");
}

/// バッチ結果の件数が違うときは失敗すること
#[test]
fn inference_path_rejects_count_mismatch() {
    let mut backend = MockBackend::new(MockFail::CountMismatch);
    let error = infer("Hello. World.", DirectionMode::EnJa, &mut backend).expect_err("count");
    assert!(matches!(
        error,
        Error::Translate(TranslateError::CountMismatch)
    ));
}

/// 出力が上限相当なら切り捨て疑いを数えること
#[test]
fn inference_path_flags_truncated_output() {
    let mut backend = MockBackend::with_output("あ".repeat(512));
    let output = infer("短い。", DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(output.truncated_sentences, 1);
    assert!(output.is_truncated());
    assert_eq!(output.text.chars().count(), 512);
}

/// 長い文は読点で分けて訳し、1 文の訳にまとめ直すこと
#[test]
fn inference_path_splits_long_sentence_at_commas() {
    let mut backend = MockBackend::new(MockFail::None);
    let clause = "あ".repeat(200);
    let text = format!("{clause}、{clause}。短い。");
    let output = infer(&text, DirectionMode::JaEn, &mut backend).expect("ok");
    // 長い文は 2 断片、短い文はそのまま
    assert_eq!(
        backend.seen_batches[0].1,
        vec![
            format!("{clause}、"),
            format!("{clause}。"),
            "短い。".to_owned()
        ]
    );
    assert_eq!(
        output.text,
        format!("En:{clause}、 En:{clause}。 En:短い。")
    );
    assert_eq!(output.truncated_sentences, 0);
    // 進捗は断片の数で出す
    assert_eq!(backend.progress, vec![(1, 3, 3)]);
}

/// 分けた断片の訳の途中の句点を区切りに置き換えること
#[test]
fn inference_path_replaces_fragment_period() {
    let mut backend = MockBackend::with_output("Part.");
    let clause = "あ".repeat(200);
    let text = format!("{clause}、{clause}。");
    let output = infer(&text, DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(output.text, "Part, Part.");
}

/// 区切りの無い長い文は分けずに切り捨て疑いを数えること
#[test]
fn inference_path_flags_unsplittable_long_sentence() {
    let mut backend = MockBackend::new(MockFail::None);
    let text = "あ".repeat(600);
    let output = infer(&text, DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(backend.seen_batches[0].1, vec![text]);
    assert_eq!(output.truncated_sentences, 1);
}

/// 段落ごとの単位では、区切りの無い長い段落を強制的に分けて送ること
///
/// 分けた断片はどれも文脈に収まる上限以内で、つなぐと元の段落に戻る
#[test]
fn paragraph_granularity_force_splits_unsplittable_paragraph() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    let text = ["あ", "い", "う"].map(|ch| ch.repeat(900)).concat();
    infer(&text, DirectionMode::JaEn, &mut backend).expect("ok");

    let sent: Vec<&String> = backend.seen_batches.iter().flat_map(|(_, b)| b).collect();
    assert!(sent.len() >= 3);
    assert!(sent.iter().all(|piece| estimate_spm_tokens(piece) <= 1_024));
    let joined: String = sent.iter().map(|piece| piece.as_str()).collect();
    assert_eq!(joined, text);
}

/// 切れを返す推論では、固定の上限を超える長い訳でも警告しないこと
#[test]
fn inference_path_ignores_fixed_limits_when_backend_reports_truncation() {
    let mut backend = MockBackend::with_output("あ".repeat(600));
    backend.reported_cut = Some(false);
    let output = infer("短い。", DirectionMode::JaEn, &mut backend).expect("ok");
    assert_eq!(output.truncated_sentences, 0);
}

/// 切れを返す推論では、返された切れを文ごとに数えること
#[test]
fn inference_path_counts_reported_truncation() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.reported_cut = Some(true);
    let output = infer("One. Two.", DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(output.truncated_sentences, 2);
}

/// 同じ文は 1 回だけ推論し、訳を現れた全箇所へ使うこと
#[test]
fn inference_path_translates_repeated_sentences_once() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer("Yes.\nNo.\nYes.\nYes.", DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(output.text, "日:Yes.\n日:No.\n日:Yes.\n日:Yes.");
    assert_eq!(backend.seen_batches.len(), 1);
    assert_eq!(backend.seen_batches[0].1, ["Yes.", "No."]);
    // 重複する文は済んだものとして進捗を数える
    assert_eq!(backend.progress, vec![(3, 4, 4)]);
}

/// 重複する文の切れは、現れた数だけ数えること
#[test]
fn inference_path_counts_truncation_for_each_repeated_sentence() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.reported_cut = Some(true);
    let output = infer("One. One. One.", DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(output.truncated_sentences, 3);
}

/// 用語だけが違い退避後に同じになる文は、1 回の推論からそれぞれの指定訳へ戻すこと
#[test]
fn inference_path_restores_each_glossary_term_of_shared_inference() {
    let mut glossary = Glossary::default();
    glossary
        .add("Rust", "ラスト", GlossaryScope::EnJa)
        .expect("add");
    glossary
        .add("Java", "ジャバ", GlossaryScope::EnJa)
        .expect("add");
    let mut backend = MockBackend::new(MockFail::None);
    let output = run_inference_path(
        "Use Rust.\nUse Java.",
        DirectionMode::EnJa,
        &glossary,
        &AtomicBool::new(false),
        &mut backend,
    )
    .expect("ok");
    assert_eq!(backend.seen_batches[0].1.len(), 1);
    assert_eq!(output.text, "日:Use ラスト.\n日:Use ジャバ.");
}

// ------------------------------------------------------------------
// 段落の並び
// ------------------------------------------------------------------

fn infer_segments(
    segments: &[&str],
    mode: DirectionMode,
    backend: &mut MockBackend,
) -> Result<SegmentsOutput, Error> {
    let owned: Vec<String> = segments.iter().map(|text| (*text).to_owned()).collect();
    run_segments_path(
        &owned,
        mode,
        &Glossary::default(),
        &AtomicBool::new(false),
        None,
        backend,
    )
}

/// 段落ごとに訳を組み直し、入力と同じ数・順で返すこと
#[test]
fn segments_path_keeps_segment_order() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer_segments(
        &["First one. Second one.", "Third one."],
        DirectionMode::EnJa,
        &mut backend,
    )
    .expect("ok");
    assert_eq!(
        output.texts,
        vec![
            "日:First one.日:Second one.".to_owned(),
            "日:Third one.".to_owned()
        ]
    );
    assert_eq!(output.direction, Some(TranslationDirection::EnJa));
    // 全段落の文を 1 回のバッチにまとめる
    assert_eq!(backend.seen_batches.len(), 1);
    assert_eq!(backend.seen_batches[0].1.len(), 3);
}

/// 段落をまたぐ同じ文も 1 回だけ推論すること
#[test]
fn segments_path_translates_repeated_sentences_once_across_segments() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer_segments(
        &["Total.", "Name.", "Total."],
        DirectionMode::EnJa,
        &mut backend,
    )
    .expect("ok");
    assert_eq!(output.texts, vec!["日:Total.", "日:Name.", "日:Total."]);
    assert_eq!(backend.seen_batches.len(), 1);
    assert_eq!(backend.seen_batches[0].1, ["Total.", "Name."]);
}

/// 訳す文が無い段落は推論せずに記号を残すこと
#[test]
fn segments_path_keeps_symbol_only_segments() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer_segments(&["---", "Hello."], DirectionMode::EnJa, &mut backend).expect("ok");
    assert_eq!(output.texts, vec!["---".to_owned(), "日:Hello.".to_owned()]);

    let mut idle = MockBackend::new(MockFail::None);
    let output = infer_segments(&["---", ""], DirectionMode::Auto, &mut idle).expect("ok");
    assert_eq!(output.texts, vec!["---".to_owned(), String::new()]);
    assert_eq!(output.direction, None);
    assert_eq!(idle.loaded, []);
    assert_eq!(idle.seen_batches.len(), 0);
}

/// 方向が混在しても進捗を全段落の通し番号で出すこと
#[test]
fn segments_path_reports_progress_across_directions() {
    let mut backend = MockBackend::new(MockFail::None);
    let output = infer_segments(
        &[
            "This is an English paragraph.",
            "これは日本語の段落です。",
            "Another English paragraph here.",
        ],
        DirectionMode::Auto,
        &mut backend,
    )
    .expect("ok");
    assert_eq!(output.texts[0], "日:This is an English paragraph.");
    assert_eq!(output.texts[1], "En:これは日本語の段落です。");
    // 方向ごとのグループを、前のグループの続きの番号で数える
    assert_eq!(backend.progress.len(), 2);
    let (first_from, first_to, _) = backend.progress[0];
    let (second_from, second_to, _) = backend.progress[1];
    assert_eq!(first_from, 1);
    assert_eq!(second_from, first_to + 1);
    assert_eq!(second_to, 3);
    assert!(backend.progress.iter().all(|&(_, _, total)| total == 3));
}

/// 開始前の取り消しは推論しないこと
#[test]
fn segments_path_cancels_before_inference() {
    let mut backend = MockBackend::new(MockFail::None);
    let error = run_segments_path(
        &["Hello.".to_owned()],
        DirectionMode::EnJa,
        &Glossary::default(),
        &AtomicBool::new(true),
        None,
        &mut backend,
    )
    .expect_err("cancelled");
    assert!(error.is_cancelled());
    assert_eq!(backend.seen_batches.len(), 0);
}

// ------------------------------------------------------------------
// 途中経過
// ------------------------------------------------------------------

/// 途中経過を作る
fn resume_store(temp: &crate::test_support::TempDir) -> ResumeStore {
    use crate::resume::{ResumeConditions, ResumePolicy};
    use crate::source::SourceFile;

    let input = SourceFile::new(&temp.join("input.txt"), b"x".to_vec());
    let glossary = Glossary::default();
    let conditions = ResumeConditions {
        mode: DirectionMode::EnJa,
        glossary: &glossary,
        beam_size: 4,
        family: crate::models::ModelFamily::FuguMt,
    };
    ResumeStore::open(
        &temp.join("resume"),
        &input,
        conditions,
        ResumePolicy::Fresh,
    )
    .expect("open resume")
    .0
}

/// 訳した断片を途中経過へ覚え、次は覚えた断片を推論せずに使うこと
#[test]
fn segments_path_records_and_reuses_resume() {
    let temp = crate::test_support::TempDir::new("pipeline-resume");
    let store = resume_store(&temp);
    let segments = vec!["First one. Second one.".to_owned(), "Third one.".to_owned()];

    let mut first = MockBackend::new(MockFail::None);
    let expected = run_segments_path(
        &segments,
        DirectionMode::EnJa,
        &Glossary::default(),
        &AtomicBool::new(false),
        Some(&store),
        &mut first,
    )
    .expect("first");
    assert_eq!(store.len(), 3);

    // 1 文だけ覚えていない状態にして、その文だけを推論すること
    let partial = resume_store(&temp);
    partial.record(
        TranslationDirection::EnJa,
        &["First one.", "Third one."],
        &["日:First one.".to_owned(), "日:Third one.".to_owned()],
    );
    let mut second = MockBackend::new(MockFail::None);
    let output = run_segments_path(
        &segments,
        DirectionMode::EnJa,
        &Glossary::default(),
        &AtomicBool::new(false),
        Some(&partial),
        &mut second,
    )
    .expect("second");
    assert_eq!(output.texts, expected.texts);
    assert_eq!(second.seen_batches.len(), 1);
    assert_eq!(second.seen_batches[0].1, vec!["Second one.".to_owned()]);
    // 覚えていた断片は済んだものとして進捗を数える
    assert_eq!(second.progress, vec![(3, 3, 3)]);
}

/// 覚えた断片と重複する未翻訳の断片が混ざっても、訳を元の位置へ返すこと
///
/// 進捗は、覚えた断片と重複分を済んだものとして数える
#[test]
fn segments_path_maps_parts_with_resume_and_repeated_sentences() {
    let temp = crate::test_support::TempDir::new("pipeline-resume-repeated");
    let store = resume_store(&temp);
    // 推論の訳と区別できるよう、覚えた訳は別の接頭辞にする
    store.record(
        TranslationDirection::EnJa,
        &["Known one."],
        &["覚:Known one.".to_owned()],
    );
    let segments: Vec<String> = [
        "Known one.",
        "New two.",
        "Known one.",
        "New three.",
        "New two.",
    ]
    .map(str::to_owned)
    .to_vec();

    let mut backend = MockBackend::new(MockFail::None);
    let output = run_segments_path(
        &segments,
        DirectionMode::EnJa,
        &Glossary::default(),
        &AtomicBool::new(false),
        Some(&store),
        &mut backend,
    )
    .expect("ok");

    assert_eq!(
        output.texts,
        vec![
            "覚:Known one.",
            "日:New two.",
            "覚:Known one.",
            "日:New three.",
            "日:New two.",
        ]
    );
    assert_eq!(backend.seen_batches.len(), 1);
    assert_eq!(backend.seen_batches[0].1, ["New two.", "New three."]);
    assert_eq!(backend.progress, vec![(4, 5, 5)]);
}

/// 最初のバッチを訳したところで取り消し印を立てる推論バックエンド
struct CancelAfterFirstBatch<'a> {
    inner: MockBackend,
    cancel: &'a AtomicBool,
}

impl InferenceBackend for CancelAfterFirstBatch<'_> {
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
        self.cancel.store(true, Ordering::Relaxed);
        self.inner.translate_batch(direction, batch)
    }

    fn count_tokens(&self, direction: TranslationDirection, text: &str) -> usize {
        self.inner.count_tokens(direction, text)
    }

    fn on_progress(&mut self, from: usize, to: usize, total: usize) {
        self.inner.on_progress(from, to, total);
    }
}

/// 取り消すまでに訳したバッチは途中経過に残ること
#[test]
fn segments_path_keeps_resume_until_cancel() {
    let temp = crate::test_support::TempDir::new("pipeline-resume-cancel");
    let store = resume_store(&temp);
    let cancel = AtomicBool::new(false);
    let mut backend = CancelAfterFirstBatch {
        inner: MockBackend::new(MockFail::None),
        cancel: &cancel,
    };
    let segments: Vec<String> = (0..TRANSLATE_BATCH_SENTENCES * 2)
        .map(|index| format!("Sentence number {index}."))
        .collect();

    let error = run_segments_path(
        &segments,
        DirectionMode::EnJa,
        &Glossary::default(),
        &cancel,
        Some(&store),
        &mut backend,
    )
    .expect_err("cancelled");
    assert!(error.is_cancelled());
    // 1 バッチ分だけ覚えている
    assert_eq!(backend.inner.seen_batches.len(), 1);
    assert_eq!(store.len(), TRANSLATE_BATCH_SENTENCES);
}

/// 段落ごとの単位では、行の本文を文に分けず 1 件ずつ推論すること
///
/// 行構成 (空行と行頭記号) は文ごとの単位と同じく保つ
#[test]
fn paragraph_granularity_sends_whole_lines_one_by_one() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    let text = "- First sentence. Second sentence.

Third sentence. Fourth one.";
    let output = infer(text, DirectionMode::EnJa, &mut backend).expect("ok");

    // 2 行を 2 回の推論に 1 件ずつ渡す
    let batches: Vec<Vec<String>> = backend
        .seen_batches
        .iter()
        .map(|(_, batch)| batch.clone())
        .collect();
    assert_eq!(
        batches,
        vec![
            vec!["First sentence. Second sentence.".to_owned()],
            vec!["Third sentence. Fourth one.".to_owned()],
        ]
    );
    assert_eq!(
        output.text,
        "- 日:First sentence. Second sentence.

日:Third sentence. Fourth one."
    );
}

/// 段落ごとの単位でも、段落翻訳は段落ごとの行構成で組み直すこと
#[test]
fn paragraph_granularity_keeps_segments_apart() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    let segments = vec!["One. Two.".to_owned(), "Three.".to_owned()];
    let output = run_segments_path(
        &segments,
        DirectionMode::EnJa,
        &Glossary::default(),
        &AtomicBool::new(false),
        None,
        &mut backend,
    )
    .expect("ok");
    assert_eq!(output.texts, vec!["日:One. Two.", "日:Three."]);
    assert_eq!(backend.seen_batches.len(), 2);
}

/// 多言語のバックエンドでは行ごとに原文の言語を推定し、3 つ以上の方向でも主な方向を最後に訳すこと
#[test]
fn multilingual_backend_translates_each_line_by_guessed_language() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    backend.multilingual = true;
    let text = "Il fait beau aujourd'hui, allons nous promener dans le parc.
                Heute ist das Wetter schön, lass uns im Park spazieren gehen.
                Il fait très froid ce matin, mais le soleil brille sur la ville.";
    let output = infer(text, DirectionMode::Auto, &mut backend).expect("ok");

    let fr_ja = TranslationDirection::between(Language::Fr, Language::Ja).expect("fr-ja");
    let de_ja = TranslationDirection::between(Language::De, Language::Ja).expect("de-ja");
    assert_eq!(output.direction, fr_ja);
    assert!(output.is_mixed());
    // 主な方向 (フランス語) を最後に訳す
    assert_eq!(backend.loaded, vec![de_ja, fr_ja]);
    assert!(output.text.contains("ja:Heute"));
}

/// 多言語のバックエンドでも、日本語の文書中の漢字だけの行を日英で訳すこと
#[test]
fn multilingual_backend_translates_kanji_only_lines_with_document() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    backend.multilingual = true;
    let text = "目次\n第一章 総則\nこの規則は、社員の就業について定める。\n会社概要";
    let output = infer(text, DirectionMode::Auto, &mut backend).expect("ok");
    assert_eq!(output.direction, TranslationDirection::JaEn);
    assert!(!output.is_mixed());
    assert_eq!(backend.loaded, vec![TranslationDirection::JaEn]);
}

/// 多言語のバックエンドでも、英語と日本語は今までどおり英日・日英になること
#[test]
fn multilingual_backend_keeps_en_ja_directions() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.multilingual = true;
    let output = infer(
        "This is an English sentence for the test.",
        DirectionMode::Auto,
        &mut backend,
    )
    .expect("ok");
    assert_eq!(output.direction, TranslationDirection::EnJa);
}

/// 多言語のバックエンドと行単位の推論を持つモックを作る
fn multilingual_mock() -> MockBackend {
    let mut backend = MockBackend::new(MockFail::None);
    backend.granularity = Granularity::Paragraph;
    backend.multilingual = true;
    backend
}

/// 訳し先を固定したときは、訳し先の言語で書かれた行を原文のまま残すこと
#[test]
fn fixed_target_keeps_lines_already_in_target() {
    let french = "Il fait beau aujourd'hui, allons nous promener dans le parc.";
    let text = format!(
        "The weather is nice today, so let's go for a walk.\n{french}\nWe will meet again tomorrow morning at the station."
    );
    let mut backend = multilingual_mock();
    let output = infer(&text, DirectionMode::Into(Language::Fr), &mut backend).expect("ok");

    let en_fr = TranslationDirection::between(Language::En, Language::Fr).expect("en-fr");
    assert_eq!(output.direction, en_fr);
    assert!(!output.is_mixed());
    assert_eq!(backend.loaded, vec![en_fr]);
    assert_eq!(output.text.lines().nth(1), Some(french));
    assert!(
        backend
            .seen_batches
            .iter()
            .all(|(_, batch)| batch.iter().all(|line| line != french))
    );
}

/// 文書の大半が訳し先の言語でも、ほかの言語の行だけを訳し先へ訳すこと
#[test]
fn fixed_target_translates_only_foreign_lines_in_target_document() {
    let text = "Il fait beau aujourd'hui, allons nous promener dans le parc.
Il fait très froid ce matin, mais le soleil brille sur la ville.
The weather is nice today, so let's go for a walk.";
    let mut backend = multilingual_mock();
    let output = infer(text, DirectionMode::Into(Language::Fr), &mut backend).expect("ok");

    let en_fr = TranslationDirection::between(Language::En, Language::Fr).expect("en-fr");
    assert_eq!(output.direction, en_fr);
    assert_eq!(backend.loaded, vec![en_fr]);
    // 英文は推定の自信が低くても訳す
    assert_eq!(backend.seen_batches.len(), 1);
    assert!(output.text.contains("fr:The weather"));
}

/// 訳し先が中国語でも、日本語の文書中の漢字だけの行は残さず訳すこと
#[test]
fn fixed_target_translates_kanji_only_lines_of_japanese_document() {
    let mut backend = multilingual_mock();
    let text = "目次\nこの規則は、社員の就業について定める。";
    infer(text, DirectionMode::Into(Language::ZhHans), &mut backend).expect("ok");
    let ja_zh = TranslationDirection::between(Language::Ja, Language::ZhHans).expect("ja-zh");
    assert_eq!(backend.loaded, vec![ja_zh]);
    assert_eq!(backend.seen_batches.len(), 2);
}

/// 全文が訳し先の言語なら、自動の訳し先へ訳すこと
#[test]
fn fixed_target_falls_back_when_whole_text_is_in_target() {
    let mut backend = multilingual_mock();
    let output = infer(
        "Il fait beau aujourd'hui, allons nous promener dans le parc.",
        DirectionMode::Into(Language::Fr),
        &mut backend,
    )
    .expect("ok");

    let fr_ja = TranslationDirection::between(Language::Fr, Language::Ja).expect("fr-ja");
    assert_eq!(output.direction, fr_ja);
    assert_eq!(backend.loaded, vec![fr_ja]);
}

/// 段落の翻訳でも訳し先の言語の段落を残し、進捗は訳す文だけで数えること
#[test]
fn segments_path_keeps_segments_already_in_target() {
    let french = "Il fait beau aujourd'hui, allons nous promener dans le parc.".to_owned();
    let segments = vec![
        french.clone(),
        "The weather is nice today, so let's go for a walk.".to_owned(),
    ];
    let mut backend = multilingual_mock();
    let output = run_segments_path(
        &segments,
        DirectionMode::Into(Language::Fr),
        &Glossary::default(),
        &AtomicBool::new(false),
        None,
        &mut backend,
    )
    .expect("ok");

    assert_eq!(output.texts[0], french);
    assert_ne!(output.texts[1], segments[1]);
    assert_eq!(backend.progress, vec![(1, 1, 1)]);
}

/// プレースホルダが大きく崩れた文だけ、用語を退避せずに訳し直すこと
#[test]
fn inference_path_retranslates_sentence_with_broken_placeholder() {
    let mut glossary = Glossary::default();
    glossary
        .add("Rust", "ラスト", GlossaryScope::EnJa)
        .expect("add");
    let mut backend = MockBackend::new(MockFail::None);
    backend.mangle = Some(("Zxqa", "Zxqabc"));
    let output = run_inference_path(
        "Rust is new.",
        DirectionMode::EnJa,
        &glossary,
        &AtomicBool::new(false),
        &mut backend,
    )
    .expect("ok");

    // 2 回目は原文を渡し、訳に残った原語を指定訳へ置き換える
    assert_eq!(backend.seen_batches.len(), 2);
    assert_eq!(backend.seen_batches[1].1, ["Rust is new."]);
    assert_eq!(output.text, "日:ラスト is new.");
    assert_eq!(output.glossary_missed_sentences, 0);
}

/// 訳し直しても指定訳が入らない文は件数に数えること
#[test]
fn inference_path_counts_sentences_missing_glossary_target() {
    let mut glossary = Glossary::default();
    glossary
        .add("Rust", "ラスト", GlossaryScope::EnJa)
        .expect("add");
    let mut backend = MockBackend::new(MockFail::None);
    backend.output_override = Some("錆は新しい。".to_owned());
    let output = run_inference_path(
        "Rust is new.",
        DirectionMode::EnJa,
        &glossary,
        &AtomicBool::new(false),
        &mut backend,
    )
    .expect("ok");

    assert_eq!(output.text, "錆は新しい。");
    assert_eq!(output.glossary_missed_sentences, 1);
}

/// 用語集が無くても URL とメールアドレスをモデルへ渡さず、原文のまま戻すこと
#[test]
fn literals_are_hidden_from_backend_without_glossary() {
    let mut backend = MockBackend::new(MockFail::None);
    let cancel = AtomicBool::new(false);
    let output = run_inference_path(
        "Visit www.example.com or mail a@example.com today.\nhttps://example.com/docs",
        DirectionMode::EnJa,
        &Glossary::default(),
        &cancel,
        &mut backend,
    )
    .expect("translate");

    let sent: Vec<&String> = backend
        .seen_batches
        .iter()
        .flat_map(|(_, batch)| batch)
        .collect();
    assert!(
        sent.iter()
            .all(|text| !text.contains("example.com") && !text.contains('@')),
        "{sent:?}"
    );
    assert!(output.text.contains("www.example.com"), "{}", output.text);
    assert!(output.text.contains("a@example.com"), "{}", output.text);
    // URL だけの行は、モデルの出力を使わず原文のまま残す
    assert_eq!(output.text.lines().last(), Some("https://example.com/docs"));
    assert_eq!(output.glossary_missed_sentences, 0);
}

/// URL の目印が崩れた文は退避せずに訳し直し、URL が残れば注意を数えないこと
#[test]
fn broken_literal_placeholder_is_retranslated() {
    let mut backend = MockBackend::new(MockFail::None);
    backend.mangle = Some(("Zxqa", "Broken"));
    let cancel = AtomicBool::new(false);
    let text = "See https://example.com/docs today.";
    let output = run_inference_path(
        text,
        DirectionMode::EnJa,
        &Glossary::default(),
        &cancel,
        &mut backend,
    )
    .expect("translate");

    // 2 回目は原文をそのまま渡す
    assert_eq!(
        backend.seen_batches.last().map(|(_, batch)| batch.clone()),
        Some(vec![text.to_owned()])
    );
    assert!(
        output.text.contains("https://example.com/docs"),
        "{}",
        output.text
    );
    assert_eq!(output.glossary_missed_sentences, 0);
    assert_eq!(output.changed_literal_sentences, 0);
}

/// 訳し直した文に URL が残らなければ、その文の数を知らせること
#[test]
fn lost_literal_after_retranslation_is_counted() {
    let mut backend = MockBackend::with_output("訳文");
    let cancel = AtomicBool::new(false);
    let output = run_inference_path(
        "See https://example.com/docs today.",
        DirectionMode::EnJa,
        &Glossary::default(),
        &cancel,
        &mut backend,
    )
    .expect("translate");

    assert_eq!(output.text, "訳文");
    assert_eq!(output.glossary_missed_sentences, 0);
    assert_eq!(output.changed_literal_sentences, 1);
}
