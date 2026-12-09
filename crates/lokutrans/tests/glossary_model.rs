//! 実モデルで用語集が効くかの検証
//!
//! 用語集のプレースホルダを各系統のモデルが写すか、戻したあとに指定訳が出るかを確かめる
//! 選べるすべての系統のモデルを取得済みの環境でだけ手動で走らせる (`#[ignore]`)
//! Hy-MT3 は `llama-server.exe` も要る。テストの実行ファイルの隣には無いため、環境変数 `LOKUTRANS_LLAMA` で指す
//!
//! ```powershell
//! ./scripts/windows/fetch-llama.ps1
//! $env:LOKUTRANS_LLAMA = "$(cargo metadata --format-version 1 | ConvertFrom-Json | % target_directory)\debug\llama\llama-server.exe"
//! cargo test --test glossary_model -- --ignored --nocapture
//! ```

use std::sync::mpsc;
use std::time::{Duration, Instant};

use lokutrans::models::ModelFamily;
use lokutrans::{
    Glossary, GlossaryScope, Language, TranslationDirection, TranslatorService, models,
};

// ======================================================================
// 定数
// ======================================================================

/// 原文に含まれないときのプレースホルダの接頭辞 (`glossary.rs` の `PLACEHOLDER_PREFIXES` 先頭)
const PLACEHOLDER_PREFIX: &str = "zxq";
/// 1 件の翻訳を待つ上限
const TRANSLATE_TIMEOUT: Duration = Duration::from_mins(3);
/// 完了待ちの間隔
const POLL_INTERVAL: Duration = Duration::from_millis(20);

// ======================================================================
// 検証ケース
// ======================================================================

/// 用語集の 1 ケース
struct Case {
    /// 翻訳方向
    direction: TranslationDirection,
    /// 原文
    text: &'static str,
    /// 用語集 (元, 訳, 範囲)
    entries: &'static [(&'static str, &'static str, GlossaryScope)],
    /// 最終結果に含まれるべき訳語
    expected: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        direction: TranslationDirection::EnJa,
        text: "OpenAI released a new model today.",
        entries: &[("OpenAI", "オープンAI社", GlossaryScope::EnJa)],
        expected: &["オープンAI社"],
    },
    Case {
        direction: TranslationDirection::EnJa,
        text: "We deploy the service on Kubernetes every week.",
        entries: &[("Kubernetes", "クバネテス", GlossaryScope::EnJa)],
        expected: &["クバネテス"],
    },
    Case {
        direction: TranslationDirection::EnJa,
        text: "Lokutrans translates text offline. Lokutrans never sends your text to the cloud.",
        entries: &[("Lokutrans", "ロクトランス", GlossaryScope::Both)],
        expected: &["ロクトランス"],
    },
    Case {
        direction: TranslationDirection::EnJa,
        text: "Alice met Bob at the station in the morning.",
        entries: &[
            ("Alice", "亜里砂", GlossaryScope::EnJa),
            ("Bob", "母武", GlossaryScope::EnJa),
        ],
        expected: &["亜里砂", "母武"],
    },
    Case {
        direction: TranslationDirection::EnJa,
        text: "Please contact the support team at Microsoft.",
        entries: &[("Microsoft", "マイクロソフト社", GlossaryScope::EnJa)],
        expected: &["マイクロソフト社"],
    },
    Case {
        direction: TranslationDirection::JaEn,
        text: "経済産業省は新しい方針を発表した。",
        entries: &[("経済産業省", "METI", GlossaryScope::JaEn)],
        expected: &["METI"],
    },
    Case {
        direction: TranslationDirection::JaEn,
        text: "ロクトランスはローカルで動く翻訳アプリだ。",
        entries: &[("Lokutrans", "ロクトランス", GlossaryScope::Both)],
        expected: &["Lokutrans"],
    },
    Case {
        direction: TranslationDirection::JaEn,
        text: "東京ビッグサイトで展示会が開かれた。来場者は多かった。",
        entries: &[("Tokyo Big Sight", "東京ビッグサイト", GlossaryScope::Both)],
        expected: &["Tokyo Big Sight"],
    },
    Case {
        direction: TranslationDirection::JaEn,
        text: "山田さんは鈴木さんと会議室で話した。",
        entries: &[
            ("山田", "Yamada-san", GlossaryScope::JaEn),
            ("鈴木", "Suzuki-san", GlossaryScope::JaEn),
        ],
        expected: &["Yamada-san", "Suzuki-san"],
    },
];

