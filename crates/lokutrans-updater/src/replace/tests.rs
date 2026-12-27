//! `replace` のテスト

use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering};

use super::payload::{
    PORTABLE_BACKUP_DIR_NAME, PORTABLE_CREATED_LIST_FILE_NAME, PORTABLE_DISCARDED_BACKUP_DIR_NAME,
    PORTABLE_MANIFEST_FILE_NAME, parse_manifest_entry,
};
use super::*;
use crate::paths::PORTABLE_DATA_DIR_NAME;
use crate::test_support::TempDir;

/// 更新作業フォルダと一時フォルダに使う一意な名前を返す
///
/// 並列テストは同じ時刻を取得し得るため、プロセス内の連番で区別する
/// 時刻は、中断した過去の実行が残したフォルダを避けるために付ける
fn unique_name(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    format!("{prefix}-{}-{seq}-{nanos}", std::process::id())
}

/// スコープを抜けると指定したディレクトリを消すガード
///
/// 更新作業フォルダ配下を使うテストは `TempDir` を使えないため、これで片付ける
struct RemoveOnDrop(Vec<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        for dir in &self.0 {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// 正規の展開元と差し替え先を作る
///
/// 戻り値の先頭は片付け用のガード。束縛して保持する
fn prepare_valid_replace_layout() -> (RemoveOnDrop, PathBuf, PathBuf, PathBuf, PathBuf) {
    let work_root = update_work_root();
    let work_dir = work_root.join(unique_name("replace-work"));
    let source = work_dir.join("extracted");
    let install = std::env::temp_dir().join(unique_name("replace-install"));
    let _ = fs::remove_dir_all(&work_dir);
    let _ = fs::remove_dir_all(&install);
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&install).expect("install");
    fs::write(source.join("lokutrans.exe"), b"new").expect("source exe");
    fs::write(install.join("lokutrans.exe"), b"old").expect("install exe");
    fs::write(install.join(PORTABLE_MARKER_FILE), b"").expect("portable marker");
    let guard = RemoveOnDrop(vec![work_dir.clone(), install.clone()]);
    (guard, work_root, work_dir, source, install)
}

/// `data` を残したまま配布ファイルを上書きコピーできるようにすること
#[test]
fn copy_portable_payload_skips_data_and_overwrites_files() {
    let root_guard = TempDir::new("replace-copy");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(source.join("nested")).expect("source nested");
    fs::create_dir_all(source.join(PORTABLE_DATA_DIR_NAME)).expect("source data");
    fs::create_dir_all(dest.join(PORTABLE_DATA_DIR_NAME)).expect("dest data");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(source.join("PORTABLE.txt"), b"new").expect("source readme");
    fs::write(source.join("nested").join("a.txt"), b"nested-new").expect("nested");
    fs::write(
        source
            .join(PORTABLE_DATA_DIR_NAME)
            .join("should-not-copy.toml"),
        b"nope",
    )
    .expect("source data file");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(
        dest.join(PORTABLE_DATA_DIR_NAME).join("config.toml"),
        b"keep-me",
    )
    .expect("dest config");

    copy_portable_payload(&source, &dest).expect("copy");

    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert_eq!(fs::read(dest.join("PORTABLE.txt")).unwrap(), b"new");
    assert_eq!(
        fs::read(dest.join("nested").join("a.txt")).unwrap(),
        b"nested-new"
    );
    assert_eq!(
        fs::read_to_string(dest.join(PORTABLE_DATA_DIR_NAME).join("config.toml")).unwrap(),
        "keep-me"
    );
    assert!(
        !dest
            .join(PORTABLE_DATA_DIR_NAME)
            .join("should-not-copy.toml")
            .exists()
    );
}

/// 前回の更新で入れた旧ファイルだけを消し、利用者のファイルと `data` は残すこと
#[test]
fn copy_portable_payload_removes_only_recorded_stale_files() {
    let root_guard = TempDir::new("replace-stale");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(source.join("docs")).expect("source docs");
    fs::create_dir_all(dest.join("docs").join("old")).expect("dest docs");
    fs::create_dir_all(dest.join(PORTABLE_DATA_DIR_NAME)).expect("dest data");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(source.join("docs").join("new.html"), b"new").expect("source doc");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("docs").join("old.html"), b"old").expect("stale doc");
    fs::write(dest.join("docs").join("old").join("a.html"), b"old").expect("stale nested");
    fs::write(dest.join("docs").join("mine.txt"), b"user").expect("user doc");
    fs::write(dest.join("notes.txt"), b"user").expect("user note");
    fs::write(
        dest.join(PORTABLE_DATA_DIR_NAME).join("config.toml"),
        b"keep-me",
    )
    .expect("dest config");
    fs::write(
        dest.join(PORTABLE_MANIFEST_FILE_NAME),
        "lokutrans.exe\ndocs/old.html\ndocs/old/a.html\ndocs/already-gone.html\n",
    )
    .expect("manifest");

    copy_portable_payload(&source, &dest).expect("copy");

    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert_eq!(
        fs::read(dest.join("docs").join("new.html")).unwrap(),
        b"new"
    );
    // 記録にある旧ファイルと、空になったフォルダは消える
    assert!(!dest.join("docs").join("old.html").exists());
    assert!(!dest.join("docs").join("old").exists());
    // 記録にない利用者のファイルは残る
    assert_eq!(
        fs::read(dest.join("docs").join("mine.txt")).unwrap(),
        b"user"
    );
    assert_eq!(fs::read(dest.join("notes.txt")).unwrap(), b"user");
    // 退避フォルダは改名後の名前でも残さない
    assert!(!dest.join(PORTABLE_BACKUP_DIR_NAME).exists());
    assert!(!dest.join(PORTABLE_DISCARDED_BACKUP_DIR_NAME).exists());
    assert_eq!(
        fs::read(dest.join(PORTABLE_DATA_DIR_NAME).join("config.toml")).unwrap(),
        b"keep-me"
    );
    // 記録は今回入れたファイルだけになる
    let manifest = fs::read_to_string(dest.join(PORTABLE_MANIFEST_FILE_NAME)).unwrap();
    let mut lines: Vec<&str> = manifest.lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, ["docs/new.html", "lokutrans.exe"]);
}

