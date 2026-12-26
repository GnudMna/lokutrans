//! `models` のテスト

use std::fs;
use std::io;
use std::path::Path;

use super::install::{
    backup_dir, copy_dir, copy_into_place, copy_model_dir_if_needed, install_snapshot,
    remove_leftover_staging, staging_dir, swap_into_place,
};
use super::*;
use crate::test_support::TempDir;
use manifest::MANIFEST_FILE;
use spec::{CONFIG_JSON_FILE, MODEL_BIN_FILE, PinnedFile, SOURCE_SPM_FILE, TARGET_SPM_FILE};

const FAKE_SPEC: ModelSpec = ModelSpec {
    repo: "owner/name",
    revision: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    model_bin: PinnedFile {
        name: MODEL_BIN_FILE,
        sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
        size: 7,
    },
    sidecars: &FAKE_SIDECARS,
    tokenizer: TokenizerSpec::Auto,
};

const FAKE_SIDECARS: [PinnedFile; 4] = [
    PinnedFile {
        name: CONFIG_JSON_FILE,
        sha256: "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
        size: 2,
    },
    PinnedFile {
        name: SOURCE_SPM_FILE,
        sha256: "043a718774c572bd8a25adbeb1bfcd5c0256ae11cecf9f9c3f925d0e52beaf89",
        size: 1,
    },
    PinnedFile {
        name: TARGET_SPM_FILE,
        sha256: "e3b98a4da31a127d4bde6e43033f66ba274cab0eb7eb1c70ec41402bf6273dd8",
        size: 1,
    },
    PinnedFile {
        name: spec::SHARED_VOCABULARY_FILE,
        sha256: "273e2549599ddf859b4c24385dfb4dcc23e8e66994c2c176b90c602f77a795c0",
        size: 5,
    },
];

fn write_required(dir: &Path, weights: &[u8]) {
    fs::create_dir_all(dir).expect("mkdir");
    fs::write(dir.join(MODEL_BIN_FILE), weights).expect("model");
    fs::write(dir.join(CONFIG_JSON_FILE), b"{}").expect("config");
    fs::write(dir.join(SOURCE_SPM_FILE), b"s").expect("src spm");
    fs::write(dir.join(TARGET_SPM_FILE), b"t").expect("tgt spm");
    fs::write(dir.join(spec::SHARED_VOCABULARY_FILE), b"vocab").expect("vocab");
}

/// `FuguMT` の配置先が `models/{en-ja,ja-en}` であること
#[test]
fn local_dirs_use_documented_names() {
    let en_ja = local_model_dir(ModelFamily::FuguMt, TranslationDirection::EnJa);
    let ja_en = local_model_dir(ModelFamily::FuguMt, TranslationDirection::JaEn);
    assert_eq!(
        en_ja.file_name().and_then(|name| name.to_str()),
        Some("en-ja")
    );
    assert_eq!(
        ja_en.file_name().and_then(|name| name.to_str()),
        Some("ja-en")
    );
    assert_eq!(en_ja.parent(), ja_en.parent());
    assert_eq!(
        en_ja
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str()),
        Some("models")
    );
    assert_eq!(
        huggingface_repo(ModelFamily::FuguMt, TranslationDirection::EnJa),
        EN_JA_REPO
    );
    assert_eq!(
        huggingface_revision(ModelFamily::FuguMt, TranslationDirection::EnJa),
        EN_JA_REVISION
    );
    assert_eq!(
        huggingface_revision(ModelFamily::FuguMt, TranslationDirection::JaEn),
        JA_EN_REVISION
    );
}

/// `quickmt` の配置先が `models/quickmt/{en-ja,ja-en}` で、`FuguMT` と重ならないこと
#[test]
fn quickmt_dirs_nest_under_family_name() {
    for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
        let fugumt = local_model_dir(ModelFamily::FuguMt, direction);
        let quickmt = local_model_dir(ModelFamily::QuickMt, direction);
        assert_eq!(quickmt.file_name(), fugumt.file_name());
        assert_eq!(
            quickmt.parent(),
            Some(models_root().join("quickmt").as_path())
        );
        assert!(!fugumt.starts_with(models_root().join("quickmt")));
    }
    assert_eq!(
        huggingface_repo(ModelFamily::QuickMt, TranslationDirection::JaEn),
        QUICKMT_JA_EN_REPO
    );
}

