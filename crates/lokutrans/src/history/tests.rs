use std::fs;

use super::log::MAX_LOG_RECORDS;
use super::*;
use crate::test_support::TempDir;

/// 空の原文や訳文は残さないこと
#[test]
fn record_skips_empty() {
    let mut history = History::default();
    assert!(!history.record("  ", "hello", TranslationDirection::EnJa));
    assert!(!history.record("hello", "", TranslationDirection::EnJa));
    assert_eq!(history.entries, []);
}

/// 新しい件が先頭になり、同じ内容は時刻だけ更新すること
#[test]
fn record_inserts_newest_and_dedups_consecutive() {
    let mut history = History::default();
    assert!(history.record("a", "A", TranslationDirection::EnJa));
    assert!(history.record("b", "B", TranslationDirection::JaEn));
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].input, "b");
    assert!(history.record("b", "B", TranslationDirection::JaEn));
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].input, "b");
    assert_eq!(history.entries[1].input, "a");
}

/// 上限を超えた古い件を捨てること
#[test]
fn record_drops_oldest_past_cap() {
    let mut history = History::default();
    for index in 0..(MAX_HISTORY_ENTRIES + 3) {
        let input = format!("in-{index}");
        let output = format!("out-{index}");
        assert!(history.record(&input, &output, TranslationDirection::EnJa));
    }
    assert_eq!(history.entries.len(), MAX_HISTORY_ENTRIES);
    assert_eq!(
        history.entries[0].input,
        format!("in-{}", MAX_HISTORY_ENTRIES + 2)
    );
    assert_eq!(history.entries.last().expect("last").input, "in-3");
}

/// 経過表示が分・時間・日に分かれること
#[test]
fn age_label_switches_unit() {
    let entry = HistoryEntry {
        input: "a".to_owned(),
        output: "b".to_owned(),
        direction: TranslationDirection::EnJa,
        unix_secs: 1_000,
    };
    assert_eq!(entry.age_label(1_010), "たった今");
    assert_eq!(entry.age_label(1_000 + 120), "2分前");
    assert_eq!(entry.age_label(1_000 + 3 * 3_600), "3時間前");
    assert_eq!(entry.age_label(1_000 + 2 * 86_400), "2日前");
}

/// プレビューが改行を空白にし長く切ること
#[test]
fn preview_flattens_and_truncates() {
    let entry = HistoryEntry {
        input: "hello\nworld".to_owned(),
        output: "あ".repeat(80),
        direction: TranslationDirection::JaEn,
        unix_secs: 0,
    };
    assert_eq!(entry.input_preview(), "hello world");
    assert!(entry.output_preview().ends_with('…'));
    assert!(entry.output_preview().chars().count() <= 48);
}

/// 保存した履歴を読み戻せること
#[test]
fn roundtrip_persists_entries() {
    let dir = TempDir::new("history-roundtrip");
    let path = dir.join("history.dat");
    let mut history = History::default();
    history.record("hello", "こんにちは", TranslationDirection::EnJa);
    history.save_to(&path).expect("save");
    let loaded = History::load_from(&path).expect("load");
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].input, "hello");
    assert_eq!(loaded.entries[0].direction, TranslationDirection::EnJa);
}

/// 保存した履歴は平文でディスクに残らないこと
#[test]
fn saved_file_does_not_contain_plaintext() {
    let dir = TempDir::new("history-sealed");
    let path = dir.join("history.dat");
    let mut history = History::default();
    history.record("secret-input", "秘密の訳文", TranslationDirection::EnJa);
    history.save_to(&path).expect("save");
    let bytes = fs::read(&path).expect("read");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("secret-input"));
    let needle = "秘密の訳文".as_bytes();
    assert!(!bytes.windows(needle.len()).any(|w| w == needle));
}

/// 暗号化されていないファイルや復号できないファイルは退避し、空の履歴で起動できること
#[test]
fn unreadable_encrypted_file_is_backed_up_and_ignored() {
    let dir = TempDir::new("history-undecryptable");
    let path = dir.join("history.dat");
    let mut history = History::default();
    history.record("a", "A", TranslationDirection::EnJa);
    history.save_to(&path).expect("save");
    let mut bytes = fs::read(&path).expect("read");
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&path, &bytes).expect("tamper");
    let loaded = History::load_recovering(&path);
    assert_eq!(loaded.history.entries, []);
    assert!(loaded.warning.is_some());
    assert_eq!(
        fs::read(crate::persist::sibling_backup_path(&path)).expect("bak"),
        bytes
    );
}

