//! `config` のテスト

use std::fs;

use super::*;
use crate::hotkey::HotkeySpec;
use crate::test_support::TempDir;

/// 既定値は `FuguMT`・常駐 ON・自動判定・トレイ起動であること
#[test]
fn default_is_resident_auto_and_tray() {
    let config = AppConfig::default();
    assert_eq!(config.model, ModelFamily::FuguMt);
    assert!(config.resident);
    assert_eq!(config.direction, DirectionMode::Auto);
    assert_eq!(config.beam_size, DEFAULT_BEAM_SIZE);
    assert!(config.start_hidden);
    assert!(config.notify_hidden);
    assert!(!config.notify_translation_text);
    assert!(!config.record_history);
    assert!(!config.check_updates_on_start);
    assert!(!config.start_on_login);
    assert_eq!(config.color_scheme, ColorScheme::Dark);
    assert_eq!(config.font_scale, FontScale::Medium);
    assert_eq!(config.hotkeys.translate, HotkeySpec::translate_default());
    assert_eq!(config.window, None);
}

/// 無いファイルを読むと既定値になること
#[test]
fn missing_file_loads_default() {
    let dir = TempDir::new("config-missing");
    let path = dir.join("config.toml");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded, AppConfig::default());
}

/// 保存した設定を読み戻せること
#[test]
fn roundtrip_persists_values() {
    let dir = TempDir::new("config-roundtrip");
    let path = dir.join("config.toml");
    let mut config = AppConfig {
        model: ModelFamily::QuickMt,
        resident: false,
        direction: DirectionMode::JaEn,
        beam_size: 6,
        start_hidden: false,
        notify_hidden: false,
        notify_translation_text: false,
        record_history: false,
        check_updates_on_start: true,
        start_on_login: true,
        color_scheme: ColorScheme::Light,
        font_scale: FontScale::Large,
        hotkeys: HotkeyConfig::default(),
        file_output: FileOutputMode::Ask,
        file_output_dir: Some(PathBuf::from(r"D:\翻訳済み")),
        file_layout: FileLayout::Both,
        max_docx_part_mib: 128,
        window: Some(WindowGeometry {
            x: 120,
            y: 80,
            width: 900,
            height: 620,
        }),
    };
    config.hotkeys.translate = "Ctrl+Shift+T".parse().expect("hotkey");
    config.save_to(&path).expect("save");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded, config);
}

/// 既存ファイルを上書きしても一時ファイルを残さないこと
#[test]
fn save_to_overwrites_existing_without_leaving_tmp() {
    let dir = TempDir::new("config-overwrite");
    let path = dir.join("config.toml");
    AppConfig::default().save_to(&path).expect("first save");
    let second = AppConfig {
        model: ModelFamily::FuguMt,
        resident: false,
        direction: DirectionMode::EnJa,
        beam_size: 2,
        start_hidden: false,
        notify_hidden: false,
        notify_translation_text: false,
        record_history: false,
        check_updates_on_start: true,
        start_on_login: true,
        color_scheme: ColorScheme::Light,
        font_scale: FontScale::Small,
        hotkeys: HotkeyConfig::default(),
        file_output: FileOutputMode::BesideInput,
        file_output_dir: None,
        file_layout: FileLayout::SideBySide,
        max_docx_part_mib: 8,
        window: None,
    };
    second.save_to(&path).expect("second save");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded, second);
    assert!(path.is_file());
    assert_eq!(
        std::fs::read_dir(dir.path()).expect("read_dir").count(),
        1,
        "一時ファイルが残っている"
    );
}

/// 旧形式 (常駐と方向だけ) を既定のホットキーで読むこと
#[test]
fn loads_legacy_toml_with_hotkey_defaults() {
    let dir = TempDir::new("config-legacy");
    let path = dir.join("config.toml");
    fs::write(&path, "resident = false\ndirection = \"en-ja\"\n").expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert!(!loaded.resident);
    assert_eq!(loaded.direction, DirectionMode::EnJa);
    assert_eq!(loaded.beam_size, DEFAULT_BEAM_SIZE);
    assert_eq!(loaded.hotkeys, HotkeyConfig::default());
    assert!(loaded.start_hidden);
    assert!(!loaded.notify_translation_text);
    assert!(!loaded.record_history);
    assert!(!loaded.start_on_login);
    assert_eq!(loaded.color_scheme, ColorScheme::Dark);
    assert_eq!(loaded.font_scale, FontScale::Medium);
    assert_eq!(loaded.window, None);
}

