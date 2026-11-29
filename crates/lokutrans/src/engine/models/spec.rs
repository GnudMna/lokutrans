//! 方向ごとの Hugging Face 固定版と、読み込みに必要なファイル

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use lokutrans_updater::digest::to_hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::detect::TranslationDirection;

// ======================================================================
// 定数
// ======================================================================

/// モデルファイル 1 個のダウンロード絶対上限 (2 GiB)
///
/// 最大の Hy-MT3 の GGUF (約 1.26 GiB) より大きい
pub const MAX_MODEL_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// 英日モデルの Hugging Face リポジトリ
pub const EN_JA_REPO: &str = "jkawamoto/fugumt-en-ja-ct2";
/// 英日モデルの git コミット SHA (Hugging Face `sha`)
pub const EN_JA_REVISION: &str = "5bdad25200fcf251bbf019a6ee613002df52869b";
/// 英日 `model.bin` の SHA-256 (LFS oid)
pub const EN_JA_MODEL_BIN_SHA256: &str =
    "4c05943b9c91597e52600e4dbd8ece8388ee804da97a782bd1ea91aef93e2104";
/// 英日 `model.bin` のバイトサイズ
pub const EN_JA_MODEL_BIN_SIZE: u64 = 121_644_654;
/// 英日 `config.json` の SHA-256
pub const EN_JA_CONFIG_JSON_SHA256: &str =
    "8f6496adfc930cbfecbe8281112197705c488fab47d34b4829b06d7f478909af";
/// 英日 `config.json` のバイトサイズ
pub const EN_JA_CONFIG_JSON_SIZE: u64 = 223;
/// 英日 `source.spm` / `target.spm` の SHA-256 (同一内容)
pub const EN_JA_SPM_SHA256: &str =
    "92fcbf6449e47457866ec98891dab09ef625e57d9637fe3fdbbe44fc1a365b6d";
/// 英日 `source.spm` / `target.spm` のバイトサイズ
pub const EN_JA_SPM_SIZE: u64 = 768_297;
/// 英日 `shared_vocabulary.json` の SHA-256
pub const EN_JA_SHARED_VOCAB_SHA256: &str =
    "a884fccf9738a2989fbd873757970ab46c4ab9a642d0e0c52ca589bfc6a6e164";
/// 英日 `shared_vocabulary.json` のバイトサイズ
pub const EN_JA_SHARED_VOCAB_SIZE: u64 = 578_183;

/// 日英モデルの Hugging Face リポジトリ
pub const JA_EN_REPO: &str = "shift-ykurami/fugumt-ja-en-ct2-f32";
/// 日英モデルの git コミット SHA (Hugging Face `sha`)
pub const JA_EN_REVISION: &str = "89a4c3f002b243dec93f31775092d3be31b5a224";
/// 日英 `model.bin` の SHA-256 (LFS oid)
pub const JA_EN_MODEL_BIN_SHA256: &str =
    "eeefa96545c87541a2bb44caf764485b0a90407563621ec5ed2e9a00b86d7668";
/// 日英 `model.bin` のバイトサイズ
pub const JA_EN_MODEL_BIN_SIZE: u64 = 243_277_895;
/// 日英 `config.json` の SHA-256
pub const JA_EN_CONFIG_JSON_SHA256: &str =
    "8f6496adfc930cbfecbe8281112197705c488fab47d34b4829b06d7f478909af";
/// 日英 `config.json` のバイトサイズ
pub const JA_EN_CONFIG_JSON_SIZE: u64 = 223;
/// 日英 `source.spm` / `target.spm` の SHA-256 (同一内容)
pub const JA_EN_SPM_SHA256: &str =
    "2b75a55d81ba5be08d5cc971eecbb03d8efaf66382f2a4f9f0a5fe2fca2b6741";
/// 日英 `source.spm` / `target.spm` のバイトサイズ
pub const JA_EN_SPM_SIZE: u64 = 796_876;
/// 日英 `shared_vocabulary.json` の SHA-256
pub const JA_EN_SHARED_VOCAB_SHA256: &str =
    "d56a27ebfefb9d0e35ab4b46d69a5d5ea9fa32879414a73ec23540b3714c8345";
