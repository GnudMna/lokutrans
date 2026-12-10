//! 固定版の定数
//!
//! 系統・方向ごとのリポジトリ・revision・SHA-256・サイズと、取得するファイル名、`model.bin` 以外に取得するファイルの一覧

use super::{PinnedFile, TokenizerSpec};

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
pub(super) const QUICKMT_EN_JA_MODEL_BIN_SHA256: &str =
    "a2653ed557273846433473e87bc35e482d956dd529be02faafc0ab9597816585";
/// `quickmt` 英日 `model.bin` のバイトサイズ
pub(super) const QUICKMT_EN_JA_MODEL_BIN_SIZE: u64 = 401_699_775;
/// `quickmt` 英日の英語側 `SentencePiece` (入力側) の SHA-256
pub(super) const QUICKMT_EN_JA_SOURCE_SPM_SHA256: &str =
    "01dc857df9df5987bec61812d1fbc2e78ad530346c09fe3ffaf27184358ab8fd";
/// `quickmt` 英日の英語側 `SentencePiece` (入力側) のバイトサイズ
pub(super) const QUICKMT_EN_JA_SOURCE_SPM_SIZE: u64 = 583_983;
/// `quickmt` 英日の日本語側 `SentencePiece` (出力側) の SHA-256
pub(super) const QUICKMT_EN_JA_TARGET_SPM_SHA256: &str =
    "cbd449d7e92d850f6d36efeafb40cea3a8468f55db0ca751ee4ece0ceb70d19b";
/// `quickmt` 英日の日本語側 `SentencePiece` (出力側) のバイトサイズ
pub(super) const QUICKMT_EN_JA_TARGET_SPM_SIZE: u64 = 583_133;
/// `quickmt` 英日の入力側語彙の SHA-256
pub(super) const QUICKMT_EN_JA_SOURCE_VOCAB_SHA256: &str =
    "b896ae8632a0ebb369c5982658c3bd94eefa01e4574ccd659d87272498bbe743";
/// `quickmt` 英日の入力側語彙のバイトサイズ
pub(super) const QUICKMT_EN_JA_SOURCE_VOCAB_SIZE: u64 = 332_239;
/// `quickmt` 英日の出力側語彙の SHA-256
pub(super) const QUICKMT_EN_JA_TARGET_VOCAB_SHA256: &str =
    "b130ef6213111d052be24288d6a0ac1eecf2b0bbe54cc4f7d63b56d2bd57c334";
/// `quickmt` 英日の出力側語彙のバイトサイズ
pub(super) const QUICKMT_EN_JA_TARGET_VOCAB_SIZE: u64 = 435_375;

/// `quickmt` 日英モデルの Hugging Face リポジトリ
pub const QUICKMT_JA_EN_REPO: &str = "quickmt/quickmt-ja-en";
/// `quickmt` 日英モデルの git コミット SHA (Hugging Face `sha`)
pub const QUICKMT_JA_EN_REVISION: &str = "e9ae594ff322d95254d730867c6166b25fd2c704";
/// `quickmt` 日英 `model.bin` の SHA-256 (LFS oid)
pub(super) const QUICKMT_JA_EN_MODEL_BIN_SHA256: &str =
    "d11276f68986d951edc1e5b4b634e00f1f9c493eb14519598be975630965eb47";
/// `quickmt` 日英 `model.bin` のバイトサイズ
pub(super) const QUICKMT_JA_EN_MODEL_BIN_SIZE: u64 = 407_101_843;
/// `quickmt` 日英の日本語側 `SentencePiece` (入力側) の SHA-256
pub(super) const QUICKMT_JA_EN_SOURCE_SPM_SHA256: &str =
    "438e5f7fd498d76b057ca8b6759470b82eb3855b81a67718face917407b31ff5";
/// `quickmt` 日英の日本語側 `SentencePiece` (入力側) のバイトサイズ
pub(super) const QUICKMT_JA_EN_SOURCE_SPM_SIZE: u64 = 816_774;
/// `quickmt` 日英の英語側 `SentencePiece` (出力側) の SHA-256
pub(super) const QUICKMT_JA_EN_TARGET_SPM_SHA256: &str =
    "d2e58f48c0d030d6b4e6b183ebca7068704ef9cce640f090abfea4ac9ea11da0";
