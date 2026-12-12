//! ライブラリ公開 API の結合テスト
//!
//! 言語判定・文分割・方向解決・設定・ポータブル配置・モデル固定版が矛盾しないことを確認する
//! 推論は実モデルを使わず、アプリと同じ順序 (判定 → 用語集 → 分割 → 結合 → 戻し) を固定応答で辿る

use lokutrans::{
    APP_NAME, AppConfig, DetectionConfidence, DirectionMode, Glossary, GlossaryScope, History,
    Language, MAX_GLOSSARY_ENTRIES, MAX_HISTORY_ENTRIES, TranslationDirection, analyze_language,
    count_long_sentences, detect_language, models, paths, resolve_direction, resolve_language,
    sentence, split_sentences,
};

// ======================================================================
// テスト
// ======================================================================

/// 判定・分割・方向解決が一連の入力で矛盾しないこと
#[test]
fn detect_split_and_resolve_agree() {
    let japanese = "これはテストです。続きの文です。";
    assert_eq!(detect_language(japanese), Language::Ja);
    assert_eq!(
        resolve_direction(DirectionMode::Auto, japanese),
        TranslationDirection::JaEn
    );
    assert_eq!(split_sentences(japanese).len(), 2);

    let english = "This is a test. Another sentence.";
    assert_eq!(detect_language(english), Language::En);
    assert_eq!(
        resolve_direction(DirectionMode::Auto, english),
        TranslationDirection::EnJa
    );
    assert_eq!(split_sentences(english).len(), 2);

    let mixed = "Visit https://example.com. Dr. Smith agreed.";
    assert_eq!(detect_language(mixed), Language::En);
    assert_eq!(split_sentences(mixed).len(), 2);

    let kanji_only = analyze_language("経済産業省");
    assert_eq!(kanji_only.language, Language::Ja);
    assert_eq!(kanji_only.confidence, DetectionConfidence::Low);

    assert_eq!(count_long_sentences(japanese), 0);
    assert_eq!(count_long_sentences(&"あ".repeat(512)), 1);
}

/// 設定の既定値は常駐 ON かつ自動判定であること
#[test]
fn config_default_matches_spec() {
    let config = AppConfig::default();
    assert!(config.resident);
    assert_eq!(config.direction, DirectionMode::Auto);
    assert!(config.start_hidden);
    assert!(config.notify_hidden);
    assert!(!config.notify_translation_text);
    assert!(!config.record_history);
    assert!(!config.check_updates_on_start);
    assert!(!config.start_on_login);
    assert_eq!(config.color_scheme, lokutrans::ColorScheme::Dark);
    assert_eq!(config.font_scale, lokutrans::FontScale::Medium);
    assert_eq!(config.hotkeys.translate.to_string(), "Ctrl+Alt+T");
    assert_eq!(config.window, None);
}

