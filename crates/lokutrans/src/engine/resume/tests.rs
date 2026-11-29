//! `resume` のテスト

use super::*;
use crate::glossary::GlossaryScope;
use crate::test_support::TempDir;

/// テスト用の入力ファイルと途中経過のフォルダ
fn setup(name: &str) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let input = temp.join("input.txt");
    fs::write(&input, "Hello.\n\nWorld.\n").expect("write input");
    let dir = temp.join("resume");
    (temp, input, dir)
}

/// 既定の条件
fn conditions(glossary: &Glossary) -> ResumeConditions<'_> {
    ResumeConditions {
        mode: DirectionMode::Auto,
        glossary,
        beam_size: 4,
        family: ModelFamily::FuguMt,
    }
}

/// 入力ファイルを読み、途中経過を開く
fn open(
    dir: &Path,
    input: &Path,
    conditions: ResumeConditions<'_>,
    policy: ResumePolicy,
) -> Result<(ResumeStore, ResumeStart), Error> {
    let source = SourceFile::read(input).expect("read input");
    ResumeStore::open(dir, &source, conditions, policy)
}

/// 訳を 1 つ覚えて書き出した途中経過を作る
fn saved_store(dir: &Path, input: &Path, glossary: &Glossary) {
    let (store, start) = open(dir, input, conditions(glossary), ResumePolicy::Fresh).expect("open");
    assert_eq!(start, ResumeStart::Fresh);
    store.record(
        TranslationDirection::EnJa,
        &["Hello."],
        &["こんにちは。".to_owned()],
    );
    store.save();
}

/// 書き出した訳を、同じ条件の再開で引けること
#[test]
fn resume_reads_saved_entries() {
    let (_temp, input, dir) = setup("resume-read");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    assert!(has_checkpoint(&dir, &input));

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Resumed(1));
    assert_eq!(
        store.lookup(TranslationDirection::EnJa, "Hello."),
        Some("こんにちは。".to_owned())
    );
    // 方向が違えば別の訳として扱う
    assert_eq!(store.lookup(TranslationDirection::JaEn, "Hello."), None);
}

/// 途中経過は暗号化して保存し、原文も訳も平文で残さないこと
#[test]
fn saved_checkpoint_is_sealed() {
    let (_temp, input, dir) = setup("resume-sealed");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);

    let bytes = fs::read(checkpoint_path(&dir, &input)).expect("read checkpoint");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("Hello."));
    assert!(!text.contains("こんにちは"));
}

/// 入力ファイルの内容が変わったら途中経過を使わずに最初から訳すこと
#[test]
fn changed_input_restarts() {
    let (_temp, input, dir) = setup("resume-input-changed");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    fs::write(&input, "Changed.\n").expect("rewrite input");

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Restarted);
    assert!(store.is_empty());
    // 再開を押しただけでは消さない
    assert!(has_checkpoint(&dir, &input));
    assert!(store.kept_previous());
}

/// 用語集・方向モード・beam 幅・モデルの系統が変わったら途中経過を使わないこと
#[test]
fn changed_conditions_restart() {
    let (_temp, input, dir) = setup("resume-conditions");
    let glossary = Glossary::default();
    let mut other_glossary = Glossary::default();
    other_glossary
        .add("Hello", "やあ", GlossaryScope::EnJa)
        .expect("add glossary entry");
    let changes = [
        ResumeConditions {
            glossary: &other_glossary,
            ..conditions(&glossary)
        },
        ResumeConditions {
            mode: DirectionMode::EnJa,
            ..conditions(&glossary)
        },
        ResumeConditions {
            beam_size: 2,
            ..conditions(&glossary)
        },
        ResumeConditions {
            family: ModelFamily::QuickMt,
            ..conditions(&glossary)
        },
    ];
    for changed in changes {
        saved_store(&dir, &input, &glossary);
        let (_, start) = open(&dir, &input, changed, ResumePolicy::Resume).expect("open");
        assert_eq!(start, ResumeStart::Restarted);
        // 条件を戻せば再開できるよう、前回の途中経過は残す
        assert!(has_checkpoint(&dir, &input));
    }
}

/// Hy-MT3 では beam 幅が違っても途中経過から再開すること
///
/// beam 探索を使わないため、beam 幅で訳が変わらない
#[test]
fn hy_mt3_ignores_beam_size() {
    let (_temp, input, dir) = setup("resume-hy-mt3-beam");
    let glossary = Glossary::default();
    let hy_mt3 = ResumeConditions {
        family: ModelFamily::HyMt3,
        ..conditions(&glossary)
    };
    let (store, _) = open(&dir, &input, hy_mt3, ResumePolicy::Fresh).expect("open");
    store.record(
        TranslationDirection::EnJa,
        &["Hello."],
        &["こんにちは。".to_owned()],
    );
    store.save();

    // beam 幅だけを変えても再開できる
    let changed = ResumeConditions {
        beam_size: 2,
        ..hy_mt3
    };
    let (_, start) = open(&dir, &input, changed, ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Resumed(1));
}