/// 文字キーだけのホットキーは既定へ戻すこと
#[test]
fn sanitizes_invalid_global_hotkey_on_load() {
    let dir = TempDir::new("config-invalid-hotkey");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "resident = true\n\n[hotkeys]\ntranslate = \"T\"\nopen = \"Ctrl+Alt+W\"\nquit = \"Ctrl+Alt+Q\"\n",
    )
    .expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded.hotkeys.translate, HotkeySpec::translate_default());
    assert_eq!(loaded.hotkeys.open, HotkeySpec::open_default());
}

/// 解釈できないホットキーが 1 つあっても、ほかの設定を残すこと
#[test]
fn unparsable_hotkey_resets_only_that_hotkey() {
    let dir = TempDir::new("config-bad-hotkey");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "beam_size = 6\ncolor_scheme = \"light\"\nrecord_history = true\n\n[hotkeys]\ntranslate = \"Ctrl+Alt+Foo\"\nopen = \"Ctrl+Shift+W\"\n",
    )
    .expect("write");
    let loaded = AppConfig::load_recovering(&path);
    assert!(loaded.persistable);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.config.beam_size, 6);
    assert_eq!(loaded.config.color_scheme, ColorScheme::Light);
    assert!(loaded.config.record_history);
    assert_eq!(
        loaded.config.hotkeys.translate,
        HotkeySpec::translate_default()
    );
    assert_eq!(
        loaded.config.hotkeys.open,
        "Ctrl+Shift+W".parse().expect("hotkey")
    );
    // 本ファイルは退避しない
    assert!(!crate::persist::sibling_backup_path(&path).exists());
}

/// 未知の列挙値や型違いの項目だけを既定へ戻すこと
#[test]
fn unknown_enum_value_resets_only_that_field() {
    let dir = TempDir::new("config-unknown-enum");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "model = \"future-model\"\nresident = false\ndirection = \"future-mode\"\nbeam_size = \"many\"\nfont_scale = \"large\"\n[window]\nx = \"left\"\ny = 0\nwidth = 900\nheight = 620\n",
    )
    .expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded.model, ModelFamily::FuguMt);
    assert!(!loaded.resident);
    assert_eq!(loaded.direction, DirectionMode::Auto);
    assert_eq!(loaded.beam_size, DEFAULT_BEAM_SIZE);
    assert_eq!(loaded.font_scale, FontScale::Large);
    assert_eq!(loaded.window, None);
}

/// 範囲外の beam 幅は読み込み時に範囲内へ収めること
#[test]
fn clamps_out_of_range_beam_size_on_load() {
    let dir = TempDir::new("config-beam-size");
    let path = dir.join("config.toml");
    for (written, expected) in [(0, MIN_BEAM_SIZE), (3, 3), (99, MAX_BEAM_SIZE)] {
        fs::write(&path, format!("beam_size = {written}\n")).expect("write");
        let loaded = AppConfig::load_from(&path).expect("load");
        assert_eq!(loaded.beam_size, expected, "書いた値: {written}");
    }
}

/// docx の部品の上限は未指定なら既定になり、範囲外は読み込み時に収めること
#[test]
fn clamps_out_of_range_docx_part_limit_on_load() {
    let dir = TempDir::new("config-docx-limit");
    let path = dir.join("config.toml");
    fs::write(&path, "").expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded.max_docx_part_mib, DEFAULT_MAX_DOCX_PART_MIB);
    assert_eq!(loaded.max_docx_part_bytes(), DEFAULT_MAX_PART_BYTES);
    for (written, expected) in [
        (0, MIN_MAX_DOCX_PART_MIB),
        (200, 200),
        (99_999, MAX_MAX_DOCX_PART_MIB),
    ] {
        fs::write(
            &path,
            format!(
                "max_docx_part_mib = {written}
"
            ),
        )
        .expect("write");
        let loaded = AppConfig::load_from(&path).expect("load");
        assert_eq!(loaded.max_docx_part_mib, expected, "書いた値: {written}");
    }
}

