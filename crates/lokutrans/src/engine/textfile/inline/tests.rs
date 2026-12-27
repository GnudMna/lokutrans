//! `inline` のテスト

use super::*;

fn markdown(source: &str) -> Protected {
    protect(source, TextFormat::Markdown, &HashSet::new())
}

/// 退避した範囲の元の文字列を順に返す
fn originals(protected: &Protected) -> Vec<&str> {
    protected
        .spans
        .iter()
        .map(|span| span.original.as_str())
        .collect()
}

/// 退避後の文字列のプレースホルダをそのまま写した訳を、元へ戻せること
fn roundtrip(source: &str) -> String {
    let protected = markdown(source);
    protected.restore(protected.text()).expect("restore")
}

/// インラインコードを丸ごと退避し、バッククォートの数が違う区切りは別物とすること
#[test]
fn protects_inline_code() {
    let protected = markdown("Run `cargo build` and ``a ` b`` now.");
    assert_eq!(originals(&protected), vec!["`cargo build`", "``a ` b``"]);
    assert!(protected.has_text());
    // 閉じていないバッククォートは記法とみなさない
    assert_eq!(markdown("It costs 5 ` today").spans, []);
}

/// 閉じ位置は、同じ長さの次の連なりとし、長さが違う連なりは飛ばすこと
#[test]
fn code_span_end_matches_same_length_run() {
    let source = "`a``b`` c` ```d";
    let runs = BacktickRuns::new(source.as_bytes());
    assert_eq!(runs.code_span_end(0), Some(10));
    assert_eq!(runs.code_span_end(2), Some(7));
    // 閉じる連なりが無ければ記法とみなさない
    assert_eq!(runs.code_span_end(11), None);
}

/// 閉じていないバッククォートが大量にあっても、現実的な時間で終えること
#[test]
fn many_unclosed_backticks_stay_linear() {
    // 長さがすべて違う連なりは、同じ長さの閉じが無い
    let mut source = String::new();
    for length in 1..=300 {
        source.push_str(&"`".repeat(length));
        source.push_str(" word ");
    }
    let started = std::time::Instant::now();
    let protected = markdown(&source);
    assert_eq!(protected.spans, []);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));

    // 長い連なりは、途中のどの位置から始めても閉じが無い
    let long_run = format!("{} word", "`".repeat(50_000));
    let started = std::time::Instant::now();
    let protected = markdown(&long_run);
    assert_eq!(protected.spans, []);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

/// リンクと画像は、文字列を訳せるように残し、リンク先だけを退避すること
#[test]
fn protects_link_destinations_but_keeps_text() {
    let protected =
        markdown("See [the guide](https://example.com/a_(b) \"Title\") and ![logo](img/a.png).");
    assert_eq!(
        originals(&protected),
        vec!["https://example.com/a_(b) \"Title\"", "img/a.png"]
    );
    assert!(protected.text().contains("[the guide](Zxqa)"));
    assert!(protected.text().contains("![logo](Zxqb)"));
}

/// 参照リンクの名前・脚注の参照・定義のある名前を退避すること
#[test]
fn protects_references_and_footnotes() {
    let labels: HashSet<String> = ["docs".to_owned()].into_iter().collect();
    let protected = protect(
        "Read [the text][docs] and [docs] again[^1].",
        TextFormat::Markdown,
        &labels,
    );
    assert_eq!(originals(&protected), vec!["[docs]", "[docs]", "[^1]"]);
    // 定義の無い角括弧は本文として訳す
    assert_eq!(markdown("An [aside] here").spans, []);
}

/// インライン HTML と自動リンクを退避し、比較の `<` は退避しないこと
#[test]
fn protects_inline_html_but_not_comparisons() {
    let protected = markdown("Press <b>Ctrl</b> or <https://example.com>.");
    assert_eq!(
        originals(&protected),
        vec!["<b>", "</b>", "<https://example.com>"]
    );
    assert_eq!(markdown("if a < b and c > d").spans, []);
}

/// URL は末尾の句読点と対にならない閉じ括弧を含めず、プレーンテキストでも退避すること
#[test]
fn protects_urls_without_trailing_punctuation() {
    let plain = protect(
        "Visit https://example.com/path?q=1, or (see http://a.example/x).",
        TextFormat::Plain,
        &HashSet::new(),
    );
    assert_eq!(
        originals(&plain),
        vec!["https://example.com/path?q=1", "http://a.example/x"]
    );
    // プレーンテキストでは Markdown の記法を退避しない
    let plain = protect("Use `x` here", TextFormat::Plain, &HashSet::new());
    assert_eq!(plain.spans, []);
    // 日本語が続く URL は、日本語の手前までとする
    let ja = markdown("詳細は https://example.com/docsを参照");
    assert_eq!(originals(&ja), vec!["https://example.com/docs"]);
}

/// 退避した部分以外に訳す文字が無ければ、訳す対象にしないこと
#[test]
fn detects_segments_without_translatable_text() {
    assert!(!markdown("`code`").has_text());
    assert!(!markdown("<br> `x` ---").has_text());
    assert!(markdown("`code` is fast").has_text());
}

/// 退避した記法を元の位置へそのまま戻すこと
#[test]
fn restores_original_spans() {
    for source in [
        "Run `cargo build` now.",
        "See [guide](https://example.com/a) and ![x](a.png).",
        "- [ ] Task with [^note] and <br> tag",
        "Press <kbd>Ctrl</kbd>+<kbd>C</kbd> and `a` / `b`.",
    ] {
        assert_eq!(roundtrip(source), source);
    }
}