/// 更新の記録が無いときは、配布物に無いファイルを消さず、記録を作ること
#[test]
fn copy_portable_payload_keeps_unrecorded_files_without_manifest() {
    let root_guard = TempDir::new("replace-no-manifest");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("notes.txt"), b"user").expect("user note");

    copy_portable_payload(&source, &dest).expect("copy");

    assert_eq!(fs::read(dest.join("notes.txt")).unwrap(), b"user");
    assert_eq!(
        fs::read_to_string(dest.join(PORTABLE_MANIFEST_FILE_NAME)).unwrap(),
        "lokutrans.exe\n"
    );
}

/// 削除できなかった旧ファイルは次回も削除対象として記録に残すこと
#[test]
fn copy_portable_payload_records_locked_stale_file() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-record-locked");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("stale.txt"), b"old").expect("stale");
    fs::write(dest.join(PORTABLE_MANIFEST_FILE_NAME), "stale.txt\n").expect("manifest");

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dest.join("stale.txt"))
        .expect("lock stale");
    let result = copy_portable_payload(&source, &dest);
    drop(lock);

    result.expect("copy");
    let manifest = fs::read_to_string(dest.join(PORTABLE_MANIFEST_FILE_NAME)).unwrap();
    assert_eq!(manifest, "lokutrans.exe\nstale.txt\n");
}

/// 前回の巻き戻し失敗で残った退避を、捨てずに差し替え先へ戻すこと
///
/// 差し替え先に同名のファイルがあれば、そちらを残す
#[test]
fn copy_portable_payload_restores_leftover_backup() {
    let root_guard = TempDir::new("replace-leftover");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(backup.join("docs")).expect("backup");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(backup.join("docs").join("lost.html"), b"lost").expect("lost");
    fs::write(backup.join("current.txt"), b"backup").expect("backup current");
    fs::write(dest.join("current.txt"), b"current").expect("dest current");

    copy_portable_payload(&source, &dest).expect("copy");

    assert_eq!(
        fs::read(dest.join("docs").join("lost.html")).unwrap(),
        b"lost"
    );
    assert_eq!(fs::read(dest.join("current.txt")).unwrap(), b"current");
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert!(!backup.exists());
}