/// スナップショットを配置しマニフェスト付きの固定版にすること
#[test]
fn install_snapshot_writes_manifest_for_pinned_files() {
    let root_guard = TempDir::new("install-snapshot");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    write_required(&src, b"weights");

    install_snapshot(&src, &dest, &FAKE_SPEC).expect("install");

    assert!(has_required_files(&dest, &FAKE_SPEC));
    assert_eq!(
        evaluate_local(&dest, &FAKE_SPEC),
        LocalModelStatus::Pinned {
            record_manifest: false
        }
    );
    assert!(!dest.with_file_name(".en-ja-tmp").exists());
}

/// 差し替えが旧版を置き換え、退避を残さないこと
#[test]
fn swap_into_place_replaces_and_removes_backup() {
    let root_guard = TempDir::new("swap-replace");
    let root = root_guard.path();
    let (tmp, dest) = (root.join("tmp"), root.join("dest"));
    fs::create_dir_all(&tmp).expect("mkdir");
    fs::create_dir_all(&dest).expect("mkdir");
    fs::write(tmp.join("f"), "new").expect("write");
    fs::write(dest.join("f"), "old").expect("write");

    swap_into_place(&tmp, &dest).expect("swap");

    assert_eq!(fs::read_to_string(dest.join("f")).expect("read"), "new");
    assert!(!tmp.exists());
    assert!(!backup_dir(&dest).exists());
}

/// 差し替えの途中で落ちて宛先が無い場合は退避から戻すこと
#[test]
fn recover_interrupted_swap_restores_backup() {
    let root_guard = TempDir::new("swap-recover");
    let dest = root_guard.path().join("dest");
    let old = backup_dir(&dest);
    fs::create_dir_all(&old).expect("mkdir");
    fs::write(old.join("f"), "old").expect("write");

    recover_interrupted_swap(&dest);

    assert_eq!(fs::read_to_string(dest.join("f")).expect("read"), "old");
    assert!(!old.exists());
}

/// シンボリックリンクを含む入力はコピーせず拒否すること
#[test]
fn copy_dir_rejects_symlink() {
    let root_guard = TempDir::new("copy-dir-symlink");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    fs::create_dir_all(&src).expect("mkdir");
    // 自身を指すジャンクション (たどるとループする。作成に管理者権限が要らない)
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(src.join("loop"))
        .arg(&src)
        .output()
        .expect("mklink");
    assert!(status.status.success(), "mklink が失敗した");

    let error = copy_dir(&src, &root.join("dest")).expect_err("reject");

    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

/// 読み取り専用属性のファイルもコピーできること
///
/// コピー先は通常の属性になる
#[test]
fn copy_dir_copies_read_only_file() {
    let root_guard = TempDir::new("copy-dir-read-only");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    fs::create_dir_all(&src).expect("mkdir");
    let file = src.join("model.bin");
    fs::write(&file, "data").expect("write");
    let mut permissions = fs::metadata(&file).expect("metadata").permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).expect("set readonly");
    let dest = root.join("dest");

    let result = copy_dir(&src, &dest);

    // TempDir の後始末が失敗しないよう属性を戻す
    result.expect("copy");
    let writable = fs::metadata(dest.join("model.bin"))
        .expect("metadata")
        .permissions();
    fs::set_permissions(&file, writable).expect("clear readonly");
    assert_eq!(
        fs::read_to_string(dest.join("model.bin")).expect("read"),
        "data"
    );
    assert!(
        !fs::metadata(dest.join("model.bin"))
            .expect("metadata")
            .permissions()
            .readonly()
    );
}

/// 検証したスナップショットはコピーせず改名で配置すること
///
/// 系統名のディレクトリ (`quickmt`) がまだ無くても配置する
#[test]
fn install_snapshot_moves_source_into_place() {
    let root_guard = TempDir::new("install-move");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("quickmt").join("en-ja");
    write_required(&src, b"weights");

    install_snapshot(&src, &dest, &FAKE_SPEC).expect("install");

    // 元は残らず、配置先は固定版として使える
    assert!(!src.exists());
    assert_eq!(
        evaluate_local(&dest, &FAKE_SPEC),
        LocalModelStatus::Pinned {
            record_manifest: false
        }
    );
}

/// 改名できないときのコピーは元を残して配置すること
#[test]
fn copy_into_place_keeps_source() {
    let root_guard = TempDir::new("copy-into-place");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("quickmt").join("en-ja");
    write_required(&src, b"weights");

    copy_into_place(&src, &dest, 1).expect("copy");

    assert!(has_required_files(&src, &FAKE_SPEC));
    assert!(has_required_files(&dest, &FAKE_SPEC));
    assert!(!staging_dir(&dest).exists());
}