/// 条件が違う途中経過は、訳を書き出すまで残し、書き出したら置き換えること
///
/// 訳が無いまま書き出しても消さず、訳し終えたら消す
#[test]
fn mismatched_checkpoint_is_replaced_only_by_new_entries() {
    let (_temp, input, dir) = setup("resume-keep-previous");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    let changed = ResumeConditions {
        beam_size: 2,
        ..conditions(&glossary)
    };
    let sealed = || fs::read(checkpoint_path(&dir, &input)).expect("read checkpoint");
    let before = sealed();

    // 訳が無いまま書き出しても前回の途中経過はそのまま
    let (store, start) = open(&dir, &input, changed, ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Restarted);
    store.save();
    assert!(store.kept_previous());
    assert_eq!(sealed(), before);

    // 新しい訳を書き出すと置き換わる
    store.record(
        TranslationDirection::EnJa,
        &["World."],
        &["世界。".to_owned()],
    );
    store.save();
    assert!(!store.kept_previous());
    assert_ne!(sealed(), before);
    let (_, start) = open(&dir, &input, changed, ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Resumed(1));

    // 条件が違うまま訳し終えたら消す
    saved_store(&dir, &input, &glossary);
    let (store, _) = open(&dir, &input, changed, ResumePolicy::Resume).expect("open");
    store.finish();
    assert!(!has_checkpoint(&dir, &input));
}

/// 読めない途中経過は消して最初から訳すこと
#[test]
fn unreadable_checkpoint_is_removed() {
    let (_temp, input, dir) = setup("resume-unreadable");
    let glossary = Glossary::default();
    fs::create_dir_all(&dir).expect("create dir");
    fs::write(checkpoint_path(&dir, &input), b"not sealed").expect("write");

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Restarted);
    assert!(!store.kept_previous());
    assert!(!has_checkpoint(&dir, &input));
}

/// 最初から訳すときは前回の途中経過を消すこと
#[test]
fn fresh_discards_previous_checkpoint() {
    let (_temp, input, dir) = setup("resume-fresh");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Fresh).expect("open");
    assert_eq!(start, ResumeStart::Fresh);
    assert!(store.is_empty());
    assert!(!has_checkpoint(&dir, &input));
}

/// 途中経過が無いときの再開は最初から訳すこと
#[test]
fn resume_without_checkpoint_is_fresh() {
    let (_temp, input, dir) = setup("resume-none");
    let glossary = Glossary::default();
    let (_, start) = open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Fresh);
}

/// 訳し終えたら途中経過を消し、訳が無いまま書き出しても残さないこと
#[test]
fn finish_and_empty_save_remove_checkpoint() {
    let (_temp, input, dir) = setup("resume-finish");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    let (store, _) = open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    store.finish();
    assert!(!has_checkpoint(&dir, &input));

    store.save();
    assert!(!has_checkpoint(&dir, &input));
}

/// 書き出しと完了が競合しても、完了後に途中経過が残らないこと
///
/// 別スレッドの `save` を繰り返し走らせながら `finish` し、両方が終わった後にファイルが無いことを見る
#[test]
fn finish_racing_with_save_leaves_no_checkpoint() {
    let (_temp, input, dir) = setup("resume-race");
    let glossary = Glossary::default();
    for _ in 0..20 {
        let (store, _) =
            open(&dir, &input, conditions(&glossary), ResumePolicy::Fresh).expect("open");
        store.record(
            TranslationDirection::EnJa,
            &["Hello."],
            &["こんにちは。".to_owned()],
        );
        let saver = store.clone();
        let handle = std::thread::spawn(move || saver.save());
        store.finish();
        handle.join().expect("save thread");
        // finish が save より後に走ったか、save が空の状態を見て消したかのどちらでも残らない
        assert!(!has_checkpoint(&dir, &input));
    }
}

/// 途中経過のファイル名に元のファイル名を残さず、大文字小文字の違いは同じファイルとみなすこと
#[test]
fn checkpoint_path_hides_name_and_ignores_case() {
    let dir = Path::new(r"C:\resume");
    let lower = checkpoint_path(dir, Path::new(r"C:\Docs\report.pdf"));
    let upper = checkpoint_path(dir, Path::new(r"C:\DOCS\Report.PDF"));
    assert_eq!(lower, upper);
    assert!(!lower.to_string_lossy().contains("report"));
    assert_ne!(lower, checkpoint_path(dir, Path::new(r"C:\Docs\other.pdf")));
}