/// 前回の退避を戻せないときは、退避を残して更新しないこと
#[test]
fn copy_portable_payload_keeps_unrestorable_leftover_backup() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-leftover-locked");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&backup).expect("backup");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(backup.join("lost.txt"), b"lost").expect("lost");

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(backup.join("lost.txt"))
        .expect("lock backup");
    let err = copy_portable_payload(&source, &dest).expect_err("restore fails");
    drop(lock);

    assert!(matches!(err, UpdateError::RollbackFailed { .. }), "{err}");
    assert_eq!(fs::read(backup.join("lost.txt")).unwrap(), b"lost");
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"old-exe");
}

/// 実行ファイルの退避が無い中断は、退避で上書きして旧版へ戻すこと
///
/// 新ファイルと旧 exe が混在した状態を残さない
#[test]
fn interrupted_update_without_exe_backup_rolls_back_to_old() {
    let root_guard = TempDir::new("replace-interrupted-old");
    let dest = root_guard.path().join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&backup).expect("backup");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("lib.dll"), b"new-lib").expect("dest lib");
    fs::write(backup.join("lib.dll"), b"old-lib").expect("backup lib");

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_some());
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"old-lib");
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"old-exe");
    assert!(!backup.exists());
}

/// 実行ファイルの退避がある中断は、差し替え完了とみなして新版のまま退避を捨てること
#[test]
fn interrupted_update_with_exe_backup_keeps_new_version() {
    let root_guard = TempDir::new("replace-interrupted-new");
    let dest = root_guard.path().join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&backup).expect("backup");
    fs::write(dest.join("lokutrans.exe"), b"new-exe").expect("dest exe");
    fs::write(dest.join("lib.dll"), b"new-lib").expect("dest lib");
    fs::write(backup.join("lokutrans.exe"), b"old-exe").expect("backup exe");
    fs::write(backup.join("lib.dll"), b"old-lib").expect("backup lib");

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_none());
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"new-lib");
    assert!(!backup.exists());
}

/// 実行ファイルの退避と配置の間で止まった中断は、退避から旧 exe を戻すこと
///
/// 差し替え先に実行ファイルが無いまま新版を採用すると、起動できなくなる
#[test]
fn interrupted_update_between_exe_backup_and_placement_restores_old_exe() {
    let root_guard = TempDir::new("replace-interrupted-gap");
    let dest = root_guard.path().join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(backup.join(".update-staging")).expect("backup");
    fs::write(dest.join("lib.dll"), b"new-lib").expect("dest lib");
    fs::write(backup.join("lokutrans.exe"), b"old-exe").expect("backup exe");
    fs::write(backup.join("lib.dll"), b"old-lib").expect("backup lib");
    fs::write(
        backup.join(".update-staging").join("lokutrans.exe"),
        b"new-exe",
    )
    .expect("staged");

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_some());
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"old-exe");
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"old-lib");
    assert!(!backup.exists());
}

