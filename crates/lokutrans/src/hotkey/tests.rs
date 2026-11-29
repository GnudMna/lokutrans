//! `hotkey` のテスト

use super::*;

/// 既定の表示が利用者向けドキュメント (docs/user/usage.md) のショートカットと一致すること
#[test]
fn default_labels_match_user_docs() {
    assert_eq!(HotkeySpec::translate_default().to_string(), "Ctrl+Alt+T");
    assert_eq!(HotkeySpec::open_default().to_string(), "Ctrl+Alt+W");
    assert_eq!(HotkeySpec::quit_default().to_string(), "Ctrl+Alt+Q");
}

/// 表示文字列を読み戻せること
#[test]
fn parse_roundtrip_pretty_label() {
    let spec: HotkeySpec = "Ctrl+Alt+T".parse().expect("parse");
    assert!(spec.ctrl && spec.alt && !spec.shift && !spec.win);
    assert_eq!(spec.key, HotkeyKey::T);
    assert_eq!(spec.to_string(), "Ctrl+Alt+T");
}

/// 大小文字や `KeyT` 形式を受け付けること
#[test]
fn parse_accepts_aliases() {
    let spec: HotkeySpec = "control+alt+KeyT".parse().expect("parse");
    assert_eq!(spec, HotkeySpec::translate_default());
    let f12: HotkeySpec = "F12".parse().expect("f12");
    assert!(f12.is_valid_global());
    assert_eq!(f12.key, HotkeyKey::F12);
}

/// 文字キー単体はグローバル登録対象外とすること
#[test]
fn letter_without_modifier_is_not_valid_global() {
    let spec: HotkeySpec = "T".parse().expect("parse");
    assert!(!spec.is_valid_global());
    let with_ctrl: HotkeySpec = "Ctrl+T".parse().expect("parse");
    assert!(with_ctrl.is_valid_global());
}

/// 衝突する割り当てを検出すること
#[test]
fn duplicate_pair_detects_same_shortcut() {
    let mut config = HotkeyConfig::default();
    assert!(config.duplicate_pair().is_none());
    config.open = config.translate;
    assert_eq!(
        config.duplicate_pair(),
        Some(("クリップボード翻訳", "翻訳ウィンドウ"))
    );
    config.sanitize();
    assert_eq!(config, HotkeyConfig::default());
}

/// `HotKey` へ変換した ID が修飾とキーから一意になること
#[test]
fn to_hotkey_ids_differ_per_binding() {
    let translate = HotkeySpec::translate_default().to_hotkey();
    let open = HotkeySpec::open_default().to_hotkey();
    assert_ne!(translate.id(), open.id());
}

/// 修飾以外の全キー
///
/// バリアントを足したら `as_str` / `from_token` / `to_code` と合わせてここへも足す
const ALL_KEYS: [HotkeyKey; 74] = [
    HotkeyKey::A,
    HotkeyKey::B,
    HotkeyKey::C,
    HotkeyKey::D,
    HotkeyKey::E,
    HotkeyKey::F,
    HotkeyKey::G,
    HotkeyKey::H,
    HotkeyKey::I,
    HotkeyKey::J,
    HotkeyKey::K,
    HotkeyKey::L,
    HotkeyKey::M,
    HotkeyKey::N,
    HotkeyKey::O,
    HotkeyKey::P,
    HotkeyKey::Q,
    HotkeyKey::R,
    HotkeyKey::S,
    HotkeyKey::T,
    HotkeyKey::U,
    HotkeyKey::V,
    HotkeyKey::W,
    HotkeyKey::X,
    HotkeyKey::Y,
    HotkeyKey::Z,
    HotkeyKey::Digit0,
    HotkeyKey::Digit1,
    HotkeyKey::Digit2,
    HotkeyKey::Digit3,
    HotkeyKey::Digit4,
    HotkeyKey::Digit5,
    HotkeyKey::Digit6,
    HotkeyKey::Digit7,
    HotkeyKey::Digit8,
    HotkeyKey::Digit9,
    HotkeyKey::F1,
    HotkeyKey::F2,
    HotkeyKey::F3,
    HotkeyKey::F4,
    HotkeyKey::F5,
    HotkeyKey::F6,
    HotkeyKey::F7,
    HotkeyKey::F8,
    HotkeyKey::F9,
    HotkeyKey::F10,
    HotkeyKey::F11,
    HotkeyKey::F12,
    HotkeyKey::Space,
    HotkeyKey::Tab,
    HotkeyKey::Enter,
    HotkeyKey::Escape,
    HotkeyKey::Backspace,
    HotkeyKey::Delete,
    HotkeyKey::Insert,
    HotkeyKey::Home,
    HotkeyKey::End,
    HotkeyKey::PageUp,
    HotkeyKey::PageDown,
    HotkeyKey::ArrowUp,
    HotkeyKey::ArrowDown,
    HotkeyKey::ArrowLeft,
    HotkeyKey::ArrowRight,
    HotkeyKey::Minus,
    HotkeyKey::Equal,
    HotkeyKey::Comma,
    HotkeyKey::Period,
    HotkeyKey::Slash,
    HotkeyKey::Semicolon,
    HotkeyKey::Quote,
    HotkeyKey::BracketLeft,
    HotkeyKey::BracketRight,
    HotkeyKey::Backslash,
    HotkeyKey::Backquote,
];