/// 履歴記録と通知本文のスイッチを TOML から読むこと
#[test]
fn loads_privacy_flags_from_toml() {
    let dir = TempDir::new("config-privacy");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "record_history = true\nnotify_translation_text = false\n",
    )
    .expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert!(loaded.record_history);
    assert!(!loaded.notify_translation_text);
    assert!(loaded.notify_hidden);
}

/// 配色と文字サイズを TOML から読むこと
#[test]
fn loads_appearance_from_toml() {
    let dir = TempDir::new("config-appearance");
    let path = dir.join("config.toml");
    fs::write(&path, "color_scheme = \"light\"\nfont_scale = \"large\"\n").expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded.color_scheme, ColorScheme::Light);
    assert_eq!(loaded.font_scale, FontScale::Large);
}

/// 既定パスは paths モジュールと一致すること
#[test]
fn default_path_matches_paths_config_file() {
    assert_eq!(default_path(), paths::config_file());
}

/// 壊れた TOML は退避し、既定値で起動できること
#[test]
fn recover_corrupt_toml_backs_up_and_writes_defaults() {
    let dir = TempDir::new("config-corrupt");
    let path = dir.join("config.toml");
    fs::write(&path, "resident = [[[[").expect("write");
    let loaded = AppConfig::load_recovering(&path);
    assert!(loaded.persistable);
    assert_eq!(loaded.config, AppConfig::default());
    assert!(loaded.warning.is_some());
    let bak = crate::persist::sibling_backup_path(&path);
    assert!(bak.is_file());
    assert_eq!(fs::read_to_string(&bak).expect("bak"), "resident = [[[[");
    let rewritten = AppConfig::load_from(&path).expect("rewritten");
    assert_eq!(rewritten, AppConfig::default());
}

/// 退避できないときは本ファイルを書き換えないこと
#[test]
fn recover_without_backup_does_not_overwrite_or_persist() {
    let dir = TempDir::new("config-nobak");
    let path = dir.join("config.toml");
    fs::write(&path, "resident = [[[[not-toml").expect("write");
    let bak = crate::persist::sibling_backup_path(&path);
    fs::create_dir_all(&bak).expect("bak dir");
    let loaded = AppConfig::load_recovering(&path);
    assert!(!loaded.persistable);
    assert_eq!(loaded.config, AppConfig::default());
    assert_eq!(
        fs::read_to_string(&path).expect("original"),
        "resident = [[[[not-toml"
    );
}

/// 小さすぎるウィンドウ幾何は読み捨てること
#[test]
fn sanitizes_too_small_window_geometry() {
    let dir = TempDir::new("config-tiny-window");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "[window]\nx = 10\ny = 10\nwidth = 100\nheight = 80\n",
    )
    .expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(loaded.window, None);
}

/// 範囲内のウィンドウ幾何を読み戻せること
#[test]
fn loads_valid_window_geometry() {
    let dir = TempDir::new("config-window");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "[window]\nx = -80\ny = 40\nwidth = 900\nheight = 620\n",
    )
    .expect("write");
    let loaded = AppConfig::load_from(&path).expect("load");
    assert_eq!(
        loaded.window,
        Some(WindowGeometry {
            x: -80,
            y: 40,
            width: 900,
            height: 620,
        })
    );
}

/// 文字サイズの倍率が小 < 中 < 大であること
#[test]
fn font_scale_multipliers_increase() {
    assert!(FontScale::Small.multiplier() < FontScale::Medium.multiplier());
    assert!(FontScale::Medium.multiplier() < FontScale::Large.multiplier());
    assert!((FontScale::Medium.multiplier() - 1.0).abs() < f32::EPSILON);
}

/// 配色と文字サイズの表示名が段階ごとに異なること
#[test]
fn appearance_labels_are_distinct() {
    assert_eq!(ColorScheme::Dark.label(), "ダーク");
    assert_eq!(ColorScheme::Light.label(), "ライト");
    assert_eq!(FontScale::Small.label(), "小");
    assert_eq!(FontScale::Medium.label(), "中");
    assert_eq!(FontScale::Large.label(), "大");
}