/// 実行ファイルの差し替え前に止まった更新は、新たに置いたファイルも消して旧版へ戻すこと
///
/// 旧 `lokutrans.exe` を排他で開いて差し替えを失敗させ、巻き戻さずに終える (強制終了と同じ状態)
#[test]
fn interrupted_update_removes_created_files() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-interrupted-created");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(source.join("docs").join("new")).expect("source docs");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(source.join("a.txt"), b"new-a").expect("source a");
    fs::write(source.join("docs").join("new").join("page.html"), b"new").expect("source doc");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("a.txt"), b"old-a").expect("dest a");
    fs::write(dest.join("stale.txt"), b"old").expect("stale");
    fs::write(dest.join(PORTABLE_MANIFEST_FILE_NAME), "stale.txt\n").expect("manifest");

    let source_files = collect_payload_files(&source, &UpdateError::SourceRead).expect("list");
    let mut swap = PayloadSwap::new(&source, &dest);
    let installed_files = swap.read_manifest();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dest.join("lokutrans.exe"))
        .expect("lock exe");
    apply_payload(&mut swap, &source_files, &installed_files).expect_err("exe locked");
    drop(lock);
    // 実行ファイル以外の差し替えと旧ファイルの削除までは済んでいる
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"new-a");
    assert!(!dest.join("stale.txt").exists());

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_some());
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"old-exe");
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"old-a");
    assert_eq!(fs::read(dest.join("stale.txt")).unwrap(), b"old");
    // 新たに置いたファイルと、そのために作ったフォルダは消える
    assert!(!dest.join("docs").exists());
    assert!(!dest.join(PORTABLE_BACKUP_DIR_NAME).exists());
    assert_eq!(
        fs::read_to_string(dest.join(PORTABLE_MANIFEST_FILE_NAME)).unwrap(),
        "stale.txt\n"
    );
}

/// 中断から戻すときに消せなかった新しいファイルは、更新の記録に加えること
///
/// 以後の更新で削除対象にし、残り続けないようにする
#[test]
fn interrupted_update_records_locked_created_file() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-interrupted-created-locked");
    let dest = root_guard.path().join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&backup).expect("backup");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("lib.dll"), b"new-lib").expect("dest lib");
    fs::write(dest.join("new.dll"), b"new").expect("dest new");
    fs::write(dest.join(PORTABLE_MANIFEST_FILE_NAME), "lib.dll\n").expect("manifest");
    fs::write(backup.join("lib.dll"), b"old-lib").expect("backup lib");
    fs::write(backup.join(PORTABLE_CREATED_LIST_FILE_NAME), "new.dll\n").expect("created");

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dest.join("new.dll"))
        .expect("lock new");
    let message = recover_interrupted_update_at(&dest);
    drop(lock);

    assert!(message.is_some());
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"old-lib");
    assert!(dest.join("new.dll").exists());
    assert_eq!(
        fs::read_to_string(dest.join(PORTABLE_MANIFEST_FILE_NAME)).unwrap(),
        "lib.dll\nnew.dll\n"
    );
    assert!(!backup.exists());
}

/// 捨てる途中で止まった退避は、実行ファイルが欠けていても旧版へ戻さずに消すこと
#[test]
fn interrupted_update_removes_partially_discarded_backup() {
    let root_guard = TempDir::new("replace-interrupted-discarded");
    let dest = root_guard.path().join("dest");
    let discarded = dest.join(PORTABLE_DISCARDED_BACKUP_DIR_NAME);
    fs::create_dir_all(&discarded).expect("discarded");
    fs::write(dest.join("lokutrans.exe"), b"new-exe").expect("dest exe");
    fs::write(dest.join("lib.dll"), b"new-lib").expect("dest lib");
    // 名前順で先に消える `lokutrans.exe` が無く、DLL だけが残った状態
    fs::write(discarded.join("lib.dll"), b"old-lib").expect("discarded lib");

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_none());
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"new-lib");
    assert!(!discarded.exists());
}

/// 退避を改名できないときは消さずに残し、次回の起動時に新版のまま捨てること
///
/// 退避内のファイルを排他で開いて改名を失敗させる
#[test]
fn finish_keeps_backup_when_rename_fails() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-discard-locked");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    let backup = dest.join(PORTABLE_BACKUP_DIR_NAME);
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(source.join("lib.dll"), b"new-lib").expect("source lib");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("lib.dll"), b"old-lib").expect("dest lib");

    let source_files = collect_payload_files(&source, &UpdateError::SourceRead).expect("list");
    let mut swap = PayloadSwap::new(&source, &dest);
    apply_payload(&mut swap, &source_files, &[]).expect("apply");
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(backup.join("lib.dll"))
        .expect("lock backup");
    swap.finish(&source_files);
    drop(lock);

    // 退避は欠けないまま残る
    assert_eq!(fs::read(backup.join("lokutrans.exe")).unwrap(), b"old-exe");
    assert_eq!(fs::read(backup.join("lib.dll")).unwrap(), b"old-lib");
    assert!(!dest.join(PORTABLE_DISCARDED_BACKUP_DIR_NAME).exists());

    let message = recover_interrupted_update_at(&dest);

    assert!(message.is_none());
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert_eq!(fs::read(dest.join("lib.dll")).unwrap(), b"new-lib");
    assert!(!backup.exists());
}

