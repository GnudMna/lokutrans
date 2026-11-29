//! `persist::toml` のテスト

use serde::Deserialize;

use super::*;
use crate::test_support::TempDir;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Sample {
    n: i32,
}

/// 無いファイルは既定値になること
#[test]
fn read_toml_missing_file_returns_default() {
    let dir = TempDir::new("toml-missing");
    let path = dir.join("sample.toml");
    let loaded = read_toml::<Sample>(&path, |_| {}).expect("read");
    assert_eq!(loaded, Sample::default());
}

/// 保存した TOML を読み戻せること
#[test]
fn write_and_read_toml_roundtrip() {
    let dir = TempDir::new("toml-roundtrip");
    let path = dir.join("sample.toml");
    write_toml(&Sample { n: 7 }, &path).expect("write");
    let loaded = read_toml::<Sample>(&path, |_| {}).expect("read");
    assert_eq!(loaded, Sample { n: 7 });
}

/// 壊れた TOML は退避し、書き戻し指定なら既定値を本ファイルへ書くこと
#[test]
fn recover_corrupt_rewrites_default_when_asked() {
    let dir = TempDir::new("toml-rewrite");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = [[[[").expect("write");
    let loaded = load_recovering(
        &path,
        |path| read_toml::<Sample>(path, |_| {}),
        |path, error| recover_corrupt(path, error, TomlKind::CONFIG, Some(write_toml)),
    );
    assert!(loaded.persistable);
    assert_eq!(loaded.value, Sample::default());
    assert!(loaded.warning.is_some());
    let bak = sibling_backup_path(&path);
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "n = [[[[");
    let rewritten = read_toml::<Sample>(&path, |_| {}).expect("rewritten");
    assert_eq!(rewritten, Sample::default());
}

/// 書き戻し無しなら本ファイルを残したまま空で起動すること
#[test]
fn recover_corrupt_leaves_file_when_not_rewriting() {
    let dir = TempDir::new("toml-leave");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = [[[[not-toml").expect("write");
    let loaded = load_recovering(
        &path,
        |path| read_toml::<Sample>(path, |_| {}),
        |path, error| recover_corrupt::<Sample>(path, error, TomlKind::GLOSSARY, None),
    );
    assert!(loaded.persistable);
    assert_eq!(loaded.value, Sample::default());
    assert_eq!(
        fs::read_to_string(&path).expect("original"),
        "n = [[[[not-toml"
    );
    // 書き戻さなくても元の内容は退避しておく
    let bak = sibling_backup_path(&path);
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "n = [[[[not-toml");
    assert!(loaded.warning.is_some());
}

/// 読み込みの I/O エラーは退避も書き戻しもせず、保存不可にすること
#[test]
fn recover_corrupt_io_error_keeps_file_and_disables_saving() {
    let dir = TempDir::new("toml-io");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = 3").expect("write");
    let error = Error::Io(std::io::Error::from_raw_os_error(32));
    let loaded = recover_corrupt::<Sample>(&path, &error, TomlKind::CONFIG, Some(write_toml));
    assert!(!loaded.persistable);
    assert_eq!(loaded.value, Sample::default());
    assert!(loaded.warning.is_some());
    assert_eq!(fs::read_to_string(&path).expect("original"), "n = 3");
    assert!(!sibling_backup_path(&path).exists());
}

/// 開けないファイルは保存不可で起動し、既存の `.bak` を上書きしないこと
#[test]
fn load_recovering_unreadable_file_keeps_existing_backup() {
    let dir = TempDir::new("toml-unreadable");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = 3").expect("write");
    let bak = sibling_backup_path(&path);
    fs::write(&bak, "n = 1").expect("bak");
    let loaded = load_recovering(
        &path,
        |_| Err::<Sample, _>(std::io::Error::from_raw_os_error(32).into()),
        |path, error| recover_corrupt(path, error, TomlKind::GLOSSARY, None),
    );
    assert!(!loaded.persistable);
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "n = 1");
    assert_eq!(fs::read_to_string(&path).expect("original"), "n = 3");
}

/// 退避先に別の内容があれば上書きせず、世代を足して退避すること
#[test]
fn recover_corrupt_keeps_existing_backup_and_adds_generation() {
    let dir = TempDir::new("toml-generation");
    let path = dir.join("sample.toml");
    let bak = sibling_backup_path(&path);
    fs::write(&bak, "n = [[[[first").expect("bak");
    fs::write(&path, "n = [[[[second").expect("write");
    let loaded = load_recovering(
        &path,
        |path| read_toml::<Sample>(path, |_| {}),
        |path, error| recover_corrupt::<Sample>(path, error, TomlKind::GLOSSARY, None),
    );
    assert!(loaded.persistable);
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "n = [[[[first");
    let second = dir.join("sample.toml.bak.1");
    assert_eq!(
        fs::read_to_string(&second).expect("bak.1"),
        "n = [[[[second"
    );
}

/// 同じ内容の退避が既にあれば、世代を増やさないこと
#[test]
fn recover_corrupt_reuses_identical_backup() {
    let dir = TempDir::new("toml-identical");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = [[[[same").expect("write");
    for _ in 0..3 {
        let loaded = load_recovering(
            &path,
            |path| read_toml::<Sample>(path, |_| {}),
            |path, error| recover_corrupt::<Sample>(path, error, TomlKind::GLOSSARY, None),
        );
        assert!(loaded.persistable);
    }
    assert!(sibling_backup_path(&path).is_file());
    assert!(!dir.join("sample.toml.bak.1").exists());
}

/// 世代の空きが無いときは退避に失敗し、保存不可にすること
#[test]
fn recover_corrupt_without_free_generation_disables_saving() {
    let dir = TempDir::new("toml-full");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = [[[[latest").expect("write");
    for generation in 0..=MAX_BACKUP_GENERATIONS {
        fs::write(
            backup_generation_path(&path, generation),
            format!("old-{generation}"),
        )
        .expect("bak");
    }
    let loaded = load_recovering(
        &path,
        |path| read_toml::<Sample>(path, |_| {}),
        |path, error| recover_corrupt::<Sample>(path, error, TomlKind::GLOSSARY, None),
    );
    assert!(!loaded.persistable);
    assert_eq!(
        fs::read_to_string(&path).expect("original"),
        "n = [[[[latest"
    );
}

/// 暗号化を指定した退避は、平文の内容を暗号化して残し、暗号化済みの内容はそのまま残すこと
#[test]
fn recover_corrupt_seals_plaintext_backup_only_when_asked() {
    let dir = TempDir::new("toml-seal-backup");
    let plain_path = dir.join("plain.toml");
    fs::write(&plain_path, "secret = [[[[").expect("write");
    let backup = backup_corrupt(&plain_path, true).expect("backup");
    let bytes = fs::read(&backup).expect("bak");
    assert!(bytes.starts_with(SEALED_MAGIC));
    assert!(!String::from_utf8_lossy(&bytes).contains("secret"));
    let body = bytes.strip_prefix(SEALED_MAGIC).expect("magic");
    assert_eq!(
        dpapi::unprotect(body).expect("unprotect").as_slice(),
        b"secret = [[[["
    );
    // 同じ内容は暗号文が違っても同じ退避とみなす
    assert_eq!(backup_corrupt(&plain_path, true).expect("again"), backup);
    assert!(!backup_generation_path(&plain_path, 1).exists());

    let sealed_path = dir.join("sealed.toml");
    let sealed = seal_bytes(b"x = 1").expect("seal");
    fs::write(&sealed_path, &sealed).expect("write");
    let backup = backup_corrupt(&sealed_path, true).expect("backup");
    assert_eq!(fs::read(&backup).expect("bak"), sealed);
}

/// 読めない項目だけを既定へ戻し、ほかの項目は残すこと
#[test]
fn lenient_reader_resets_only_invalid_fields() {
    #[derive(Debug, Default, PartialEq, Eq, Deserialize)]
    struct Inner {
        #[serde(default)]
        a: u8,
        #[serde(default)]
        b: u8,
    }
    #[derive(Debug, Default, PartialEq, Eq, Deserialize)]
    struct Outer {
        #[serde(default)]
        x: i32,
        #[serde(default)]
        y: i32,
        #[serde(default)]
        inner: Inner,
    }
    let dir = TempDir::new("toml-lenient");
    let path = dir.join("sample.toml");
    fs::write(&path, "x = 5\ny = \"oops\"\n[inner]\na = 300\nb = 7\n").expect("write");
    let loaded = read_toml_lenient::<Outer>(&path, |_| {}).expect("read");
    assert_eq!(
        loaded,
        Outer {
            x: 5,
            y: 0,
            inner: Inner { a: 0, b: 7 },
        }
    );
}

/// 必須項目を持つ表は、一部が不正なら表ごと既定へ戻すこと
#[test]
fn lenient_reader_resets_whole_table_with_required_fields() {
    #[derive(Debug, Default, PartialEq, Eq, Deserialize)]
    struct Pair {
        p: i32,
        q: i32,
    }
    #[derive(Debug, Default, PartialEq, Eq, Deserialize)]
    struct Outer {
        #[serde(default)]
        n: i32,
        #[serde(default)]
        pair: Option<Pair>,
    }
    let dir = TempDir::new("toml-lenient-required");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = 2\n[pair]\np = \"x\"\nq = 1\n").expect("write");
    let loaded = read_toml_lenient::<Outer>(&path, |_| {}).expect("read");
    assert_eq!(loaded, Outer { n: 2, pair: None });
}

/// TOML として壊れた内容は項目単位で救わず、解析エラーにすること
#[test]
fn lenient_reader_rejects_broken_syntax() {
    let dir = TempDir::new("toml-lenient-syntax");
    let path = dir.join("sample.toml");
    fs::write(&path, "n = [[[[").expect("write");
    let error = read_toml_lenient::<Sample>(&path, |_| {}).expect_err("syntax");
    assert!(matches!(error, Error::Config(ConfigError::Parse(_))));
}

/// 項目を外しても読めない内容 (必須項目の欠落) は解析エラーにすること
#[test]
fn lenient_reader_rejects_missing_required_field() {
    #[derive(Debug, Default, Deserialize)]
    struct Needs {
        _n: i32,
    }
    let dir = TempDir::new("toml-lenient-missing");
    let path = dir.join("sample.toml");
    fs::write(&path, "_n = \"x\"\n").expect("write");
    let error = read_toml_lenient::<Needs>(&path, |_| {}).expect_err("missing");
    assert!(matches!(error, Error::Config(ConfigError::Parse(_))));
}

/// UTF-8 でない内容は解析エラーとして退避されること
#[test]
fn read_toml_invalid_utf8_is_parse_error() {
    let dir = TempDir::new("toml-utf8");
    let path = dir.join("sample.toml");
    fs::write(&path, [0xff, 0xfe, b'n']).expect("write");
    let error = read_toml::<Sample>(&path, |_| {}).expect_err("invalid utf-8");
    assert!(matches!(error, Error::Config(ConfigError::Parse(_))));
}

/// 退避先は本ファイル名に `.bak` を足すこと
#[test]
fn sibling_backup_path_appends_bak() {
    let path = PathBuf::from(r"C:\data\config.toml");
    assert_eq!(
        sibling_backup_path(&path),
        PathBuf::from(r"C:\data\config.toml.bak")
    );
}