/// 配置先の空きが足りなければコピーせず空き不足にすること
#[test]
fn copy_into_place_rejects_short_disk() {
    let root_guard = TempDir::new("copy-into-place-short");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    write_required(&src, b"weights");

    let error = copy_into_place(&src, &dest, u64::MAX).expect_err("short");

    assert!(error.is_insufficient_disk());
    assert!(!dest.exists());
    assert!(!staging_dir(&dest).exists());
}

/// 残った一時ディレクトリだけを消して配置先は残すこと
#[test]
fn remove_leftover_staging_keeps_dest() {
    let root_guard = TempDir::new("leftover-staging");
    let root = root_guard.path().to_path_buf();
    let dest = root.join("en-ja");
    write_required(&dest, b"weights");
    write_required(&staging_dir(&dest), b"half");

    remove_leftover_staging(&dest);
    // 残りが無くても何もしない
    remove_leftover_staging(&dest);

    assert!(!staging_dir(&dest).exists());
    assert!(has_required_files(&dest, &FAKE_SPEC));
}

/// `model.bin` が無いスナップショットは配置しないこと
#[test]
fn install_snapshot_rejects_missing_model_bin() {
    let root_guard = TempDir::new("install-snapshot-invalid");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    fs::create_dir_all(&src).expect("mkdir src");
    fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("write config");

    let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
    assert!(!dest.exists());
    assert!(error.to_string().contains("model.bin") || error.to_string().contains("不足"));
}

/// `SentencePiece` が無いスナップショットは配置しないこと
#[test]
fn install_snapshot_rejects_missing_tokenizer() {
    let root_guard = TempDir::new("install-no-tok");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    fs::create_dir_all(&src).expect("mkdir");
    fs::write(src.join(MODEL_BIN_FILE), b"weights").expect("model");
    fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");

    let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
    assert!(!dest.exists());
    assert!(error.to_string().contains("不足"));
}

/// 共有語彙が無いスナップショットは配置しないこと
#[test]
fn install_snapshot_rejects_missing_shared_vocabulary() {
    let root_guard = TempDir::new("install-no-vocab");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    fs::create_dir_all(&src).expect("mkdir");
    fs::write(src.join(MODEL_BIN_FILE), b"weights").expect("model");
    fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");
    fs::write(src.join(SOURCE_SPM_FILE), b"s").expect("src spm");
    fs::write(src.join(TARGET_SPM_FILE), b"t").expect("tgt spm");

    let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
    assert!(!dest.exists());
    assert!(
        error.to_string().contains("shared_vocabulary") || error.to_string().contains("サイズ")
    );
}

/// SHA-256 が違う重みは配置しないこと
#[test]
fn install_snapshot_rejects_hash_mismatch() {
    let root_guard = TempDir::new("install-hash");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    write_required(&src, b"weightX");

    let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("hash");
    assert!(!dest.exists());
    // 取得したファイルは残す
    assert!(src.join(MODEL_BIN_FILE).is_file());
    assert!(error.to_string().contains("SHA-256"));
}

/// トークナイザの SHA-256 が違うスナップショットは配置しないこと
#[test]
fn install_snapshot_rejects_sidecar_hash_mismatch() {
    let root_guard = TempDir::new("install-sidecar-hash");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("en-ja");
    write_required(&src, b"weights");
    fs::write(src.join(SOURCE_SPM_FILE), b"x").expect("tamper spm");

    let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("sidecar");
    assert!(!dest.exists());
    assert!(error.to_string().contains("SHA-256") || error.to_string().contains("サイズ"));
}

/// マニフェスト一致でも sidecar が壊れていれば取り直し対象になること
#[test]
fn evaluate_local_fetches_when_sidecar_tampered() {
    let dir_guard = TempDir::new("eval-sidecar");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"weights");
    write_manifest(&dir, &FAKE_SPEC).expect("manifest");
    fs::write(dir.join(CONFIG_JSON_FILE), b"{x").expect("tamper config");
    assert_eq!(
        evaluate_local(&dir, &FAKE_SPEC),
        LocalModelStatus::NeedsFetch
    );
}