/// 全キーで表示文字列を読み戻すと同じキーになること
#[test]
fn every_key_roundtrips_through_display() {
    for key in ALL_KEYS {
        // キー単体の表示名から読み戻す
        assert_eq!(HotkeyKey::from_token(key.as_str()), Ok(key), "{key:?}");

        // 修飾付きの表示文字列でも同じキーになる
        let spec = HotkeySpec {
            ctrl: true,
            alt: false,
            shift: true,
            win: false,
            key,
        };
        let parsed: HotkeySpec = spec.to_string().parse().expect("parse");
        assert_eq!(parsed, spec, "{spec}");
    }
}

/// キーごとに表示名と登録コードが重複しないこと
#[test]
fn every_key_has_unique_label_and_code() {
    let mut labels = std::collections::HashSet::new();
    let mut codes = std::collections::HashSet::new();
    for key in ALL_KEYS {
        assert!(labels.insert(key.as_str()), "duplicate label {key:?}");
        assert!(
            codes.insert(format!("{:?}", key.to_code())),
            "duplicate code {key:?}"
        );
    }
}

/// ファンクションキーだけを修飾なしで登録可能とすること
#[test]
fn only_function_keys_are_valid_without_modifier() {
    for key in ALL_KEYS {
        let bare = HotkeySpec {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key,
        };
        let is_function = key.as_str().starts_with('F') && key.as_str().len() > 1;
        assert_eq!(bare.is_valid_global(), is_function, "{key:?}");

        // Shift だけでは誤爆防止にならない
        let shift_only = HotkeySpec {
            shift: true,
            ..bare
        };
        assert_eq!(shift_only.is_valid_global(), is_function, "{key:?}");
    }
}

/// Ctrl / Alt / Win のいずれかがあれば文字キーも登録可能とすること
#[test]
fn any_primary_modifier_makes_letter_valid() {
    let bare = HotkeySpec {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: HotkeyKey::K,
    };
    assert!(HotkeySpec { ctrl: true, ..bare }.is_valid_global());
    assert!(HotkeySpec { alt: true, ..bare }.is_valid_global());
    assert!(HotkeySpec { win: true, ..bare }.is_valid_global());
}

/// 修飾の別名と区切りの空白を受け付けること
#[test]
fn parse_accepts_modifier_aliases_and_whitespace() {
    let spec: HotkeySpec = " option + Command + shift + del ".parse().expect("parse");
    assert_eq!(
        spec,
        HotkeySpec {
            ctrl: false,
            alt: true,
            shift: true,
            win: true,
            key: HotkeyKey::Delete,
        }
    );
    assert_eq!(spec.to_string(), "Alt+Shift+Win+Delete");

    // 数字キーとテンキー表記、記号の別名
    let digit: HotkeySpec = "Ctrl+Num7".parse().expect("num");
    assert_eq!(digit.key, HotkeyKey::Digit7);
    let tick: HotkeySpec = "Alt+backtick".parse().expect("backtick");
    assert_eq!(tick.key, HotkeyKey::Backquote);
    let page: HotkeySpec = "Ctrl+PgDn".parse().expect("pgdn");
    assert_eq!(page.key, HotkeyKey::PageDown);
}