/// 古い途中経過だけを消し、新しいものと別の拡張子は残すこと
#[test]
fn cleanup_removes_only_stale_checkpoints() {
    let temp = TempDir::new("resume-cleanup");
    let stale = temp.join("stale.dat");
    let fresh = temp.join("fresh.dat");
    let other = temp.join("note.txt");
    for path in [&stale, &fresh, &other] {
        fs::write(path, b"x").expect("write");
    }
    let old = SystemTime::now() - STALE_RESUME_AGE - Duration::from_mins(1);
    for path in [&stale, &other] {
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(old))
            .expect("set modified");
    }

    cleanup_stale_checkpoints(temp.path());
    assert!(!stale.exists());
    assert!(fresh.exists());
    assert!(other.exists());
}

/// 異常終了で残った古い一時ファイルも消し、新しいものと利用者の `.tmp` は残すこと
#[test]
fn cleanup_removes_stale_tmp_files_of_checkpoints() {
    let temp = TempDir::new("resume-cleanup-tmp");
    let stale = temp.join("abc.dat.99999-0.tmp");
    let fresh = temp.join("abc.dat.99999-1.tmp");
    let user = temp.join("note.tmp");
    for path in [&stale, &fresh, &user] {
        fs::write(path, b"x").expect("write");
    }
    // 1 時間と 1 分前なら残骸、30 日には届かない
    let old = SystemTime::now() - Duration::from_hours(1) - Duration::from_mins(1);
    for path in [&stale, &user] {
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(old))
            .expect("set modified");
    }

    cleanup_stale_checkpoints(temp.path());
    assert!(!stale.exists());
    assert!(fresh.exists());
    assert!(user.exists());
}

/// 残っている途中経過を、翻訳していたファイルと文の数とともに一覧にすること
#[test]
fn list_shows_input_and_sentences() {
    let (_temp, input, dir) = setup("resume-list");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);

    let list = list_checkpoints(&dir);
    assert_eq!(list.len(), 1);
    let info = &list[0];
    assert_eq!(
        info.input.as_deref(),
        Some(std::path::absolute(&input).expect("absolute").as_path())
    );
    assert_eq!(info.sentences, 1);
    assert!(info.saved_unix_secs > 0);
    assert_eq!(info.path, checkpoint_path(&dir, &input));
    // フォルダが無ければ空
    assert_eq!(list_checkpoints(&dir.join("missing")), []);
}

/// 読めない途中経過も消せるよう一覧に含めること
#[test]
fn list_includes_unreadable_checkpoint() {
    let temp = TempDir::new("resume-list-broken");
    let broken = temp.join("broken.dat");
    fs::write(&broken, b"not sealed").expect("write");

    let list = list_checkpoints(temp.path());
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].path, broken);
    assert_eq!(list[0].input, None);
    assert_eq!(list[0].sentences, 0);
}

/// 途中経過を 1 つずつ・すべて消せ、フォルダの外や別の種類のファイルは消さないこと
#[test]
fn remove_deletes_only_checkpoints() {
    let (temp, input, dir) = setup("resume-remove");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    let path = checkpoint_path(&dir, &input);

    // フォルダの外のファイルや入力ファイルは断る
    assert!(remove_checkpoint(&dir, &input).is_err());
    assert!(input.exists());
    let other = dir.join("note.txt");
    fs::write(&other, b"x").expect("write");
    assert!(remove_checkpoint(&dir, &other).is_err());

    remove_checkpoint(&dir, &path).expect("remove");
    assert!(!has_checkpoint(&dir, &input));
    // 消えたあとにもう一度消しても失敗にしない
    remove_checkpoint(&dir, &path).expect("remove again");

    let second = temp.join("second.txt");
    fs::write(&second, "Another.\n").expect("write second");
    saved_store(&dir, &input, &glossary);
    saved_store(&dir, &second, &glossary);
    assert_eq!(remove_all_checkpoints(&dir).expect("remove all"), 2);
    assert_eq!(list_checkpoints(&dir), []);
    assert!(other.exists());
}

/// 識別子は渡した内容から求め、読んだ後にファイルが書き換わっても使い回さないこと
#[test]
fn fingerprint_follows_read_contents() {
    let (_temp, input, dir) = setup("resume-read-contents");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);

    // 読んだ後に書き換わっても、読んだ内容が前回と同じなら再開する
    let source = SourceFile::read(&input).expect("read input");
    fs::write(
        &input,
        "Changed.
",
    )
    .expect("rewrite input");
    let (_, start) = ResumeStore::open(&dir, &source, conditions(&glossary), ResumePolicy::Resume)
        .expect("open");
    assert_eq!(start, ResumeStart::Resumed(1));

    // 書き換わった内容を読み直せば、前回の訳は使わない
    let (_, start) = open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Restarted);
}

