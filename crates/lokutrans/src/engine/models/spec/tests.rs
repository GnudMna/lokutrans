//! `spec` のテスト

use std::fs;

use lokutrans_updater::digest::to_hex;
use sha2::{Digest, Sha256};

use super::*;
use crate::test_support::TempDir;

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