/// 空・キー無し・キー複数・未知キーを理由付きで拒否すること
#[test]
fn parse_rejects_malformed_input() {
    assert_eq!(
        "".parse::<HotkeySpec>(),
        Err("ホットキーが空です".to_owned())
    );
    assert_eq!(
        " + + ".parse::<HotkeySpec>(),
        Err("ホットキーが空です".to_owned())
    );
    assert_eq!(
        "Ctrl+Alt".parse::<HotkeySpec>(),
        Err("キーが指定されていません: Ctrl+Alt".to_owned())
    );
    assert_eq!(
        "Ctrl+A+B".parse::<HotkeySpec>(),
        Err("ホットキーの形式が不正です: Ctrl+A+B".to_owned())
    );
    assert_eq!(
        "Ctrl+F13".parse::<HotkeySpec>(),
        Err("未対応のキーです: F13".to_owned())
    );
}

/// 修飾の有無が `HotKey` の修飾フラグへそのまま写ること
#[test]
fn to_hotkey_maps_each_modifier() {
    let base = HotkeySpec {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: HotkeyKey::F5,
    };
    let cases = [
        (base, Modifiers::empty()),
        (HotkeySpec { ctrl: true, ..base }, Modifiers::CONTROL),
        (HotkeySpec { alt: true, ..base }, Modifiers::ALT),
        (
            HotkeySpec {
                shift: true,
                ..base
            },
            Modifiers::SHIFT,
        ),
        (HotkeySpec { win: true, ..base }, Modifiers::META),
    ];
    for (spec, mods) in cases {
        assert_eq!(
            spec.to_hotkey(),
            HotKey::new(Some(mods), Code::F5),
            "{spec}"
        );
    }
}

/// 3 通りの衝突をそれぞれの操作名で報告すること
#[test]
fn duplicate_pair_reports_each_combination() {
    let defaults = HotkeyConfig::default();
    let translate_quit = HotkeyConfig {
        quit: defaults.translate,
        ..defaults
    };
    assert_eq!(
        translate_quit.duplicate_pair(),
        Some(("クリップボード翻訳", "終了"))
    );
    let open_quit = HotkeyConfig {
        quit: defaults.open,
        ..defaults
    };
    assert_eq!(open_quit.duplicate_pair(), Some(("翻訳ウィンドウ", "終了")));
}

/// 不正な割り当てだけを既定へ戻し、他は残すこと
#[test]
fn sanitize_resets_only_invalid_slots() {
    let custom: HotkeySpec = "Ctrl+Shift+K".parse().expect("custom");
    let mut config = HotkeyConfig {
        translate: custom,
        open: "W".parse().expect("bare"),
        quit: "Q".parse().expect("bare"),
    };
    config.sanitize();
    assert_eq!(config.translate, custom);
    assert_eq!(config.open, HotkeySpec::open_default());
    assert_eq!(config.quit, HotkeySpec::quit_default());
}

/// 既定へ戻した結果が残りの割り当てと衝突したら全体を既定へ戻すこと
#[test]
fn sanitize_falls_back_to_defaults_when_reset_collides() {
    let mut config = HotkeyConfig {
        translate: HotkeySpec::open_default(),
        open: "W".parse().expect("bare"),
        quit: HotkeySpec::quit_default(),
    };
    config.sanitize();
    assert_eq!(config, HotkeyConfig::default());
}

/// TOML 上では表示文字列として読み書きし、欠けた項目は既定で補うこと
#[test]
fn serde_uses_display_strings_and_defaults() {
    let config = HotkeyConfig {
        translate: "Ctrl+Shift+T".parse().expect("translate"),
        ..HotkeyConfig::default()
    };
    let text = toml::to_string(&config).expect("serialize");
    assert!(text.contains("translate = \"Ctrl+Shift+T\""), "{text}");
    let back: HotkeyConfig = toml::from_str(&text).expect("deserialize");
    assert_eq!(back, config);

    // 欠けた項目は既定値
    let partial: HotkeyConfig = toml::from_str("open = \"F9\"\n").expect("partial");
    assert_eq!(partial.translate, HotkeySpec::translate_default());
    assert_eq!(partial.open.key, HotkeyKey::F9);
    assert_eq!(partial.quit, HotkeySpec::quit_default());

    // 解釈できない文字列はエラー
    assert!(toml::from_str::<HotkeyConfig>("open = \"Ctrl+\"\n").is_err());
}