/// 有効なモデルを空の宛先へコピーすること
#[test]
fn copy_model_dir_if_needed_copies_valid_source() {
    let root_guard = TempDir::new("copy-model-ok");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src-en-ja");
    let dest = root.join("data").join("models").join("en-ja");
    write_required(&src, b"weights");
    write_manifest(&src, &FAKE_SPEC).expect("manifest");

    assert!(copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
    assert!(has_required_files(&dest, &FAKE_SPEC));
    assert_eq!(fs::read(dest.join(CONFIG_JSON_FILE)).expect("read"), b"{}");
    assert!(!staging_dir(&dest).exists());
}

/// 前回の中断で残った一時ディレクトリを捨ててコピーし直すこと
///
/// 半端なファイルは一時ディレクトリにしか残らないため、宛先は手元配置と誤判定されない
#[test]
fn copy_model_dir_if_needed_discards_stale_staging() {
    let root_guard = TempDir::new("copy-model-stale");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("dest");
    write_required(&src, b"weights");
    write_manifest(&src, &FAKE_SPEC).expect("manifest");
    let staging = staging_dir(&dest);
    fs::create_dir_all(&staging).expect("staging");
    fs::write(staging.join(MODEL_BIN_FILE), b"half").expect("half model");

    assert!(copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
    assert_eq!(
        evaluate_local(&dest, &FAKE_SPEC),
        LocalModelStatus::Pinned {
            record_manifest: false
        }
    );
    assert!(!staging.exists());
}

/// 宛先が既に固定版ならコピーしないこと
#[test]
fn copy_model_dir_if_needed_skips_ready_dest() {
    let root_guard = TempDir::new("copy-model-skip");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("dest");
    write_required(&src, b"weights");
    write_manifest(&src, &FAKE_SPEC).expect("src manifest");
    write_required(&dest, b"weights");
    write_manifest(&dest, &FAKE_SPEC).expect("dest manifest");
    fs::write(dest.join("keep.txt"), b"old").expect("dest keep");

    assert!(!copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
    assert_eq!(fs::read(dest.join("keep.txt")).expect("read"), b"old");
}

/// 必要ファイルが無い元はコピーしないこと
#[test]
fn copy_model_dir_if_needed_skips_invalid_source() {
    let root_guard = TempDir::new("copy-model-invalid");
    let root = root_guard.path().to_path_buf();
    let src = root.join("src");
    let dest = root.join("dest");
    fs::create_dir_all(&src).expect("src");
    fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");

    assert!(!copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
    assert!(!dest.exists());
}

/// マニフェスト無しでハッシュ一致なら固定版へ昇格すること
#[test]
fn evaluate_local_promotes_matching_unmarked_cache() {
    let dir_guard = TempDir::new("eval-promote");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"weights");
    assert_eq!(
        evaluate_local(&dir, &FAKE_SPEC),
        LocalModelStatus::Pinned {
            record_manifest: true
        }
    );
}

/// 重みは一致しても sidecar が違うと取り直し対象になること
#[test]
fn evaluate_local_fetches_unmarked_when_sidecar_differs() {
    let dir_guard = TempDir::new("eval-unmarked-sidecar");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"weights");
    fs::write(dir.join(TARGET_SPM_FILE), b"x").expect("tamper tgt");
    assert_eq!(
        evaluate_local(&dir, &FAKE_SPEC),
        LocalModelStatus::NeedsFetch
    );
}

/// サイズが違う手元配置は取り直し対象にしないこと
#[test]
fn evaluate_local_keeps_user_converted_weights() {
    let dir_guard = TempDir::new("eval-user");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"converted-int8-weights");
    assert_eq!(
        evaluate_local(&dir, &FAKE_SPEC),
        LocalModelStatus::UserProvided
    );
}

/// 古い revision のマニフェストは取り直し対象になること
#[test]
fn evaluate_local_fetches_stale_manifest() {
    let dir_guard = TempDir::new("eval-stale");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"weights");
    write_manifest(&dir, &FAKE_SPEC).expect("manifest");
    let stale = ModelSpec {
        revision: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ..FAKE_SPEC
    };
    assert_eq!(evaluate_local(&dir, &stale), LocalModelStatus::NeedsFetch);
}

/// 壊れたマニフェストは取り直し対象になること
#[test]
fn evaluate_local_fetches_corrupt_manifest() {
    let dir_guard = TempDir::new("eval-corrupt");
    let dir = dir_guard.path().to_path_buf();
    write_required(&dir, b"weights");
    fs::write(dir.join(MANIFEST_FILE), b"not = toml {").expect("bad manifest");
    assert_eq!(
        evaluate_local(&dir, &FAKE_SPEC),
        LocalModelStatus::NeedsFetch
    );
}

/// 必要ファイル判定がトークナイザを要求すること
#[test]
fn has_required_files_requires_tokenizer() {
    let dir_guard = TempDir::new("alias-valid");
    let dir = dir_guard.path().to_path_buf();
    fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
    assert!(!has_required_files(&dir, &FAKE_SPEC));
    write_required(&dir, b"weights");
    assert!(has_required_files(&dir, &FAKE_SPEC));
}