/// 退避が無ければ何もしないこと
#[test]
fn interrupted_update_without_backup_does_nothing() {
    let root_guard = TempDir::new("replace-interrupted-none");
    let dest = root_guard.path().join("dest");
    fs::create_dir_all(&dest).expect("dest");

    assert!(recover_interrupted_update_at(&dest).is_none());
}

/// 更新の記録の行から、安全な相対パスだけを取り出すこと
#[test]
fn parse_manifest_entry_accepts_only_safe_relative_paths() {
    assert_eq!(
        parse_manifest_entry("docs/en/a.html"),
        Some(PathBuf::from("docs").join("en").join("a.html"))
    );
    for bad in [
        "",
        "../x",
        "docs/../x",
        "/abs",
        "docs//x",
        r"docs\x",
        "C:/x",
        "data/config.toml",
        ".update-backup/a",
        ".update-backup.done/a",
        ".update-manifest",
        ".update-created",
        ".update-created.123-0.tmp",
    ] {
        assert_eq!(parse_manifest_entry(bad), None, "{bad}");
    }
}

/// 実行ファイルの差し替えに失敗したとき、更新前の状態へ巻き戻すこと
///
/// 旧 `lokutrans.exe` を排他で開いて退避 (リネーム) を失敗させる
#[test]
fn copy_portable_payload_rolls_back_on_failure() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-rollback");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(source.join("docs")).expect("source docs");
    fs::create_dir_all(dest.join("docs")).expect("dest docs");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(source.join("a.txt"), b"new-a").expect("source a");
    fs::write(source.join("docs").join("new.html"), b"new").expect("source doc");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("a.txt"), b"old-a").expect("dest a");
    fs::write(dest.join("docs").join("old.html"), b"old").expect("stale doc");
    fs::write(dest.join(PORTABLE_MANIFEST_FILE_NAME), "docs/old.html\n").expect("manifest");

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dest.join("lokutrans.exe"))
        .expect("lock exe");
    let err = copy_portable_payload(&source, &dest).expect_err("exe locked");
    drop(lock);

    assert!(matches!(err, UpdateError::FileCopy { .. }), "{err}");
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"old-exe");
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"old-a");
    assert_eq!(
        fs::read(dest.join("docs").join("old.html")).unwrap(),
        b"old"
    );
    assert!(!dest.join("docs").join("new.html").exists());
    assert!(!dest.join(PORTABLE_BACKUP_DIR_NAME).exists());
}

/// 旧ファイルを削除できなくても更新自体は成功させること
#[test]
fn copy_portable_payload_tolerates_locked_stale_file() {
    use std::os::windows::fs::OpenOptionsExt;

    let root_guard = TempDir::new("replace-locked-stale");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new-exe").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old-exe").expect("dest exe");
    fs::write(dest.join("stale.txt"), b"old").expect("stale");
    fs::write(dest.join(PORTABLE_MANIFEST_FILE_NAME), "stale.txt\n").expect("manifest");

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dest.join("stale.txt"))
        .expect("lock stale");
    let result = copy_portable_payload(&source, &dest);
    drop(lock);

    result.expect("copy");
    assert_eq!(fs::read(dest.join("lokutrans.exe")).unwrap(), b"new-exe");
    assert!(dest.join("stale.txt").exists());
}

/// 差し替え先が無いときはコピーしないようにすること
#[test]
fn copy_portable_payload_rejects_missing_dest() {
    let root_guard = TempDir::new("replace-nodest");
    let root = root_guard.path().to_path_buf();
    let source = root.join("source");
    fs::create_dir_all(&source).expect("source");
    fs::write(source.join("lokutrans.exe"), b"x").expect("exe");
    let dest = root.join("missing");

    let err = copy_portable_payload(&source, &dest).expect_err("dest missing");
    assert_eq!(err, UpdateError::DestPrepare);
}