/// 英語・日本語以外の組の 1 ケース (Hy-MT3 だけが訳せる)
struct PairCase {
    /// 原文の言語
    source: Language,
    /// 訳文の言語
    target: Language,
    /// 原文
    text: &'static str,
    /// 用語集 (元, 訳, 元の言語, 訳の言語, 両方向か)
    entries: &'static [(&'static str, &'static str, Language, Language, bool)],
    /// 最終結果に含まれるべき訳語
    expected: &'static [&'static str],
}

const PAIR_CASES: &[PairCase] = &[
    PairCase {
        source: Language::Fr,
        target: Language::Ja,
        text: "Lokutrans traduit le texte sans connexion à Internet.",
        entries: &[(
            "Lokutrans",
            "ロクトランス",
            Language::Fr,
            Language::Ja,
            false,
        )],
        expected: &["ロクトランス"],
    },
    PairCase {
        source: Language::De,
        target: Language::En,
        text: "Wir haben das Projekt Kirschblüte gestern abgeschlossen.",
        entries: &[(
            "Kirschblüte",
            "Project Sakura",
            Language::De,
            Language::En,
            false,
        )],
        expected: &["Project Sakura"],
    },
    PairCase {
        source: Language::Ja,
        target: Language::ZhHans,
        text: "ロクトランスはローカルで動く翻訳アプリだ。",
        entries: &[(
            "Lokutrans",
            "ロクトランス",
            Language::En,
            Language::Ja,
            true,
        )],
        expected: &[],
    },
    PairCase {
        source: Language::Ja,
        target: Language::Ko,
        text: "山田さんは会議室で話した。",
        entries: &[("山田", "야마다", Language::Ja, Language::Ko, true)],
        expected: &["야마다"],
    },
];

// ======================================================================
// テスト
// ======================================================================

/// `FuguMT` で用語集の訳語が最終結果に出て、プレースホルダが残らないこと
///
/// 各ケースの原文・退避後・結果を表示する (`--nocapture` で確認)
#[test]
#[ignore = "取得済みの実モデルが要る。`-- --ignored` で手動実行する"]
fn glossary_terms_survive_fugumt() {
    check_glossary_cases(ModelFamily::FuguMt);
}

/// `quickmt` で用語集の訳語が最終結果に出て、プレースホルダが残らないこと
///
/// 各ケースの原文・退避後・結果を表示する (`--nocapture` で確認)
#[test]
#[ignore = "取得済みの実モデルが要る。`-- --ignored` で手動実行する"]
fn glossary_terms_survive_quickmt() {
    check_glossary_cases(ModelFamily::QuickMt);
}

/// Hy-MT3 で用語集の訳語が最終結果に出て、プレースホルダが残らないこと
///
/// 各ケースの原文・退避後・結果を表示する (`--nocapture` で確認)
#[test]
#[ignore = "取得済みの実モデルと llama-server.exe が要る。`-- --ignored` で手動実行する"]
fn glossary_terms_survive_hy_mt3() {
    check_glossary_cases(ModelFamily::HyMt3);
}

