//! 系統ごとのトークナイザ
//!
//! `TokenizerSpec` に従って `SentencePiece` を読み込み、入力の末尾の `</s>` を系統の学習時に合わせる

use std::path::Path;

use ct2rs::Tokenizer;
use ct2rs::tokenizers::auto::Tokenizer as AutoTokenizer;
use ct2rs::tokenizers::sentencepiece::Tokenizer as SentencePieceTokenizer;

use crate::models::TokenizerSpec;

// ======================================================================
// 定数
// ======================================================================

/// `SentencePiece` が入力の末尾に付ける終端トークン
pub(super) const END_OF_SENTENCE: &str = "</s>";
/// GGUF に含まれるトークナイザを `CTranslate2` で読もうとしたときの説明
const EMBEDDED_UNSUPPORTED: &str = "GGUF のトークナイザは CTranslate2 では読み込めません";

// ======================================================================
// 型
// ======================================================================

/// 系統に合わせて読み込んだトークナイザ
pub(super) enum ModelTokenizer {
    /// `CTranslate2` の既定の配置から選んだもの。入力の末尾に `</s>` が付く
    Auto(AutoTokenizer),
    /// 入出力別の `SentencePiece`。入力の末尾の `</s>` を外す
    SentencePiece(SentencePieceTokenizer),
}

impl ModelTokenizer {
    /// モデルのディレクトリからトークナイザを読み込む
    ///
    /// # Arguments
    /// * `path` - モデルのディレクトリ
    /// * `spec` - トークナイザの読み込み方
    ///
    /// # Returns
    /// * `Result<Self, String>` - 読み込んだトークナイザ
    ///
    /// # Errors
    /// `SentencePiece` を読み込めない場合、または GGUF に含まれる (`Embedded`) 場合
    pub(super) fn load(path: &Path, spec: TokenizerSpec) -> Result<Self, String> {
        match spec {
            TokenizerSpec::Auto => AutoTokenizer::new(path).map(Self::Auto),
            TokenizerSpec::SentencePiece { source, target } => {
                SentencePieceTokenizer::from_file(path.join(source), path.join(target))
                    .map(Self::SentencePiece)
            }
            TokenizerSpec::Embedded => return Err(EMBEDDED_UNSUPPORTED.to_owned()),
        }
        .map_err(|error| error.to_string())
    }

    /// 訳文のトークン数を数えるためのトークナイザを読み込む
    ///
    /// 出力側の `SentencePiece` で分割する。`Auto` は入力側と出力側が同じ内容の系統 (`FuguMT`) で使うため、入力側と同じものを読む
    ///
    /// # Arguments
    /// * `path` - モデルのディレクトリ
    /// * `spec` - トークナイザの読み込み方
    ///
    /// # Returns
    /// * `Result<Self, String>` - 出力側で分割するトークナイザ
    ///
    /// # Errors
    /// `SentencePiece` を読み込めない場合
    pub(super) fn load_output(path: &Path, spec: TokenizerSpec) -> Result<Self, String> {
        match spec {
            TokenizerSpec::Auto => Self::load(path, spec),
            TokenizerSpec::SentencePiece { target, .. } => {
                let target = path.join(target);
                SentencePieceTokenizer::from_file(&target, &target)
                    .map(Self::SentencePiece)
                    .map_err(|error| error.to_string())
            }
            TokenizerSpec::Embedded => Err(EMBEDDED_UNSUPPORTED.to_owned()),
        }
    }
}

impl Tokenizer for ModelTokenizer {
    fn encode(&self, input: &str) -> anyhow::Result<Vec<String>> {
        match self {
            Self::Auto(inner) => inner.encode(input),
            Self::SentencePiece(inner) => inner.encode(input).map(strip_trailing_eos),
        }
    }

    fn decode(&self, tokens: Vec<String>) -> anyhow::Result<String> {
        match self {
            Self::Auto(inner) => inner.decode(tokens),
            Self::SentencePiece(inner) => inner.decode(tokens),
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 末尾の `</s>` を 1 つだけ外す
///
/// ct2rs の `SentencePiece` は入力の末尾に必ず `</s>` を付けるため、付けずに学習した系統ではここで外す
///
/// # Arguments
/// * `tokens` - `SentencePiece` の分割結果
///
/// # Returns
/// * `Vec<String>` - 末尾の `</s>` を除いた並び
fn strip_trailing_eos(mut tokens: Vec<String>) -> Vec<String> {
    if tokens.last().is_some_and(|token| token == END_OF_SENTENCE) {
        tokens.pop();
    }
    tokens
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|piece| (*piece).to_owned()).collect()
    }

    /// 末尾の `</s>` を 1 つだけ外すこと
    #[test]
    fn strip_trailing_eos_removes_only_last() {
        assert_eq!(
            strip_trailing_eos(pieces(&["▁Hello", "</s>"])),
            pieces(&["▁Hello"])
        );
        // 末尾以外と 2 つ目は残す
        assert_eq!(
            strip_trailing_eos(pieces(&["</s>", "▁a", "</s>", "</s>"])),
            pieces(&["</s>", "▁a", "</s>"])
        );
    }

    /// `</s>` が無い並びと空の並びはそのまま返すこと
    #[test]
    fn strip_trailing_eos_keeps_plain_tokens() {
        assert_eq!(
            strip_trailing_eos(pieces(&["▁a", "b"])),
            pieces(&["▁a", "b"])
        );
        assert_eq!(strip_trailing_eos(Vec::new()).len(), 0);
    }

    /// 入出力別の `SentencePiece` は指定のファイルが無ければ読み込みに失敗すること
    #[test]
    fn load_sentence_piece_requires_named_files() {
        let dir = crate::test_support::TempDir::new("tokenizer-missing");
        let spec = TokenizerSpec::SentencePiece {
            source: "src.spm.model",
            target: "tgt.spm.model",
        };
        assert!(ModelTokenizer::load(dir.path(), spec).is_err());
        assert!(ModelTokenizer::load_output(dir.path(), spec).is_err());
    }
}