/// 日英 `shared_vocabulary.json` のバイトサイズ
pub const JA_EN_SHARED_VOCAB_SIZE: u64 = 648_244;

/// `quickmt` 英日モデルの Hugging Face リポジトリ
pub const QUICKMT_EN_JA_REPO: &str = "quickmt/quickmt-en-ja";
/// `quickmt` 英日モデルの git コミット SHA (Hugging Face `sha`)
pub const QUICKMT_EN_JA_REVISION: &str = "c09e98b8438a239a8210060114cea19c426c0559";
/// `quickmt` 英日 `model.bin` の SHA-256 (LFS oid)
const QUICKMT_EN_JA_MODEL_BIN_SHA256: &str =
    "a2653ed557273846433473e87bc35e482d956dd529be02faafc0ab9597816585";
/// `quickmt` 英日 `model.bin` のバイトサイズ
const QUICKMT_EN_JA_MODEL_BIN_SIZE: u64 = 401_699_775;
/// `quickmt` 英日の英語側 `SentencePiece` (入力側) の SHA-256
const QUICKMT_EN_JA_SOURCE_SPM_SHA256: &str =
    "01dc857df9df5987bec61812d1fbc2e78ad530346c09fe3ffaf27184358ab8fd";
/// `quickmt` 英日の英語側 `SentencePiece` (入力側) のバイトサイズ
const QUICKMT_EN_JA_SOURCE_SPM_SIZE: u64 = 583_983;
/// `quickmt` 英日の日本語側 `SentencePiece` (出力側) の SHA-256
const QUICKMT_EN_JA_TARGET_SPM_SHA256: &str =
    "cbd449d7e92d850f6d36efeafb40cea3a8468f55db0ca751ee4ece0ceb70d19b";
/// `quickmt` 英日の日本語側 `SentencePiece` (出力側) のバイトサイズ
const QUICKMT_EN_JA_TARGET_SPM_SIZE: u64 = 583_133;
/// `quickmt` 英日の入力側語彙の SHA-256
const QUICKMT_EN_JA_SOURCE_VOCAB_SHA256: &str =
    "b896ae8632a0ebb369c5982658c3bd94eefa01e4574ccd659d87272498bbe743";
/// `quickmt` 英日の入力側語彙のバイトサイズ
const QUICKMT_EN_JA_SOURCE_VOCAB_SIZE: u64 = 332_239;
/// `quickmt` 英日の出力側語彙の SHA-256
const QUICKMT_EN_JA_TARGET_VOCAB_SHA256: &str =
    "b130ef6213111d052be24288d6a0ac1eecf2b0bbe54cc4f7d63b56d2bd57c334";
/// `quickmt` 英日の出力側語彙のバイトサイズ
const QUICKMT_EN_JA_TARGET_VOCAB_SIZE: u64 = 435_375;

/// `quickmt` 日英モデルの Hugging Face リポジトリ
pub const QUICKMT_JA_EN_REPO: &str = "quickmt/quickmt-ja-en";
/// `quickmt` 日英モデルの git コミット SHA (Hugging Face `sha`)
pub const QUICKMT_JA_EN_REVISION: &str = "e9ae594ff322d95254d730867c6166b25fd2c704";
/// `quickmt` 日英 `model.bin` の SHA-256 (LFS oid)
const QUICKMT_JA_EN_MODEL_BIN_SHA256: &str =
    "d11276f68986d951edc1e5b4b634e00f1f9c493eb14519598be975630965eb47";
/// `quickmt` 日英 `model.bin` のバイトサイズ
const QUICKMT_JA_EN_MODEL_BIN_SIZE: u64 = 407_101_843;
/// `quickmt` 日英の日本語側 `SentencePiece` (入力側) の SHA-256
const QUICKMT_JA_EN_SOURCE_SPM_SHA256: &str =
    "438e5f7fd498d76b057ca8b6759470b82eb3855b81a67718face917407b31ff5";