/// 指定位置と全件を消せること
#[test]
fn remove_and_clear() {
    let mut history = History::default();
    history.record("a", "A", TranslationDirection::EnJa);
    history.record("b", "B", TranslationDirection::EnJa);
    assert!(history.remove(0));
    assert_eq!(history.entries.len(), 1);
    assert!(!history.remove(3));
    assert!(history.clear());
    assert_eq!(history.entries, []);
    assert!(!history.clear());
}

/// 同じ原文でも方向が違えば別件にすること
#[test]
fn record_keeps_same_text_when_direction_differs() {
    let mut history = History::default();
    assert!(history.record("a", "A", TranslationDirection::EnJa));
    assert!(history.record("a", "A", TranslationDirection::JaEn));
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].direction, TranslationDirection::JaEn);
    assert_eq!(history.entries[1].direction, TranslationDirection::EnJa);
}

/// 長すぎる原文は切り詰めて残すこと
#[test]
fn record_clips_oversized_text() {
    let mut history = History::default();
    let long = "あ".repeat(MAX_TEXT_CHARS + 20);
    assert!(history.record(&long, "ok", TranslationDirection::JaEn));
    assert_eq!(history.entries[0].input.chars().count(), MAX_TEXT_CHARS);
    assert!(history.entries[0].input.ends_with('…'));
}

/// 無いファイルを読むと空になること
#[test]
fn missing_file_loads_empty() {
    let dir = TempDir::new("history-missing");
    let path = dir.join("history.dat");
    let loaded = History::load_from(&path).expect("load");
    assert_eq!(loaded.entries, []);
    let recovered = History::load_recovering(&path);
    assert!(recovered.persistable);
    assert!(recovered.warning.is_none());
    assert_eq!(recovered.history.entries, []);
}

/// 壊れた TOML は退避し、空の履歴で起動できること
#[test]
fn recover_corrupt_toml_backs_up_and_returns_empty() {
    let dir = TempDir::new("history-corrupt");
    let path = dir.join("history.dat");
    fs::write(&path, "entries = [[[[").expect("write");
    let loaded = History::load_recovering(&path);
    assert!(loaded.persistable);
    assert_eq!(loaded.history.entries, []);
    assert!(loaded.warning.is_some());
    // 暗号化されていない内容は、平文のまま退避しない
    let bak = fs::read(crate::persist::sibling_backup_path(&path)).expect("bak");
    assert!(!String::from_utf8_lossy(&bak).contains("entries"));
    // 本ファイルは空の履歴へ書き戻され、次回起動で警告が繰り返されない
    let reloaded = History::load_recovering(&path);
    assert!(reloaded.warning.is_none());
    assert_eq!(reloaded.history.entries, []);
}

/// 復号できない履歴を 2 回続けて退避しても、最初の退避を残すこと
#[test]
fn repeated_undecryptable_history_keeps_first_backup() {
    let dir = TempDir::new("history-generations");
    let path = dir.join("history.dat");
    let mut first = History::default();
    first.record("first", "最初", TranslationDirection::EnJa);
    first.save_to(&path).expect("save");
    let mut first_bytes = fs::read(&path).expect("read");
    let last = first_bytes.len() - 1;
    first_bytes[last] ^= 0xff;
    fs::write(&path, &first_bytes).expect("tamper");
    assert!(History::load_recovering(&path).warning.is_some());

    let mut second = History::default();
    second.record("second", "二番目", TranslationDirection::EnJa);
    second.save_to(&path).expect("save");
    let mut second_bytes = fs::read(&path).expect("read");
    let last = second_bytes.len() - 1;
    second_bytes[last] ^= 0xff;
    fs::write(&path, &second_bytes).expect("tamper");
    assert!(History::load_recovering(&path).warning.is_some());

    let bak = crate::persist::sibling_backup_path(&path);
    assert_eq!(fs::read(&bak).expect("bak"), first_bytes);
    assert_eq!(
        fs::read(dir.join("history.dat.bak.1")).expect("bak.1"),
        second_bytes
    );
}