/// 2 回目からの書き出しは増えた訳だけを追記し、前の内容を書き換えないこと
///
/// 増えた訳が無ければ何も書かず、再開すると追記した訳も引ける
#[test]
fn save_appends_only_new_entries() {
    let (_temp, input, dir) = setup("resume-append");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    let path = checkpoint_path(&dir, &input);
    let first = fs::read(&path).expect("read checkpoint");
    assert!(first.starts_with(LOG_MAGIC));

    // 再開して訳を足すと、前の内容の後ろに追記される
    let (store, _) = open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    store.record(
        TranslationDirection::EnJa,
        &["World."],
        &["世界。".to_owned()],
    );
    store.save();
    let second = fs::read(&path).expect("read checkpoint");
    assert!(second.len() > first.len());
    assert!(second.starts_with(&first));

    // 同じ訳を覚え直しただけなら書かない
    store.record(
        TranslationDirection::EnJa,
        &["World."],
        &["世界。".to_owned()],
    );
    store.save();
    assert_eq!(fs::read(&path).expect("read checkpoint"), second);

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Resumed(2));
    assert_eq!(
        store.lookup(TranslationDirection::EnJa, "World."),
        Some("世界。".to_owned())
    );
    let loaded = read_checkpoint(&path).expect("read checkpoint");
    assert_eq!(loaded.records, 2);
    assert!(loaded.appendable);
}

/// 追記の途中で欠けた末尾は無視して手前までを使い、次の書き出しで全件を書き直すこと
#[test]
fn torn_tail_is_ignored_and_rewritten() {
    let (_temp, input, dir) = setup("resume-torn");
    let glossary = Glossary::default();
    saved_store(&dir, &input, &glossary);
    let path = checkpoint_path(&dir, &input);
    // 長さは 16 バイトと書いたが 3 バイトしかない記録
    let mut bytes = fs::read(&path).expect("read checkpoint");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(b"abc");
    fs::write(&path, &bytes).expect("write torn checkpoint");

    let (store, start) =
        open(&dir, &input, conditions(&glossary), ResumePolicy::Resume).expect("open");
    assert_eq!(start, ResumeStart::Resumed(1));
    assert!(!read_checkpoint(&path).expect("read checkpoint").appendable);

    // 欠けた末尾の後ろへは追記せず、書き直す
    store.record(
        TranslationDirection::EnJa,
        &["World."],
        &["世界。".to_owned()],
    );
    store.save();
    let loaded = read_checkpoint(&path).expect("read checkpoint");
    assert!(loaded.appendable);
    assert_eq!(loaded.records, 1);
    assert_eq!(loaded.entries.len(), 2);
}

/// 記録が上限に達したら、次の書き出しで全件を 1 つの記録に書き直すこと
#[test]
fn many_records_are_compacted() {
    let (_temp, input, dir) = setup("resume-compact");
    let glossary = Glossary::default();
    let (store, _) = open(&dir, &input, conditions(&glossary), ResumePolicy::Fresh).expect("open");
    let path = checkpoint_path(&dir, &input);
    let record_one = |index: usize| {
        store.record(
            TranslationDirection::EnJa,
            &[format!("Sentence {index}.").as_str()],
            &[format!("文 {index}。")],
        );
        store.save();
    };
    for index in 0..MAX_LOG_RECORDS {
        record_one(index);
    }
    assert_eq!(
        read_checkpoint(&path).expect("read checkpoint").records,
        MAX_LOG_RECORDS
    );

    // 上限に達した次の書き出しで 1 つにまとまり、訳は失わない
    record_one(MAX_LOG_RECORDS);
    let loaded = read_checkpoint(&path).expect("read checkpoint");
    assert_eq!(loaded.records, 1);
    assert_eq!(loaded.entries.len(), MAX_LOG_RECORDS + 1);
}

/// 追記に失敗したら、次の書き出しで全件を書き直すこと
///
/// 翻訳中に途中経過を消された場合、追記先が無いため失敗する
#[test]
fn failed_append_is_followed_by_rewrite() {
    let (_temp, input, dir) = setup("resume-append-failed");
    let glossary = Glossary::default();
    let (store, _) = open(&dir, &input, conditions(&glossary), ResumePolicy::Fresh).expect("open");
    store.record(
        TranslationDirection::EnJa,
        &["Hello."],
        &["こんにちは。".to_owned()],
    );
    store.save();
    let path = checkpoint_path(&dir, &input);
    fs::remove_file(&path).expect("remove checkpoint");

    store.record(
        TranslationDirection::EnJa,
        &["World."],
        &["世界。".to_owned()],
    );
    store.save();
    assert!(!has_checkpoint(&dir, &input));

    store.save();
    let loaded = read_checkpoint(&path).expect("read checkpoint");
    assert_eq!(loaded.entries.len(), 2);
}