/// `quickmt` 日英の日本語側 `SentencePiece` (入力側) のバイトサイズ
const QUICKMT_JA_EN_SOURCE_SPM_SIZE: u64 = 816_774;
/// `quickmt` 日英の英語側 `SentencePiece` (出力側) の SHA-256
const QUICKMT_JA_EN_TARGET_SPM_SHA256: &str =
    "d2e58f48c0d030d6b4e6b183ebca7068704ef9cce640f090abfea4ac9ea11da0";
/// `quickmt` 日英の英語側 `SentencePiece` (出力側) のバイトサイズ
const QUICKMT_JA_EN_TARGET_SPM_SIZE: u64 = 797_948;
/// `quickmt` 日英の入力側語彙の SHA-256
const QUICKMT_JA_EN_SOURCE_VOCAB_SHA256: &str =
    "991033d8ce6387bea59e2eb5baa1619a0fd7f0fdba00829d6b36de41664cfecd";
/// `quickmt` 日英の入力側語彙のバイトサイズ
const QUICKMT_JA_EN_SOURCE_VOCAB_SIZE: u64 = 749_282;
/// `quickmt` 日英の出力側語彙の SHA-256
const QUICKMT_JA_EN_TARGET_VOCAB_SHA256: &str =
    "ddf086241bf6d962dabbc1eb8cfb07dfdacc4dfb68864ff82d6ebe842959abf8";
/// `quickmt` 日英の出力側語彙のバイトサイズ
const QUICKMT_JA_EN_TARGET_VOCAB_SIZE: u64 = 538_306;

/// `quickmt` の `config.json` の SHA-256 (英日・日英で同一内容)
const QUICKMT_CONFIG_JSON_SHA256: &str =
    "66edc5d58ceb812a41b4b784497001f815c35400884f40984b19de29e1bc3d69";
/// `quickmt` の `config.json` のバイトサイズ
const QUICKMT_CONFIG_JSON_SIZE: u64 = 223;

/// Hy-MT3 (GGUF) の Hugging Face リポジトリ。英日・日英で同じ 1 ファイルを使う
pub const HY_MT3_REPO: &str = "tencent/Hy-MT3-1.8B-GGUF";
/// Hy-MT3 の git コミット SHA (Hugging Face `sha`)
pub const HY_MT3_REVISION: &str = "02969629feae5b30a9c084179517a5de188f8862";
/// Hy-MT3 の重み (4 bit 量子化の GGUF)。トークナイザも含む
pub const HY_MT3_MODEL_FILE: &str = "Hy-MT3-1.8B-Q4_K_M.gguf";
/// Hy-MT3 の重みの SHA-256 (LFS oid)
const HY_MT3_MODEL_SHA256: &str =
    "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942";
/// Hy-MT3 の重みのバイトサイズ
const HY_MT3_MODEL_SIZE: u64 = 1_348_432_160;

/// 推論に必要な重みファイル
pub const MODEL_BIN_FILE: &str = "model.bin";
/// `CTranslate2` の設定ファイル
pub const CONFIG_JSON_FILE: &str = "config.json";
/// `SentencePiece` のソース側
pub const SOURCE_SPM_FILE: &str = "source.spm";
/// `SentencePiece` のターゲット側
pub const TARGET_SPM_FILE: &str = "target.spm";
/// `CTranslate2` の共有語彙
pub const SHARED_VOCABULARY_FILE: &str = "shared_vocabulary.json";
/// 単一 `SentencePiece` モデル (変換スクリプト向け)
pub const SPM_MODEL_FILE: &str = "spm.model";
/// `quickmt` の入力側 `SentencePiece`
const QUICKMT_SOURCE_SPM_FILE: &str = "src.spm.model";
/// `quickmt` の出力側 `SentencePiece`
const QUICKMT_TARGET_SPM_FILE: &str = "tgt.spm.model";
/// `quickmt` の入力側語彙
const QUICKMT_SOURCE_VOCABULARY_FILE: &str = "source_vocabulary.json";
/// `quickmt` の出力側語彙
const QUICKMT_TARGET_VOCABULARY_FILE: &str = "target_vocabulary.json";
/// `quickmt` のトークナイザ。入力の末尾に `</s>` を付けずに学習している
const QUICKMT_TOKENIZER: TokenizerSpec = TokenizerSpec::SentencePiece {
    source: QUICKMT_SOURCE_SPM_FILE,
    target: QUICKMT_TARGET_SPM_FILE,
};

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
    /// `source.spm`+`target.spm` のほか、変換スクリプトが置く `spm.model` も受け付ける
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
// 固定版
// ======================================================================