/// 英数字に接する記法は空白で区切って退避し、戻すときに空白を取り除くこと
#[test]
fn pads_spans_next_to_words_and_removes_padding() {
    let protected = markdown("Press <b>Ctrl</b>s");
    assert_eq!(protected.text(), "Press Zxqa Ctrl Zxqb s");
    assert_eq!(
        protected.restore(protected.text()).as_deref(),
        Some("Press <b>Ctrl</b>s")
    );
}

/// リンクの `[` が落ちた訳は補い、宛先や名前の前の余計な空白を詰めること
#[test]
fn repairs_links_damaged_by_the_model() {
    let labels: HashSet<String> = ["docs".to_owned()].into_iter().collect();
    let source = "Install [Rust](https://www.rust-lang.org/) first. See [the guide][docs].";
    let protected = protect(source, TextFormat::Markdown, &labels);
    assert_eq!(
        protected.text(),
        "Install [Rust](Zxqa) first. See [the guide]Zxqb."
    );
    // 先頭の `[` が落ち、宛先と名前の前に空白が入った訳
    let restored = protected
        .restore("1. Rust](Zxqa)を先にインストール。[ガイド] Zxqb を参照。")
        .expect("repair");
    assert_eq!(
        restored,
        "1. [Rust](https://www.rust-lang.org/)を先にインストール。[ガイド][docs] を参照。"
    );
    let restored = protected
        .restore("[Rust] ( Zxqa )を先に。[ガイド]Zxqb")
        .expect("tighten");
    assert_eq!(
        restored,
        "[Rust](https://www.rust-lang.org/)を先に。[ガイド][docs]"
    );
    // 括弧を整えられない訳は戻さない
    assert_eq!(protected.restore("Rust] Zxqa [x Zxqb"), None);
}

/// 大文字小文字や空白の揺れを許し、訳した語順で戻すこと
#[test]
fn restores_in_translated_word_order() {
    let protected = markdown("Use `a` with `b`.");
    let restored = protected
        .restore("ZXQB と z x q a を使う。")
        .expect("restore");
    assert_eq!(restored, "`b` と `a` を使う。");
}

/// プレースホルダが消えた訳は戻せないこと
#[test]
fn restore_fails_when_a_placeholder_is_missing() {
    let protected = markdown("Use `a` with `b`.");
    assert_eq!(protected.restore("Zxqa を使う。"), None);
    // 退避が無ければ訳をそのまま返す
    assert_eq!(
        markdown("Plain.").restore("素朴。").as_deref(),
        Some("素朴。")
    );
}

/// 1 文字だけ崩れたプレースホルダも元の記法へ戻すこと
///
/// 正しい綴りで見つからなかったものに限って当てる
#[test]
fn restores_near_spelling_of_missing_placeholder() {
    let protected = markdown("Use `a` with `b`.");
    assert_eq!(
        protected.restore("Xxqa と Zxqb を使う。").as_deref(),
        Some("`a` と `b` を使う。")
    );
    // 2 文字以上違う綴りは当てない
    assert_eq!(protected.restore("Xyqa と Zxqb を使う。"), None);
    // 崩れた綴りが 2 つとも同じ側に寄るときは、取り違えを避けて戻さない
    assert_eq!(protected.restore("Zxqx と Zxqy を使う。"), None);
    // リンクの宛先も、前の空白を詰めて戻す
    assert_eq!(
        markdown("[Rust](https://www.rust-lang.org/)")
            .restore("[Rust] ( Zxpa )")
            .as_deref(),
        Some("[Rust](https://www.rust-lang.org/)")
    );
}

/// コードを表すタグは中身ごと、記号だけを挟んで並ぶ退避箇所は 1 つにまとめること
#[test]
fn merges_code_elements_and_close_spans() {
    let protected = markdown("Press <kbd>Ctrl</kbd>+<kbd>C</kbd> to stop, or `a` `b` / `c`.");
    assert_eq!(
        originals(&protected),
        vec!["<kbd>Ctrl</kbd>+<kbd>C</kbd>", "`a` `b` / `c`"]
    );
    // 閉じていないタグは、タグ 1 つだけを退避する
    assert_eq!(originals(&markdown("Open <kbd>Ctrl now")), vec!["<kbd>"]);
    // 文字を挟む退避箇所は別々のまま
    assert_eq!(originals(&markdown("Use `a` or `b`.")).len(), 2);
}

fn subtitle(source: &str) -> Protected {
    protect(source, TextFormat::Subtitle, &HashSet::new())
}

/// 字幕では装飾のタグ・位置指定・文字参照を退避し、閉じない `<` や `&` は訳す文字として残すこと
#[test]
fn protects_subtitle_markup_but_not_plain_symbols() {
    let protected = subtitle("Tom &amp; <i>Jerry</i> {\\an8} said <00:01.500> hi");
    assert_eq!(
        originals(&protected),
        // 空白だけを挟んで並ぶ退避箇所は 1 つにまとまる
        vec!["&amp; <i>", "</i> {\\an8}", "<00:01.500>"]
    );
    let plain = subtitle("I <3 you & me, {not a tag}");
    assert_eq!(plain.spans, []);
}

/// 字幕の退避後の文字列を写した訳を、元へ戻せること
#[test]
fn subtitle_markup_round_trips() {
    let source = "<c.yellow>Hello</c> <v Bob>there &lt;you&gt;";
    let protected = subtitle(source);
    assert_eq!(protected.restore(protected.text()).as_deref(), Some(source));
}

/// `www.` で始まる URL とメールアドレスを退避すること
#[test]
fn protects_www_urls_and_emails() {
    let protected = markdown("Visit www.example.com. Mail <a@example.com> or b@example.com.");
    assert_eq!(
        originals(&protected),
        vec!["www.example.com", "<a@example.com>", "b@example.com"]
    );
}