/// 退避できないときは本ファイルを書き換えず保存不可にすること
#[test]
fn recover_without_backup_does_not_overwrite_or_persist() {
    let dir = TempDir::new("history-nobak");
    let path = dir.join("history.dat");
    fs::write(&path, "entries = [[[[not-toml").expect("write");
    let bak = crate::persist::sibling_backup_path(&path);
    fs::create_dir_all(&bak).expect("bak dir");
    let loaded = History::load_recovering(&path);
    assert!(!loaded.persistable);
    assert_eq!(loaded.history.entries, []);
    assert_eq!(
        fs::read_to_string(&path).expect("original"),
        "entries = [[[[not-toml"
    );
}

/// 空の原文や訳文は読み込み時に落とすこと
#[test]
fn load_sanitizes_empty_entries() {
    let dir = TempDir::new("history-sanitize");
    let path = dir.join("history.dat");
    // `save_to` は補正しないので、空の原文を含むまま書き出せる
    let stored = History {
        entries: vec![
            HistoryEntry {
                input: String::new(),
                ..entry("x")
            },
            entry("hello"),
        ],
    };
    stored.save_to(&path).expect("save");
    let loaded = History::load_recovering(&path);
    assert_eq!(loaded.history.entries.len(), 1);
    assert_eq!(loaded.history.entries[0].input, "hello");
}

/// 1 件の履歴を作る
fn entry(input: &str) -> HistoryEntry {
    HistoryEntry {
        input: input.to_owned(),
        output: format!("訳-{input}"),
        direction: TranslationDirection::EnJa,
        unix_secs: 10,
    }
}

/// 追記した履歴を読み戻すと、メモリ上で足した履歴と同じになること
#[test]
fn appended_entries_load_back_identically() {
    let dir = TempDir::new("history-append");
    let path = dir.join("history.dat");
    let mut log = HistoryLog::new(path.clone(), History::default(), None);
    let mut expected = History::default();
    for index in 0..5 {
        let added = entry(&format!("in-{index}"));
        expected.insert_entry(added.clone());
        log.write(HistoryChange::Append(vec![added]))
            .expect("append");
    }
    // 同じ内容の再翻訳は時刻だけ更新する
    let mut again = entry("in-4");
    again.unix_secs = 99;
    expected.insert_entry(again.clone());
    log.write(HistoryChange::Append(vec![again]))
        .expect("append");

    let loaded = History::load_recovering(&path);
    assert!(loaded.warning.is_none());
    assert_eq!(loaded.history, expected);
    assert_eq!(loaded.history.entries[0].unix_secs, 99);
    assert_eq!(loaded.history.entries.len(), 5);
    // 最初の 1 件は全体の書き直しで、以降の 5 回は追記
    assert_eq!(loaded.appendable_records, Some(6));
}

/// 追記では既存の記録を書き換えず、ファイルの先頭がそのまま残ること
#[test]
fn append_keeps_existing_bytes() {
    let dir = TempDir::new("history-append-prefix");
    let path = dir.join("history.dat");
    let mut base = History::default();
    base.record("base", "基", TranslationDirection::EnJa);
    base.save_to(&path).expect("save");
    let before = fs::read(&path).expect("read");

    let loaded = History::load_recovering(&path);
    let mut log = HistoryLog::for_loaded(&path, &loaded);
    log.write(HistoryChange::Append(vec![entry("next")]))
        .expect("append");

    let after = fs::read(&path).expect("read");
    assert!(after.len() > before.len());
    assert_eq!(&after[..before.len()], before.as_slice());
    assert_eq!(History::load_from(&path).expect("load").entries.len(), 2);
}

/// 全体の置き換えは、消した履歴をファイルに残さないこと
#[test]
fn replace_drops_removed_entries_from_file() {
    let dir = TempDir::new("history-replace");
    let path = dir.join("history.dat");
    let mut log = HistoryLog::new(path.clone(), History::default(), None);
    for index in 0..3 {
        log.write(HistoryChange::Append(vec![entry(&format!("in-{index}"))]))
            .expect("append");
    }
    let mut kept = History::load_from(&path).expect("load");
    assert!(kept.remove(0));
    log.write(HistoryChange::Replace(kept.clone()))
        .expect("replace");

    let loaded = History::load_recovering(&path);
    assert_eq!(loaded.history, kept);
    // 全体を 1 つの記録に書き直した
    assert_eq!(loaded.appendable_records, Some(1));
}