/// `FuguMT` 英日で `model.bin` 以外に取得するファイル
const FUGUMT_EN_JA_SIDECARS: [PinnedFile; 4] = [
    PinnedFile {
        name: CONFIG_JSON_FILE,
        sha256: EN_JA_CONFIG_JSON_SHA256,
        size: EN_JA_CONFIG_JSON_SIZE,
    },
    PinnedFile {
        name: SOURCE_SPM_FILE,
        sha256: EN_JA_SPM_SHA256,
        size: EN_JA_SPM_SIZE,
    },
    PinnedFile {
        name: TARGET_SPM_FILE,
        sha256: EN_JA_SPM_SHA256,
        size: EN_JA_SPM_SIZE,
    },
    PinnedFile {
        name: SHARED_VOCABULARY_FILE,
        sha256: EN_JA_SHARED_VOCAB_SHA256,
        size: EN_JA_SHARED_VOCAB_SIZE,
    },
];

/// `FuguMT` 日英で `model.bin` 以外に取得するファイル
const FUGUMT_JA_EN_SIDECARS: [PinnedFile; 4] = [
    PinnedFile {
        name: CONFIG_JSON_FILE,
        sha256: JA_EN_CONFIG_JSON_SHA256,
        size: JA_EN_CONFIG_JSON_SIZE,
    },
    PinnedFile {
        name: SOURCE_SPM_FILE,
        sha256: JA_EN_SPM_SHA256,
        size: JA_EN_SPM_SIZE,
    },
    PinnedFile {
        name: TARGET_SPM_FILE,
        sha256: JA_EN_SPM_SHA256,
        size: JA_EN_SPM_SIZE,
    },
    PinnedFile {
        name: SHARED_VOCABULARY_FILE,
        sha256: JA_EN_SHARED_VOCAB_SHA256,
        size: JA_EN_SHARED_VOCAB_SIZE,
    },
];

/// `quickmt` 英日で `model.bin` 以外に取得するファイル
const QUICKMT_EN_JA_SIDECARS: [PinnedFile; 5] = [
    PinnedFile {
        name: CONFIG_JSON_FILE,
        sha256: QUICKMT_CONFIG_JSON_SHA256,
        size: QUICKMT_CONFIG_JSON_SIZE,
    },
    PinnedFile {
        name: QUICKMT_SOURCE_SPM_FILE,
        sha256: QUICKMT_EN_JA_SOURCE_SPM_SHA256,
        size: QUICKMT_EN_JA_SOURCE_SPM_SIZE,
    },
    PinnedFile {
        name: QUICKMT_TARGET_SPM_FILE,
        sha256: QUICKMT_EN_JA_TARGET_SPM_SHA256,
        size: QUICKMT_EN_JA_TARGET_SPM_SIZE,
    },
    PinnedFile {
        name: QUICKMT_SOURCE_VOCABULARY_FILE,
        sha256: QUICKMT_EN_JA_SOURCE_VOCAB_SHA256,
        size: QUICKMT_EN_JA_SOURCE_VOCAB_SIZE,
    },
    PinnedFile {
        name: QUICKMT_TARGET_VOCABULARY_FILE,
        sha256: QUICKMT_EN_JA_TARGET_VOCAB_SHA256,
        size: QUICKMT_EN_JA_TARGET_VOCAB_SIZE,
    },
];

