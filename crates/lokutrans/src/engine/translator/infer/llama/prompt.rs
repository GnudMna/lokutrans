//! Hy-MT3 へ送る依頼文と、ストリーミング応答の断片の読み取り
//!
//! 依頼文はモデルカードの既定の翻訳指示に従う。原文か訳文が中国語なら中国語版、それ以外は英語版にする
//! 言語名はモデルカードの表記で、依頼文の言語に合わせる (中国語版には中国語の名前)

use serde_json::{Value, json};

use crate::detect::TranslationDirection;
use crate::translator::estimate_spm_tokens;

// ======================================================================
// 定数
// ======================================================================

/// 推奨のサンプリング温度 (モデルカードの 1.8B 向け推奨値)
const TEMPERATURE: f64 = 0.7;
/// 推奨の top-p
const TOP_P: f64 = 0.6;
/// 推奨の top-k
const TOP_K: u32 = 20;
/// 推奨の繰り返し罰則
const REPEAT_PENALTY: f64 = 1.05;
/// 出力トークン上限の下限。短い見出しでも訳が切れない長さ
const MIN_MAX_TOKENS: usize = 256;
/// 出力トークン上限の上限 (モデルカードの推奨 `max_tokens`)
const MAX_MAX_TOKENS: usize = 4096;
/// 原文の見積もりトークン数に掛ける出力の余裕
///
/// 英語から日本語への訳はトークン数が増えやすく、見積もりも粗いので大きめに取る
const OUTPUT_TOKEN_RATIO: usize = 3;

// ======================================================================
// 型
// ======================================================================

/// 応答から取り出した訳文
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    /// 前後の空白を除いた訳文
    pub(crate) text: String,
    /// 出力トークン上限で切れたか
    pub(crate) truncated: bool,
}

/// ストリーミング応答の 1 断片
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Chunk {
    /// この断片で増えた訳文。無ければ空
    pub(super) content: String,
    /// 終了理由。最後の断片だけが持つ
    pub(super) finish_reason: Option<String>,
}

// ======================================================================
// 関数
// ======================================================================

/// 1 件分の依頼文を作る
///
/// # Arguments
/// * `text` - 訳す原文 (用語集の退避後)
/// * `direction` - 翻訳方向
///
/// # Returns
/// * `String` - モデルカードの既定の翻訳指示に原文を続けたもの
pub(super) fn build_prompt(text: &str, direction: TranslationDirection) -> String {
    let target = direction.target_language();
    if direction.source_language().is_chinese() || target.is_chinese() {
        format!(
            "将以下文本翻译为{}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}",
            target.chinese_name()
        )
    } else {
        format!(
            "Translate the following text into {}. Note that you should **only output the translated result without any additional explanation**:\n\n{text}",
            target.english_name()
        )
    }
}

/// 原文の長さから出力トークン上限を決める
///
/// 壊れた出力が延々と続いたときに待たされないよう、原文に比例した上限にする
fn max_tokens_for(text: &str) -> usize {
    estimate_spm_tokens(text)
        .saturating_mul(OUTPUT_TOKEN_RATIO)
        .clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS)
}

/// `/v1/chat/completions` へ送る本文を作る
///
/// # Arguments
/// * `text` - 訳す原文 (用語集の退避後)
/// * `direction` - 翻訳方向
///
/// # Returns
/// * `Value` - 依頼文と推奨のサンプリング設定。システムプロンプトは付けない (モデルに既定が無い)
pub(super) fn request_body(text: &str, direction: TranslationDirection) -> Value {
    json!({
        "messages": [{ "role": "user", "content": build_prompt(text, direction) }],
        "temperature": TEMPERATURE,
        "top_p": TOP_P,
        "top_k": TOP_K,
        "repeat_penalty": REPEAT_PENALTY,
        "max_tokens": max_tokens_for(text),
        "stream": true,
    })
}

