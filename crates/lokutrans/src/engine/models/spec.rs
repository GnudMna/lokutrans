//! 方向ごとの Hugging Face 固定版と、読み込みに必要なファイル
//!
//! 定数と取得するファイルの一覧は `pins`、配置したファイルの検証は `verify` に置く

mod pins;
#[cfg(test)]
mod tests;
mod verify;

use serde::{Deserialize, Serialize};

use crate::detect::TranslationDirection;

pub use pins::*;
pub use verify::*;

// ======================================================================
// 型
// ======================================================================

/// 翻訳モデルの系統
///
/// 系統ごとに取得元・ファイル構成・トークナイザの扱いが違う。英日と日英で同じ系統を使う
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub enum ModelFamily {
    /// `FuguMT` (Marian)。`CTranslate2` に変換した版を取得する
    #[default]
    #[serde(rename = "fugumt")]
    FuguMt,
    /// `quickmt` (eole)。`FuguMT` より訳が正確で、取得容量とメモリは約 3 倍
    #[serde(rename = "quickmt")]
    QuickMt,
    /// Hy-MT3 (`llama-server` で動かす LLM)。訳抜けと誤訳が最も少ないが、遅く重い
    #[serde(rename = "hy-mt3")]
    HyMt3,
}

impl ModelFamily {
    /// 選べる系統 (設定に並べる順)
    pub const ALL: [Self; 3] = [Self::FuguMt, Self::QuickMt, Self::HyMt3];

    /// 英日と日英で同じモデルを使うか
    ///
    /// # Arguments
    /// * `self` - 系統
    ///
    /// # Returns
    /// * `bool` - 1 つのモデルで両方向を訳すなら `true`
    #[must_use]
    pub const fn shares_directions(self) -> bool {
        matches!(self, Self::HyMt3)
    }

    /// `llama-server` で動かす系統か
    ///
    /// # Arguments
    /// * `self` - 系統
    ///
    /// # Returns
    /// * `bool` - `CTranslate2` ではなく `llama-server` で推論するなら `true`
    #[must_use]
    pub const fn uses_llama(self) -> bool {
        matches!(self, Self::HyMt3)
    }

    /// 利用者向けの名前を返す
    ///
    /// # Arguments
    /// * `self` - 系統
    ///
    /// # Returns
    /// * `&'static str` - 表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FuguMt => "FuguMT",
            Self::QuickMt => "quickmt",
            Self::HyMt3 => "Hy-MT3",
        }
    }
}

/// 固定する単一ファイルの完全性
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedFile {
    /// リポジトリ内のファイル名 (パス区切りを含まない)
    pub name: &'static str,
    /// SHA-256 (小文字16進)
    pub sha256: &'static str,
    /// バイトサイズ
    pub size: u64,
}

/// トークナイザの読み込み方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenizerSpec {
    /// `CTranslate2` の既定の配置から自動で選ぶ。入力の末尾に `</s>` を付ける
    ///
    /// `source.spm`+`target.spm` のほか、単一の `spm.model` (自前で変換したモデルなど) も受け付ける
    Auto,
    /// 入力側と出力側で別の `SentencePiece` を使う。入力の末尾に `</s>` を付けない
    SentencePiece {
        /// 入力側のファイル名
        source: &'static str,
        /// 出力側のファイル名
        target: &'static str,
    },
    /// 重みファイル (GGUF) に含まれる。`config.json` も要らない
    Embedded,
}

/// 1 方向の取得元と完全性情報
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    /// Hugging Face リポジトリ ID
    pub repo: &'static str,
    /// 固定する git コミット SHA
    pub revision: &'static str,
    /// 重み `model.bin`
    pub model_bin: PinnedFile,
    /// `model.bin` 以外に取得するファイル (設定・トークナイザ・語彙)
    pub sidecars: &'static [PinnedFile],
    /// トークナイザの読み込み方
    pub tokenizer: TokenizerSpec,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 系統と方向に対応する固定版を返す