/// `quickmt` 日英の英語側 `SentencePiece` (出力側) のバイトサイズ
pub(super) const QUICKMT_JA_EN_TARGET_SPM_SIZE: u64 = 797_948;
/// `quickmt` 日英の入力側語彙の SHA-256
pub(super) const QUICKMT_JA_EN_SOURCE_VOCAB_SHA256: &str =
    "991033d8ce6387bea59e2eb5baa1619a0fd7f0fdba00829d6b36de41664cfecd";
/// `quickmt` 日英の入力側語彙のバイトサイズ
pub(super) const QUICKMT_JA_EN_SOURCE_VOCAB_SIZE: u64 = 749_282;
/// `quickmt` 日英の出力側語彙の SHA-256
pub(super) const QUICKMT_JA_EN_TARGET_VOCAB_SHA256: &str =
    "ddf086241bf6d962dabbc1eb8cfb07dfdacc4dfb68864ff82d6ebe842959abf8";
/// `quickmt` 日英の出力側語彙のバイトサイズ
pub(super) const QUICKMT_JA_EN_TARGET_VOCAB_SIZE: u64 = 538_306;

/// `quickmt` の `config.json` の SHA-256 (英日・日英で同一内容)
pub(super) const QUICKMT_CONFIG_JSON_SHA256: &str =
    "66edc5d58ceb812a41b4b784497001f815c35400884f40984b19de29e1bc3d69";
/// `quickmt` の `config.json` のバイトサイズ
pub(super) const QUICKMT_CONFIG_JSON_SIZE: u64 = 223;

/// Hy-MT3 (GGUF) の Hugging Face リポジトリ。英日・日英で同じ 1 ファイルを使う
pub const HY_MT3_REPO: &str = "tencent/Hy-MT3-1.8B-GGUF";
/// Hy-MT3 の git コミット SHA (Hugging Face `sha`)
pub const HY_MT3_REVISION: &str = "02969629feae5b30a9c084179517a5de188f8862";
/// Hy-MT3 の重み (4 bit 量子化の GGUF)。トークナイザも含む
pub const HY_MT3_MODEL_FILE: &str = "Hy-MT3-1.8B-Q4_K_M.gguf";
/// Hy-MT3 の重みの SHA-256 (LFS oid)
pub(super) const HY_MT3_MODEL_SHA256: &str =
    "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942";
/// Hy-MT3 の重みのバイトサイズ
pub(super) const HY_MT3_MODEL_SIZE: u64 = 1_348_432_160;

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
/// 単一 `SentencePiece` モデル (自前で変換したモデル向け)
pub const SPM_MODEL_FILE: &str = "spm.model";
/// `quickmt` の入力側 `SentencePiece`
pub(super) const QUICKMT_SOURCE_SPM_FILE: &str = "src.spm.model";
/// `quickmt` の出力側 `SentencePiece`
pub(super) const QUICKMT_TARGET_SPM_FILE: &str = "tgt.spm.model";
/// `quickmt` の入力側語彙
pub(super) const QUICKMT_SOURCE_VOCABULARY_FILE: &str = "source_vocabulary.json";
/// `quickmt` の出力側語彙
pub(super) const QUICKMT_TARGET_VOCABULARY_FILE: &str = "target_vocabulary.json";
/// `quickmt` のトークナイザ。入力の末尾に `</s>` を付けずに学習している
pub(super) const QUICKMT_TOKENIZER: TokenizerSpec = TokenizerSpec::SentencePiece {
    source: QUICKMT_SOURCE_SPM_FILE,
    target: QUICKMT_TARGET_SPM_FILE,
};

// ======================================================================
// 固定版
// ======================================================================

/// `FuguMT` 英日で `model.bin` 以外に取得するファイル
pub(super) const FUGUMT_EN_JA_SIDECARS: [PinnedFile; 4] = [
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
pub(super) const FUGUMT_JA_EN_SIDECARS: [PinnedFile; 4] = [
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
pub(super) const QUICKMT_EN_JA_SIDECARS: [PinnedFile; 5] = [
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
pub(super) const QUICKMT_JA_EN_SIDECARS: [PinnedFile; 5] = [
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