/// ストリーミング応答の `data:` 1 件を読む
///
/// # Arguments
/// * `data` - `data:` に続く JSON
///
/// # Returns
/// * `Option<Chunk>` - 1 件目の選択肢の差分。選択肢が空なら空の断片。形が違えば `None`
pub(super) fn parse_chunk(data: &str) -> Option<Chunk> {
    let body: Value = serde_json::from_str(data).ok()?;
    let Some(choice) = body.get("choices")?.as_array()?.first() else {
        return Some(Chunk::default());
    };
    // 役割だけの先頭の断片と最後の断片は、`content` が無いか `null`
    let content = match choice.get("delta")?.get("content") {
        None | Some(Value::Null) => "",
        Some(value) => value.as_str()?,
    };
    Some(Chunk {
        content: content.to_owned(),
        finish_reason: choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::Language;

    /// 依頼文が訳し先の言語名と原文をモデルカードの形で含むこと
    #[test]
    fn prompt_names_target_language_and_keeps_text() {
        let en_ja = build_prompt("Hello.", TranslationDirection::EnJa);
        assert!(en_ja.starts_with("Translate the following text into Japanese. "));
        assert!(en_ja.ends_with(":\n\nHello."));
        let ja_en = build_prompt("こんにちは。", TranslationDirection::JaEn);
        assert!(ja_en.starts_with("Translate the following text into English. "));
        assert!(ja_en.ends_with("こんにちは。"));
        let fr_de = build_prompt(
            "Bonjour.",
            TranslationDirection::between(Language::Fr, Language::De).expect("pair"),
        );
        assert!(fr_de.starts_with("Translate the following text into German. "));
    }

    /// 原文か訳文が中国語なら、中国語の依頼文と中国語の言語名にすること
    #[test]
    fn prompt_uses_chinese_when_chinese_is_involved() {
        let zh_ja = build_prompt(
            "你好。",
            TranslationDirection::between(Language::ZhHans, Language::Ja).expect("pair"),
        );
        assert!(zh_ja.starts_with("将以下文本翻译为日语，"));
        assert!(zh_ja.ends_with("：\n\n你好。"));
        let ja_zht = build_prompt(
            "こんにちは。",
            TranslationDirection::between(Language::Ja, Language::ZhHant).expect("pair"),
        );
        assert!(ja_zht.starts_with("将以下文本翻译为繁体中文，"));
    }

    /// 本文が推奨のサンプリング設定と user の発言 1 つだけを持つこと
    #[test]
    fn request_body_uses_recommended_sampling() {
        let body = request_body("Hello.", TranslationDirection::EnJa);
        assert_eq!(body["temperature"], json!(0.7));
        assert_eq!(body["top_p"], json!(0.6));
        assert_eq!(body["top_k"], json!(20));
        assert_eq!(body["repeat_penalty"], json!(1.05));
        assert_eq!(body["stream"], json!(true));
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], json!("user"));
    }

    /// 出力トークン上限が原文の長さに応じ、上下限に収まること
    #[test]
    fn max_tokens_scales_with_text_within_bounds() {
        assert_eq!(max_tokens_for("Hi."), MIN_MAX_TOKENS);
        assert_eq!(max_tokens_for(&"word ".repeat(10_000)), MAX_MAX_TOKENS);
        let middle = max_tokens_for(&"word ".repeat(200));
        assert!(middle > MIN_MAX_TOKENS && middle < MAX_MAX_TOKENS);
    }

    /// 断片から訳文の差分と終了理由を取り出すこと
    ///
    /// 差分の空白は、つなげたあとで前後だけを除くため残す
    #[test]
    fn parse_chunk_reads_delta_and_finish_reason() {
        assert_eq!(
            parse_chunk(r#"{"choices":[{"delta":{"content":" the"},"finish_reason":null}]}"#),
            Some(Chunk {
                content: " the".to_owned(),
                finish_reason: None
            })
        );
        assert_eq!(
            parse_chunk(r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#),
            Some(Chunk {
                content: String::new(),
                finish_reason: Some("length".to_owned())
            })
        );
        // 役割だけの断片と選択肢の無い断片は、訳文を増やさない
        for data in [
            r#"{"choices":[{"delta":{"role":"assistant","content":null}}]}"#,
            r#"{"choices":[]}"#,
        ] {
            assert_eq!(parse_chunk(data), Some(Chunk::default()), "{data}");
        }
    }

    /// 形の違う断片は `None` にすること
    #[test]
    fn parse_chunk_rejects_unexpected_shape() {
        for data in [
            "not json",
            "{}",
            r#"{"error":{"message":"failed"}}"#,
            r#"{"choices":[{}]}"#,
            r#"{"choices":[{"delta":{"content":1}}]}"#,
        ] {
            assert_eq!(parse_chunk(data), None, "{data}");
        }
    }
}