/// Hy-MT3 で英語・日本語以外の組の用語集が効き、プレースホルダが残らないこと
///
/// 組の違う用語 (英日の用語を日中で訳す) は当てないことも確かめる
#[test]
#[ignore = "取得済みの実モデルと llama-server.exe が要る。`-- --ignored` で手動実行する"]
fn glossary_terms_survive_hy_mt3_language_pairs() {
    require_local_models(ModelFamily::HyMt3);
    let (events, _events_rx) = mpsc::channel();
    let service = TranslatorService::start(true, events, || {})
        .unwrap_or_else(|err| panic!("翻訳エンジンの起動に失敗: {err}"));
    service.set_model(ModelFamily::HyMt3);

    let mut failures = Vec::new();
    for (index, case) in PAIR_CASES.iter().enumerate() {
        let direction =
            TranslationDirection::between(case.source, case.target).expect("違う言語の組");
        let mut glossary = Glossary::default();
        for (source, target, source_language, target_language, both) in case.entries {
            glossary
                .add_between(source, target, *source_language, *target_language, *both)
                .unwrap_or_else(|error| panic!("用語の追加 ({source}): {}", error.message()));
        }
        let (protected, restore) = glossary.protect(case.text, direction);
        // 期待する訳語が無いケースは、組の違う用語を当てないことを見る
        assert_eq!(
            restore.count() > 0,
            !case.expected.is_empty(),
            "ケース {index}: 用語の当たり方が想定と違う"
        );

        let restored = translate(&service, case.text, direction, glossary);
        let missing: Vec<&str> = case
            .expected
            .iter()
            .copied()
            .filter(|term| !restored.contains(term))
            .collect();
        let stray = restored
            .to_ascii_lowercase()
            .replace(' ', "")
            .contains(PLACEHOLDER_PREFIX);
        let ok = missing.is_empty() && !stray;
        println!(
            "[{}] Hy-MT3 {index} {direction}\n  原文: {}\n  退避: {protected}\n  結果: {restored}",
            if ok { "OK" } else { "NG" },
            case.text,
        );
        if !ok {
            failures.push(format!(
                "ケース {index} ({}): 欠けた訳語 {missing:?}, 残ったプレースホルダ {stray}",
                case.text
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "Hy-MT3: 用語集が効かなかった組:\n{}",
        failures.join("\n")
    );
}

// ======================================================================
// 補助
// ======================================================================

/// 指定の系統で全ケースを訳し、指定訳が出ないケースがあれば失敗する
fn check_glossary_cases(family: ModelFamily) {
    require_local_models(family);
    let (events, _events_rx) = mpsc::channel();
    let service = TranslatorService::start(true, events, || {})
        .unwrap_or_else(|err| panic!("翻訳エンジンの起動に失敗: {err}"));
    service.set_model(family);

    let mut failures = Vec::new();
    for (index, case) in CASES.iter().enumerate() {
        // 原文に接頭辞があると別の候補になり、残りの判定が効かなくなる
        assert!(
            !case.text.to_ascii_lowercase().contains(PLACEHOLDER_PREFIX),
            "ケース {index}: 原文にプレースホルダの接頭辞を含めない"
        );
        let glossary = glossary_of(case.entries);
        // 実際の退避と復元はエンジンが文ごとに行う。ここでは当たりの確認と表示だけに使う
        let (protected, restore) = glossary.protect(case.text, case.direction);
        assert!(
            restore.count() > 0,
            "ケース {index}: 用語が原文に当たっていない"
        );

        let restored = translate(&service, case.text, case.direction, glossary);

        // 指定訳がすべて出て、プレースホルダの崩れも残っていないこと
        let missing: Vec<&str> = case
            .expected
            .iter()
            .copied()
            .filter(|term| !restored.contains(term))
            .collect();
        let stray = restored
            .to_ascii_lowercase()
            .replace(' ', "")
            .contains(PLACEHOLDER_PREFIX);
        let ok = missing.is_empty() && !stray;

        println!(
            "[{}] {} {index} {}\n  原文: {}\n  退避: {protected}\n  結果: {restored}",
            if ok { "OK" } else { "NG" },
            family.label(),
            case.direction,
            case.text,
        );
        if !ok {
            failures.push(format!(
                "ケース {index} ({}): 欠けた訳語 {missing:?}, 残ったプレースホルダ {stray}",
                case.text
            ));
        }
    }

    println!(
        "{}: 用語集が効いたケース: {}/{}",
        family.label(),
        CASES.len() - failures.len(),
        CASES.len()
    );
    assert!(
        failures.is_empty(),
        "{}: 用語集が効かなかったケース:\n{}",
        family.label(),
        failures.join("\n")
    );
}

/// 指定の系統で両方向のモデルが取得済みでなければ止める (テストからは取得しない)
fn require_local_models(family: ModelFamily) {
    for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
        assert!(
            !models::needs_hub_fetch(family, direction),
            "{} の {direction} のモデルが未取得または固定版と違う: {}。この場所へ用意してから実行する (`cargo run` でそのモデルを選んで一度その方向を訳すか、製品版の models フォルダから同じフォルダをコピーする)",
            family.label(),
            models::local_model_dir(family, direction).display()
        );
    }
}

fn glossary_of(entries: &[(&str, &str, GlossaryScope)]) -> Glossary {
    let mut glossary = Glossary::default();
    for (source, target, scope) in entries {
        glossary
            .add(source, target, *scope)
            .unwrap_or_else(|error| panic!("用語の追加 ({source}): {}", error.message()));
    }
    glossary
}

/// 方向を固定し、用語集を適用して訳し、完了まで待つ
fn translate(
    service: &TranslatorService,
    text: &str,
    direction: TranslationDirection,
    glossary: Glossary,
) -> String {
    let job = service.translate_with_glossary(text.to_owned(), direction.as_mode(), glossary);
    let started = Instant::now();
    loop {
        match job.try_recv() {
            Ok(result) => {
                return result
                    .unwrap_or_else(|err| panic!("翻訳に失敗: {err}"))
                    .text;
            }
            Err(mpsc::TryRecvError::Empty) => {
                assert!(
                    started.elapsed() < TRANSLATE_TIMEOUT,
                    "翻訳がタイムアウトした: {text}"
                );
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(mpsc::TryRecvError::Disconnected) => panic!("翻訳スレッドが止まった"),
        }
    }
}