/// 幾何の上限と境界値を判定すること
#[test]
fn window_geometry_sanitized_checks_bounds() {
    let base = WindowGeometry {
        x: 0,
        y: 0,
        width: MIN_WINDOW_WIDTH,
        height: MIN_WINDOW_HEIGHT,
    };
    // 最小サイズちょうどは通す
    assert_eq!(base.sanitized(), Some(base));

    // サイズ上限を超えたら捨てる
    let too_wide = WindowGeometry {
        width: MAX_WINDOW_SIZE + 1,
        ..base
    };
    assert_eq!(too_wide.sanitized(), None);
    let too_tall = WindowGeometry {
        height: MAX_WINDOW_SIZE + 1,
        ..base
    };
    assert_eq!(too_tall.sanitized(), None);

    // 位置は負方向も含めて絶対値で上限を見る
    let far_left = WindowGeometry {
        x: -MAX_WINDOW_POS_ABS - 1,
        ..base
    };
    assert_eq!(far_left.sanitized(), None);
    let edge = WindowGeometry {
        x: -MAX_WINDOW_POS_ABS,
        y: MAX_WINDOW_POS_ABS,
        ..base
    };
    assert_eq!(edge.sanitized(), Some(edge));
}

/// 保存幾何が無いか不正なら既定サイズと位置なしで起動すること
#[test]
fn viewport_falls_back_to_defaults_without_valid_geometry() {
    let mut config = AppConfig::default();
    assert_eq!(
        config.viewport_inner_size(),
        WindowGeometry::default_inner_size()
    );
    assert_eq!(config.viewport_position(), None);

    // 読み込み後に不正値が入っても起動時に使わない
    config.window = Some(WindowGeometry {
        x: 10,
        y: 10,
        width: 1,
        height: 1,
    });
    assert_eq!(
        config.viewport_inner_size(),
        WindowGeometry::default_inner_size()
    );
    assert_eq!(config.viewport_position(), None);
}

/// 有効な保存幾何をそのまま起動時のサイズと位置に使うこと
#[test]
fn viewport_uses_saved_geometry() {
    let config = AppConfig {
        window: Some(WindowGeometry {
            x: -80,
            y: 40,
            width: 900,
            height: 620,
        }),
        ..AppConfig::default()
    };
    assert_eq!(config.viewport_inner_size(), [900.0, 620.0]);
    assert_eq!(config.viewport_position(), Some([-80, 40]));
    assert_eq!(
        WindowGeometry::standard().inner_size(),
        WindowGeometry::default_inner_size()
    );
    assert!(WindowGeometry::min_inner_size()[0] <= WindowGeometry::default_inner_size()[0]);
    assert!(WindowGeometry::min_inner_size()[1] <= WindowGeometry::default_inner_size()[1]);
}

/// 保存先の決め方は省略時に同じフォルダとし、`ask` と保存先フォルダを読めること
#[test]
fn file_output_defaults_to_beside_input() {
    let config: AppConfig = toml::from_str("").expect("empty");
    assert_eq!(config.file_output, FileOutputMode::BesideInput);
    assert_eq!(config.file_output_dir, None);
    let config: AppConfig =
        toml::from_str("file_output = \"ask\"\nfile_output_dir = 'C:\\out'").expect("ask");
    assert_eq!(config.file_output, FileOutputMode::Ask);
    assert_eq!(config.file_output_dir, Some(PathBuf::from(r"C:\out")));
    assert_eq!(FileOutputMode::Ask.label(), "指定したフォルダ");
}

/// PDF の出力形式は省略時に訳したページのみとし、並べる形式を読めること
#[test]
fn file_layout_defaults_to_translated() {
    let config: AppConfig = toml::from_str("").expect("empty");
    assert_eq!(config.file_layout, FileLayout::Translated);
    let config: AppConfig = toml::from_str("file_layout = \"side-by-side\"").expect("side");
    assert_eq!(config.file_layout, FileLayout::SideBySide);
    let config: AppConfig = toml::from_str("file_layout = \"both\"").expect("both");
    assert!(config.file_layout.writes_translated());
    assert!(config.file_layout.writes_side_by_side());
    assert!(!FileLayout::Translated.writes_side_by_side());
    assert!(!FileLayout::SideBySide.writes_translated());
}