/// 正規の展開元とポータブル差し替え先を受け入れるようにすること
#[test]
fn validate_portable_accepts_portable_layout() {
    let (_layout, _work_root, _work_dir, source, install) = prepare_valid_replace_layout();
    validate_portable(&source, &install).expect("valid layout");
}

/// 同一ディレクトリへの差し替えを拒否すること
#[test]
fn validate_portable_rejects_same_path() {
    let (_layout, _work_root, _work_dir, source, _install) = prepare_valid_replace_layout();
    let err = validate_portable(&source, &source).expect_err("same");
    assert_eq!(err, UpdateError::SameReplaceDirs);
}

/// 差し替え先に `portable` マーカーが無いと拒否すること
#[test]
fn validate_portable_rejects_install_without_marker() {
    let (_layout, _work_root, _work_dir, source, install) = prepare_valid_replace_layout();
    fs::remove_file(install.join(PORTABLE_MARKER_FILE)).expect("remove marker");
    let err = validate_portable(&source, &install).expect_err("no marker");
    assert_eq!(err, UpdateError::InstallDirInvalid);
}

/// 差し替え先が更新作業フォルダ配下だと拒否すること
#[test]
fn validate_portable_rejects_install_under_work_root() {
    let (_layout, _work_root, work_dir, source, _install) = prepare_valid_replace_layout();
    let nested_install = work_dir.join("fake-install");
    fs::create_dir_all(&nested_install).expect("nested install");
    fs::write(nested_install.join("lokutrans.exe"), b"old").expect("exe");
    fs::write(nested_install.join(PORTABLE_MARKER_FILE), b"").expect("marker");
    let err = validate_portable(&source, &nested_install).expect_err("install in work");
    assert_eq!(err, UpdateError::InstallDirInvalid);
}

/// 展開元が更新作業フォルダの外だと拒否すること
#[test]
fn validate_portable_rejects_source_outside_work_root() {
    let (_layout, _work_root, _work_dir, _source, install) = prepare_valid_replace_layout();
    let outside_guard = TempDir::new("replace-outside-src");
    let outside = outside_guard.path().to_path_buf();
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("lokutrans.exe"), b"new").expect("exe");
    let err = validate_portable(&outside, &install).expect_err("outside source");
    assert_eq!(err, UpdateError::SourceDirInvalid);
}

/// `lokutrans-update` と接頭辞が同じ別フォルダを子孫とみなさないようにすること
#[test]
fn is_path_under_does_not_match_name_prefix() {
    let ancestor = Path::new(r"C:\Temp\lokutrans-update");
    let sibling = Path::new(r"C:\Temp\lokutrans-update-evil\extracted");
    assert!(!is_path_under(sibling, ancestor));
    assert!(!is_strict_descendant(sibling, ancestor));
    assert!(is_strict_descendant(
        Path::new(r"C:\Temp\lokutrans-update\1.0.0"),
        ancestor
    ));
}

/// 空白を含むフォルダを `cmd.exe` 経由で削除できること
#[test]
fn dir_delete_command_removes_dir_with_spaces() {
    let dir = std::env::temp_dir().join(unique_name("lokutrans cleanup dir"));
    fs::create_dir_all(dir.join("sub")).expect("create dir");
    fs::write(dir.join("sub").join("file.txt"), b"x").expect("write file");
    let dir_str = path_for_cmd_rmdir(&dir).expect("cmd path");
    let cmd = system32_exe("cmd.exe").expect("cmd path");
    let ping = system32_exe("PING.EXE").expect("ping path");
    let ping_str = ping.to_str().expect("ping str");

    // 待機を最短にして同期実行し、フォルダが消えたことを見る
    let status = dir_delete_command(&cmd, ping_str, &dir_str, 1)
        .status()
        .expect("run cmd");
    let remained = dir.exists();
    let _ = fs::remove_dir_all(&dir);
    assert!(status.success(), "{status}");
    assert!(!remained, "{}", dir.display());
}