/// `quickmt` 日英で `model.bin` 以外に取得するファイル
const QUICKMT_JA_EN_SIDECARS: [PinnedFile; 5] = [
    PinnedFile {
        name: CONFIG_JSON_FILE,
        sha256: QUICKMT_CONFIG_JSON_SHA256,
        size: QUICKMT_CONFIG_JSON_SIZE,
    },
    PinnedFile {
        name: QUICKMT_SOURCE_SPM_FILE,
        sha256: QUICKMT_JA_EN_SOURCE_SPM_SHA256,
        size: QUICKMT_JA_EN_SOURCE_SPM_SIZE,
    },
    PinnedFile {
        name: QUICKMT_TARGET_SPM_FILE,
        sha256: QUICKMT_JA_EN_TARGET_SPM_SHA256,
        size: QUICKMT_JA_EN_TARGET_SPM_SIZE,
    },
    PinnedFile {
        name: QUICKMT_SOURCE_VOCABULARY_FILE,
        sha256: QUICKMT_JA_EN_SOURCE_VOCAB_SHA256,
        size: QUICKMT_JA_EN_SOURCE_VOCAB_SIZE,
    },
    PinnedFile {
        name: QUICKMT_TARGET_VOCABULARY_FILE,
        sha256: QUICKMT_JA_EN_TARGET_VOCAB_SHA256,
        size: QUICKMT_JA_EN_TARGET_VOCAB_SIZE,
    },
];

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

/// 固定サイズがダウンロード可能な範囲か
///
/// # Arguments
/// * `size` - ピンしたバイトサイズ
///
/// # Returns
/// * `bool` - 1 以上かつ絶対上限以下なら `true`
#[must_use]
pub const fn pinned_file_size_allowed(size: u64) -> bool {
    size > 0 && size <= MAX_MODEL_FILE_BYTES
}

/// 推論に必要なファイルが揃っているか
///
/// 重みファイル (`model.bin` など) に加え、`tokenizer` が読むファイルが要る
/// `CTranslate2` の系統は `config.json` も要る
/// `TokenizerSpec::Auto` は `source.spm`+`target.spm` か `spm.model`
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 固定版 (重みのファイル名とトークナイザの読み込み方)
///
/// # Returns
/// * `bool` - 必要ファイルがあれば `true`
#[must_use]
pub fn has_required_files(dir: &Path, spec: &ModelSpec) -> bool {
    if !dir.join(spec.model_bin.name).is_file() {
        return false;
    }
    match spec.tokenizer {
        TokenizerSpec::Embedded => true,
        tokenizer => dir.join(CONFIG_JSON_FILE).is_file() && has_tokenizer(dir, tokenizer),
    }
}

fn has_tokenizer(dir: &Path, tokenizer: TokenizerSpec) -> bool {
    match tokenizer {
        TokenizerSpec::Embedded => true,
        TokenizerSpec::Auto => {
            let dual = dir.join(SOURCE_SPM_FILE).is_file() && dir.join(TARGET_SPM_FILE).is_file();
            dual || dir.join(SPM_MODEL_FILE).is_file()
        }
        TokenizerSpec::SentencePiece { source, target } => {
            dir.join(source).is_file() && dir.join(target).is_file()
        }
    }
}

/// `model.bin` のサイズが固定値と一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `bool` - ファイルがありサイズが一致すれば `true`
#[must_use]
pub fn model_bin_size_matches(dir: &Path, spec: &ModelSpec) -> bool {
    fs::metadata(dir.join(spec.model_bin.name)).is_ok_and(|meta| meta.len() == spec.model_bin.size)
}

/// ファイルの SHA-256 を小文字16進で返す
///
/// # Arguments
/// * `path` - ハッシュするファイル
///
/// # Returns
/// * `io::Result<String>` - 64 桁の16進
///
/// # Errors
/// 読み取りに失敗した場合
pub fn sha256_hex_of_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// `model.bin` の SHA-256 が固定値と一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `io::Result<bool>` - 一致すれば `true`
///
/// # Errors
/// ファイルを読めない場合
pub fn model_bin_sha256_matches(dir: &Path, spec: &ModelSpec) -> io::Result<bool> {
    pinned_file_sha256_matches(dir, &spec.model_bin)
}

/// 固定ファイルのサイズが一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `file` - 期待するファイル
///
/// # Returns
/// * `bool` - ファイルがありサイズが一致すれば `true`
#[must_use]
pub fn pinned_file_size_matches(dir: &Path, file: &PinnedFile) -> bool {
    fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.len() == file.size)
}