/// 記録が増えすぎたら全体を書き直して 1 つの記録に戻すこと
#[test]
fn log_is_compacted_after_many_records() {
    let dir = TempDir::new("history-compact");
    let path = dir.join("history.dat");
    let mut log = HistoryLog::new(path.clone(), History::default(), None);
    let total = MAX_LOG_RECORDS + 2;
    for index in 0..total {
        log.write(HistoryChange::Append(vec![entry(&format!("in-{index}"))]))
            .expect("append");
    }
    let loaded = History::load_recovering(&path);
    let records = loaded.appendable_records.expect("appendable");
    assert!(records <= MAX_LOG_RECORDS, "{records}");
    assert_eq!(loaded.history.entries.len(), MAX_HISTORY_ENTRIES.min(total));
    assert_eq!(loaded.history.entries[0].input, format!("in-{}", total - 1));
}

/// 末尾の記録が欠けていたら手前までを使い、次の書き込みで全体を書き直すこと
#[test]
fn torn_tail_is_dropped_and_repaired_by_rewrite() {
    let dir = TempDir::new("history-torn");
    let path = dir.join("history.dat");
    let mut log = HistoryLog::new(path.clone(), History::default(), None);
    log.write(HistoryChange::Append(vec![entry("kept")]))
        .expect("append");
    log.write(HistoryChange::Append(vec![entry("lost")]))
        .expect("append");
    let bytes = fs::read(&path).expect("read");
    fs::write(&path, &bytes[..bytes.len() - 3]).expect("truncate");

    let loaded = History::load_recovering(&path);
    assert!(loaded.warning.is_none());
    assert_eq!(loaded.history.entries.len(), 1);
    assert_eq!(loaded.history.entries[0].input, "kept");
    assert_eq!(loaded.appendable_records, None);

    let mut log = HistoryLog::for_loaded(&path, &loaded);
    log.write(HistoryChange::Append(vec![entry("after")]))
        .expect("append");
    let repaired = History::load_recovering(&path);
    assert_eq!(repaired.history.entries.len(), 2);
    assert_eq!(repaired.appendable_records, Some(1));
}

/// 追記に失敗したら、次の書き込みで全体を書き直して取り戻すこと
#[test]
fn failed_append_is_recovered_by_next_rewrite() {
    let dir = TempDir::new("history-append-failure");
    let path = dir.join("history.dat");
    // ファイルが無いのに追記できる前提で始め、追記を失敗させる
    let mut log = HistoryLog::new(path.clone(), History::default(), Some(1));
    assert!(log.write(HistoryChange::Append(vec![entry("a")])).is_err());
    assert!(!path.exists());

    log.write(HistoryChange::Append(vec![entry("b")]))
        .expect("rewrite");
    let loaded = History::load_from(&path).expect("load");
    // 失敗した分も内容には入っているので、全体を書き直すと戻る
    let inputs: Vec<_> = loaded.entries.iter().map(|e| e.input.as_str()).collect();
    assert_eq!(inputs, ["b", "a"]);
}

/// 変更を重ねると、順に適用した結果と同じになること
#[test]
fn merge_matches_sequential_application() {
    let mut base = History::default();
    base.record("base", "基", TranslationDirection::EnJa);

    let appended =
        HistoryChange::Append(vec![entry("a")]).merge(HistoryChange::Append(vec![entry("b")]));
    assert_eq!(
        appended,
        HistoryChange::Append(vec![entry("a"), entry("b")])
    );

    let replaced = HistoryChange::Replace(base.clone()).merge(appended);
    let mut expected = base;
    expected.insert_entry(entry("a"));
    expected.insert_entry(entry("b"));
    assert_eq!(replaced, HistoryChange::Replace(expected));

    // 後ろの置き換えは、前の変更をすべて覆う
    let overwritten =
        HistoryChange::Append(vec![entry("x")]).merge(HistoryChange::Replace(History::default()));
    assert_eq!(overwritten, HistoryChange::Replace(History::default()));
}