/// `rmdir` 用パスから拡張プレフィックスを外せるようにすること
#[test]
fn path_for_cmd_rmdir_strips_extended_prefix() {
    let (_layout, _work_root, work_dir, _source, _install) = prepare_valid_replace_layout();
    let cmd_path = path_for_cmd_rmdir(&work_dir).expect("cmd path");
    assert!(!cmd_path.starts_with(r"\\?\"), "{cmd_path}");
    assert!(!cmd_path.contains('"'));
}

/// 展開元が無いときは差し替えずに拒否すること
#[test]
fn copy_portable_payload_rejects_missing_source() {
    let root = TempDir::new("replace-nosource");
    let dest = root.join("dest");
    fs::create_dir_all(&dest).expect("dest");

    let err = copy_portable_payload(&root.join("missing"), &dest).expect_err("no source");
    assert_eq!(err, UpdateError::SourceMissing);
}

/// 展開元・差し替え先が存在しなければ種類ごとに拒否すること
#[test]
fn validate_portable_rejects_missing_dirs() {
    let (_layout, _work_root, work_dir, source, install) = prepare_valid_replace_layout();

    // 展開元が無い
    let err = validate_portable(&work_dir.join("missing"), &install).expect_err("missing source");
    assert_eq!(err, UpdateError::SourceDirInvalid);

    // 差し替え先が無い
    let err = validate_portable(&source, &install.join("missing")).expect_err("missing install");
    assert_eq!(err, UpdateError::InstallDirInvalid);
}

/// 展開元に実行ファイルが無ければ差し替えを拒否すること
#[test]
fn validate_portable_rejects_source_without_exe() {
    let (_layout, _work_root, _work_dir, source, install) = prepare_valid_replace_layout();
    fs::remove_file(source.join("lokutrans.exe")).expect("remove exe");

    let err = validate_portable(&source, &install).expect_err("no exe");
    assert_eq!(err, UpdateError::HelperExeMissing);
}

/// 差し替え先に実行ファイルが無ければポータブルフォルダとみなさないこと
#[test]
fn validate_portable_rejects_install_without_exe() {
    let (_layout, _work_root, _work_dir, source, install) = prepare_valid_replace_layout();
    fs::remove_file(install.join("lokutrans.exe")).expect("remove exe");

    let err = validate_portable(&source, &install).expect_err("no exe");
    assert_eq!(err, UpdateError::InstallDirInvalid);
}

/// 共有を許さずに開き、移動も削除もできない状態にする
fn open_exclusive(path: &Path) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .expect("open exclusive")
}

/// 差し替え先のファイルが一瞬開かれているだけなら、閉じられたあとで差し替えること
#[test]
fn copy_portable_payload_retries_while_file_is_briefly_locked() {
    let root = TempDir::new("replace-retry");
    let source = root.path().join("source");
    let dest = root.path().join("dest");
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old").expect("dest exe");
    let lock = open_exclusive(&dest.join("lokutrans.exe"));
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        drop(lock);
    });

    copy_portable_payload(&source, &dest).expect("copy after release");
    release.join().expect("join");

    assert_eq!(fs::read(dest.join("lokutrans.exe")).expect("read"), b"new");
}

/// 差し替え先のファイルが開かれたままなら、更新前の状態を残して失敗すること
#[test]
fn copy_portable_payload_gives_up_while_file_stays_locked() {
    let root = TempDir::new("replace-locked");
    let source = root.path().join("source");
    let dest = root.path().join("dest");
    fs::create_dir_all(&source).expect("source");
    fs::create_dir_all(&dest).expect("dest");
    fs::write(source.join("lokutrans.exe"), b"new").expect("source exe");
    fs::write(dest.join("lokutrans.exe"), b"old").expect("dest exe");
    let lock = open_exclusive(&dest.join("lokutrans.exe"));

    let result = copy_portable_payload(&source, &dest);
    drop(lock);

    assert!(
        matches!(result, Err(UpdateError::FileCopy { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(dest.join("lokutrans.exe")).expect("read"), b"old");
    assert!(!dest.join(PORTABLE_BACKUP_DIR_NAME).exists());
}