/// ポータブルマーカーがあるフォルダでは data 配下に設定・モデル・ログを置くこと
#[test]
fn portable_install_keeps_user_data_beside_exe() {
    let root = std::env::temp_dir().join(format!(
        "lokutrans-portable-paths-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::write(root.join(paths::PORTABLE_MARKER_FILE), b"").expect("marker");

    assert!(paths::is_portable_install(&root));
    let data = root.join(paths::PORTABLE_DATA_DIR_NAME);
    assert_eq!(paths::data_dir_for(Some(&root)), data);
    assert_eq!(
        paths::config_file_for(Some(&root)),
        data.join(paths::CONFIG_FILE_NAME)
    );
    assert_eq!(
        paths::glossary_file_for(Some(&root)),
        data.join(paths::GLOSSARY_FILE_NAME)
    );
    assert_eq!(
        paths::history_file_for(Some(&root)),
        data.join(paths::HISTORY_FILE_NAME)
    );
    assert_eq!(
        paths::models_root_for(Some(&root)),
        data.join(paths::MODELS_DIR_NAME)
    );
    assert_eq!(
        paths::log_file_for(Some(&root)),
        data.join(paths::LOG_FILE_NAME)
    );
    assert_ne!(
        paths::config_file_for(Some(&root)),
        paths::installed_config_file()
    );
    assert_ne!(
        paths::models_root_for(Some(&root)),
        paths::installed_models_root()
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// モデル固定版は方向ごとに repo と 40 桁 SHA を持つこと
#[test]
fn model_pins_are_distinct_git_revisions() {
    let family = models::ModelFamily::default();
    let en_ja = models::spec(family, TranslationDirection::EnJa);
    let ja_en = models::spec(family, TranslationDirection::JaEn);
    assert_eq!(en_ja.repo, models::EN_JA_REPO);
    assert_eq!(ja_en.repo, models::JA_EN_REPO);
    assert_ne!(en_ja.revision, ja_en.revision);
    assert_eq!(en_ja.revision.len(), 40);
    assert_eq!(ja_en.revision.len(), 40);
    for file in en_ja.pinned_files() {
        assert_eq!(file.sha256.len(), 64);
        assert!(file.size > 0);
    }
    assert_eq!(en_ja.pinned_files().count(), 5);
    assert_eq!(ja_en.sidecars.len(), 4);
    assert_eq!(
        models::huggingface_revision(family, TranslationDirection::EnJa),
        en_ja.revision
    );
}

/// 用語集の退避と履歴が自動判定の方向に従うこと
#[test]
fn glossary_and_history_follow_auto_direction() {
    let source = "Use OpenAI today.";
    assert_eq!(detect_language(source), Language::En);
    let direction = resolve_direction(DirectionMode::Auto, source);
    assert_eq!(direction, TranslationDirection::EnJa);
    assert_eq!(
        resolve_language(DirectionMode::Auto, source).language,
        Language::En
    );

    let mut book = Glossary::default();
    book.add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
        .expect("add");
    let (protected, restore) = book.protect(source, direction);
    assert!(!protected.contains("OpenAI"));
    assert_eq!(restore.count(), 1);
    assert_eq!(
        restore.apply("Use OpenAI today."),
        "Use オープンエーアイ today."
    );

    let mut history = History::default();
    assert!(history.record(source, "今日はオープンエーアイを使います。", direction));
    assert_eq!(history.entries[0].direction, direction);
    assert_eq!(history.entries.len(), 1);
}

/// 公開定数が利用者向けドキュメント (docs/user/usage.md) の上限と一致すること
#[test]
fn public_limits_match_spec() {
    assert_eq!(MAX_GLOSSARY_ENTRIES, 200);
    assert_eq!(MAX_HISTORY_ENTRIES, 80);
    assert_eq!(APP_NAME, "Lokutrans");
}

/// 方向を固定したとき、方向を入れ替えず用語集を戻すこと
///
/// エンジンは文ごとに退避・訳・復元を行う。ここでは固定方向での流れを部品で辿る
/// 結合は英日が空文字、日英が空白
#[test]
fn inference_pipeline_keeps_direction_and_glossary() {
    let source = "Use OpenAI today. See you tomorrow.";
    let direction = resolve_direction(DirectionMode::Auto, source);
    assert_eq!(direction, TranslationDirection::EnJa);
    assert_eq!(direction.as_mode(), DirectionMode::EnJa);

    let mut book = Glossary::default();
    book.add("OpenAI", "オープンエーアイ", GlossaryScope::Both)
        .expect("add");
    let (protected, restore) = book.protect(source, direction);
    assert!(!protected.contains("OpenAI"));

    // エンジンは固定方向を再判定しない。文ごとに訳してから方向で結合する
    let resolved = resolve_direction(direction.as_mode(), &protected);
    assert_eq!(resolved, TranslationDirection::EnJa);
    let sentences = split_sentences(&protected);
    assert_eq!(sentences.len(), 2);
    let parts: Vec<String> = sentences
        .iter()
        .map(|sentence| format!("日:{sentence}"))
        .collect();
    let joined = sentence::join_translations(resolved, &parts);
    assert!(joined.starts_with("日:"));
    assert!(!joined.contains(" 日:"));

    let translated = restore.apply(&joined);
    assert!(translated.contains("オープンエーアイ"));
    assert!(!translated.contains("OpenAI"));
    assert_ne!(translated, "");

    let mut history = History::default();
    assert!(history.record(source, &translated, resolved));
    assert_eq!(history.entries[0].direction, TranslationDirection::EnJa);
    assert_eq!(history.entries[0].input, source);
    assert_eq!(history.entries[0].output, translated);

    let ja = "今日は晴れです。明日も晴れです。";
    let ja_direction = resolve_direction(DirectionMode::Auto, ja);
    assert_eq!(ja_direction, TranslationDirection::JaEn);
    let ja_parts: Vec<String> = split_sentences(ja)
        .into_iter()
        .map(|sentence| format!("En:{sentence}"))
        .collect();
    let ja_joined = sentence::join_translations(ja_direction, &ja_parts);
    assert_eq!(ja_joined, "En:今日は晴れです。 En:明日も晴れです。");
}