///
/// アプリ更新で SHA を上げると、次回の `ensure_model` が取り直す
/// FuguMT・quickmt は英日・日英だけを訳す。ほかの組には英日の固定版を返す (推論ワーカーが訳す前に断る)
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
///
/// # Returns
/// * `ModelSpec` - リポジトリ・revision・推論用ファイルの完全性
#[must_use]
pub const fn spec(family: ModelFamily, direction: TranslationDirection) -> ModelSpec {
    match (family, direction) {
        (ModelFamily::FuguMt, TranslationDirection::EnJa | TranslationDirection::Other(_)) => {
            ModelSpec {
                repo: EN_JA_REPO,
                revision: EN_JA_REVISION,
                model_bin: PinnedFile {
                    name: MODEL_BIN_FILE,
                    sha256: EN_JA_MODEL_BIN_SHA256,
                    size: EN_JA_MODEL_BIN_SIZE,
                },
                sidecars: &FUGUMT_EN_JA_SIDECARS,
                tokenizer: TokenizerSpec::Auto,
            }
        }
        (ModelFamily::FuguMt, TranslationDirection::JaEn) => ModelSpec {
            repo: JA_EN_REPO,
            revision: JA_EN_REVISION,
            model_bin: PinnedFile {
                name: MODEL_BIN_FILE,
                sha256: JA_EN_MODEL_BIN_SHA256,
                size: JA_EN_MODEL_BIN_SIZE,
            },
            sidecars: &FUGUMT_JA_EN_SIDECARS,
            tokenizer: TokenizerSpec::Auto,
        },
        (ModelFamily::QuickMt, TranslationDirection::EnJa | TranslationDirection::Other(_)) => {
            ModelSpec {
                repo: QUICKMT_EN_JA_REPO,
                revision: QUICKMT_EN_JA_REVISION,
                model_bin: PinnedFile {
                    name: MODEL_BIN_FILE,
                    sha256: QUICKMT_EN_JA_MODEL_BIN_SHA256,
                    size: QUICKMT_EN_JA_MODEL_BIN_SIZE,
                },
                sidecars: &QUICKMT_EN_JA_SIDECARS,
                tokenizer: QUICKMT_TOKENIZER,
            }
        }
        (ModelFamily::QuickMt, TranslationDirection::JaEn) => ModelSpec {
            repo: QUICKMT_JA_EN_REPO,
            revision: QUICKMT_JA_EN_REVISION,
            model_bin: PinnedFile {
                name: MODEL_BIN_FILE,
                sha256: QUICKMT_JA_EN_MODEL_BIN_SHA256,
                size: QUICKMT_JA_EN_MODEL_BIN_SIZE,
            },
            sidecars: &QUICKMT_JA_EN_SIDECARS,
            tokenizer: QUICKMT_TOKENIZER,
        },
        (ModelFamily::HyMt3, _) => ModelSpec {
            repo: HY_MT3_REPO,
            revision: HY_MT3_REVISION,
            model_bin: PinnedFile {
                name: HY_MT3_MODEL_FILE,
                sha256: HY_MT3_MODEL_SHA256,
                size: HY_MT3_MODEL_SIZE,
            },
            sidecars: &[],
            tokenizer: TokenizerSpec::Embedded,
        },
    }
}

impl ModelSpec {
    /// 取得・検証する推論用ファイルを返す
    ///
    /// # Arguments
    /// * `self` - 固定版
    ///
    /// # Returns
    /// * `impl Iterator<Item = PinnedFile>` - 先頭が `model.bin`、続けて `sidecars`
    pub fn pinned_files(self) -> impl Iterator<Item = PinnedFile> {
        std::iter::once(self.model_bin).chain(self.sidecars.iter().copied())
    }

    /// 固定ファイルの合計バイト数を返す
    ///
    /// # Arguments
    /// * `self` - 固定版
    ///
    /// # Returns
    /// * `u64` - `pinned_files` のサイズ合計
    #[must_use]
    pub fn pinned_total_size(self) -> u64 {
        self.pinned_files().map(|file| file.size).sum()
    }
}