/// 固定ファイルの SHA-256 が一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `file` - 期待するファイル
///
/// # Returns
/// * `io::Result<bool>` - 一致すれば `true`
///
/// # Errors
/// ファイルを読めない場合
pub fn pinned_file_sha256_matches(dir: &Path, file: &PinnedFile) -> io::Result<bool> {
    let actual = sha256_hex_of_file(&dir.join(file.name))?;
    Ok(actual == file.sha256)
}

/// `model.bin` 以外の固定ファイルがサイズ・ハッシュとも一致するか
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `bool` - すべて一致すれば `true`
#[must_use]
pub fn pinned_sidecars_match(dir: &Path, spec: &ModelSpec) -> bool {
    spec.sidecars.iter().all(|file| {
        pinned_file_size_matches(dir, file)
            && pinned_file_sha256_matches(dir, file).unwrap_or(false)
    })
}

/// 固定ファイルすべてのサイズと SHA-256 を照合する
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 期待する固定版
///
/// # Returns
/// * `Result<(), Error>` - すべて一致すれば `Ok`
///
/// # Errors
/// 不足・サイズ不一致・ハッシュ不一致のいずれか
pub fn verify_pinned_files(dir: &Path, spec: &ModelSpec) -> Result<(), crate::error::Error> {
    use crate::error::ModelError;

    for file in spec.pinned_files() {
        let actual = fs::metadata(dir.join(file.name))
            .map(|meta| meta.len())
            .ok();
        if actual != Some(file.size) {
            return Err(ModelError::SizeMismatch {
                name: file.name,
                expected: file.size,
                actual: actual.unwrap_or(0),
            }
            .into());
        }
        if !pinned_file_sha256_matches(dir, &file)? {
            return Err(ModelError::Integrity { name: file.name }.into());
        }
    }
    Ok(())
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use sha2::{Digest, Sha256};

    /// `CTranslate2` の固定版のトークナイザだけを差し替える
    fn ct2_spec(tokenizer: TokenizerSpec) -> ModelSpec {
        ModelSpec {
            tokenizer,
            ..spec(ModelFamily::FuguMt, TranslationDirection::EnJa)
        }
    }

    /// 方向ごとのリポジトリと revision が空でないこと
    #[test]
    fn spec_pins_repo_and_revision() {
        let en_ja = spec(ModelFamily::FuguMt, TranslationDirection::EnJa);
        let ja_en = spec(ModelFamily::FuguMt, TranslationDirection::JaEn);
        assert_eq!(en_ja.repo, EN_JA_REPO);
        assert_eq!(ja_en.repo, JA_EN_REPO);
        assert_ne!(en_ja.revision, ja_en.revision);
        assert_eq!(en_ja.revision.len(), 40);
        assert_eq!(ja_en.revision.len(), 40);
        for spec in [en_ja, ja_en] {
            for file in spec.pinned_files() {
                assert_eq!(file.sha256.len(), 64);
                assert!(pinned_file_size_allowed(file.size));
                assert!(!file.name.contains('/') && !file.name.contains('\\'));
                assert_ne!(file.name, "..");
            }
        }
        assert_eq!(en_ja.model_bin.name, MODEL_BIN_FILE);
        assert_eq!(en_ja.model_bin.sha256, EN_JA_MODEL_BIN_SHA256);
        assert_eq!(ja_en.model_bin.size, JA_EN_MODEL_BIN_SIZE);
        assert_eq!(en_ja.sidecars[0].sha256, EN_JA_CONFIG_JSON_SHA256);
        assert_eq!(en_ja.sidecars[1].size, EN_JA_SPM_SIZE);
        assert_eq!(ja_en.sidecars[2].sha256, JA_EN_SPM_SHA256);
        assert_eq!(
            en_ja.pinned_total_size(),
            en_ja.pinned_files().map(|file| file.size).sum::<u64>()
        );
        assert!(en_ja.pinned_total_size() > EN_JA_MODEL_BIN_SIZE);
        assert!(ja_en.pinned_total_size() > JA_EN_MODEL_BIN_SIZE);
    }

    /// 固定ファイルの先頭が重みで、名前が重複しないこと
    ///
    /// `CTranslate2` の系統の重みは `model.bin`
    #[test]
    fn pinned_files_start_with_model_bin_and_are_unique() {
        for family in ModelFamily::ALL {
            for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
                let spec = spec(family, direction);
                let names: Vec<_> = spec.pinned_files().map(|file| file.name).collect();
                assert_eq!(names.first(), Some(&spec.model_bin.name));
                if !family.uses_llama() {
                    assert_eq!(spec.model_bin.name, MODEL_BIN_FILE);
                }
                assert!(
                    !spec
                        .sidecars
                        .iter()
                        .any(|file| file.name == spec.model_bin.name)
                );
                let mut unique = names.clone();
                unique.sort_unstable();
                unique.dedup();
                assert_eq!(unique.len(), names.len(), "{family:?} {direction:?}");
            }
        }
    }

    /// `quickmt` は入出力別の `SentencePiece` を使い、固定ファイルが取得上限に収まること
    #[test]
    fn quickmt_spec_uses_separate_tokenizers() {
        let en_ja = spec(ModelFamily::QuickMt, TranslationDirection::EnJa);
        let ja_en = spec(ModelFamily::QuickMt, TranslationDirection::JaEn);
        assert_eq!(en_ja.repo, QUICKMT_EN_JA_REPO);
        assert_eq!(ja_en.repo, QUICKMT_JA_EN_REPO);
        assert_ne!(en_ja.revision, ja_en.revision);
        for spec in [en_ja, ja_en] {
            assert_eq!(spec.revision.len(), 40);
            assert_eq!(spec.tokenizer, QUICKMT_TOKENIZER);
            for file in spec.pinned_files() {
                assert_eq!(file.sha256.len(), 64);
                assert!(pinned_file_size_allowed(file.size));
                assert!(!file.name.contains('/') && !file.name.contains('\\'));
            }
        }
        // 入力側と出力側は別の `SentencePiece`
        assert_ne!(en_ja.sidecars[1].sha256, en_ja.sidecars[2].sha256);
        assert_ne!(ja_en.sidecars[1].sha256, ja_en.sidecars[2].sha256);
    }

    /// Hy-MT3 は両方向で同じ GGUF 1 つを使い、取得上限に収まること
    #[test]
    fn hy_mt3_spec_shares_one_gguf() {
        let en_ja = spec(ModelFamily::HyMt3, TranslationDirection::EnJa);
        let ja_en = spec(ModelFamily::HyMt3, TranslationDirection::JaEn);
        assert_eq!(en_ja, ja_en);
        assert!(ModelFamily::HyMt3.shares_directions());
        assert!(!ModelFamily::QuickMt.shares_directions());
        assert_eq!(en_ja.repo, HY_MT3_REPO);
        assert_eq!(en_ja.revision.len(), 40);
        assert_eq!(en_ja.model_bin.sha256.len(), 64);
        assert!(pinned_file_size_allowed(en_ja.model_bin.size));
        assert_eq!(en_ja.sidecars, &[]);
        assert_eq!(en_ja.tokenizer, TokenizerSpec::Embedded);
    }

    /// トークナイザを含む GGUF は重みだけで足りること
    #[test]
    fn has_required_files_accepts_gguf_alone() {
        let dir_guard = TempDir::new("required-gguf");
        let dir = dir_guard.path().to_path_buf();
        let gguf = spec(ModelFamily::HyMt3, TranslationDirection::EnJa);
        assert!(!has_required_files(&dir, &gguf));
        fs::write(dir.join(HY_MT3_MODEL_FILE), b"x").expect("gguf");
        assert!(has_required_files(&dir, &gguf));
        // `CTranslate2` の系統は同じ配置では足りない
        assert!(!has_required_files(&dir, &ct2_spec(TokenizerSpec::Auto)));
    }

    /// 設定に書く系統名が固定であること
    #[test]
    fn model_family_serializes_to_stable_names() {
        #[derive(Serialize, Deserialize)]
        struct Holder {
            model: ModelFamily,
        }
        for (family, name) in [
            (ModelFamily::FuguMt, "fugumt"),
            (ModelFamily::QuickMt, "quickmt"),
            (ModelFamily::HyMt3, "hy-mt3"),
        ] {
            let text = toml::to_string(&Holder { model: family }).expect("serialize");
            assert_eq!(text.trim(), format!("model = \"{name}\""));
            let back: Holder = toml::from_str(&text).expect("deserialize");
            assert_eq!(back.model, family);
        }
    }

    /// 固定サイズ 0 と絶対上限超過を拒否すること
    #[test]
    fn pinned_file_size_allowed_rejects_zero_and_over_max() {
        assert!(!pinned_file_size_allowed(0));
        assert!(pinned_file_size_allowed(MAX_MODEL_FILE_BYTES));
        assert!(!pinned_file_size_allowed(MAX_MODEL_FILE_BYTES + 1));
    }

    /// `model.bin` だけでは不足とみなすこと
    #[test]
    fn has_required_files_rejects_weights_only() {
        let dir_guard = TempDir::new("required-weights-only");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        assert!(!has_required_files(&dir, &ct2_spec(TokenizerSpec::Auto)));
    }

    /// 重み・設定・`SentencePiece` が揃えば足りること
    #[test]
    fn has_required_files_accepts_spm_pair() {
        let dir_guard = TempDir::new("required-spm");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        fs::write(dir.join(CONFIG_JSON_FILE), b"{}").expect("config");
        fs::write(dir.join(SOURCE_SPM_FILE), b"s").expect("src spm");
        fs::write(dir.join(TARGET_SPM_FILE), b"t").expect("tgt spm");
        assert!(has_required_files(&dir, &ct2_spec(TokenizerSpec::Auto)));
    }

    /// 単一 `spm.model` でもトークナイザありとみなすこと
    #[test]
    fn has_required_files_accepts_spm_model() {
        let dir_guard = TempDir::new("required-spm-model");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        fs::write(dir.join(CONFIG_JSON_FILE), b"{}").expect("config");
        fs::write(dir.join(SPM_MODEL_FILE), b"s").expect("spm");
        assert!(has_required_files(&dir, &ct2_spec(TokenizerSpec::Auto)));
    }

    /// 入出力別の `SentencePiece` は指定の 2 ファイルを要求すること
    ///
    /// `Auto` が受け付ける `source.spm`+`target.spm` や `spm.model` では足りない
    #[test]
    fn has_required_files_requires_named_spm_pair() {
        let tokenizer = TokenizerSpec::SentencePiece {
            source: "src.spm.model",
            target: "tgt.spm.model",
        };
        let dir_guard = TempDir::new("required-named-spm");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        fs::write(dir.join(CONFIG_JSON_FILE), b"{}").expect("config");
        fs::write(dir.join(SOURCE_SPM_FILE), b"s").expect("src spm");
        fs::write(dir.join(TARGET_SPM_FILE), b"t").expect("tgt spm");
        fs::write(dir.join(SPM_MODEL_FILE), b"m").expect("spm");
        assert!(!has_required_files(&dir, &ct2_spec(tokenizer)));

        fs::write(dir.join("src.spm.model"), b"s").expect("named src");
        assert!(!has_required_files(&dir, &ct2_spec(tokenizer)));
        fs::write(dir.join("tgt.spm.model"), b"t").expect("named tgt");
        assert!(has_required_files(&dir, &ct2_spec(tokenizer)));
    }

    /// ファイル SHA-256 が `Sha256::digest` と一致すること
    #[test]
    fn sha256_hex_of_file_matches_digest() {
        let dir_guard = TempDir::new("sha256-file");
        let dir = dir_guard.path().to_path_buf();
        let path = dir.join("payload.bin");
        let payload = b"lokutrans-model-hash";
        fs::write(&path, payload).expect("write");
        let expected = to_hex(&Sha256::digest(payload));
        assert_eq!(sha256_hex_of_file(&path).expect("hash"), expected);
    }
}
