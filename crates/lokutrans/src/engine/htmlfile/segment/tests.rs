//! `segment` のテスト

use super::super::dom::{Page, Syntax};
use super::*;
use crate::glossary::near_placeholder_at;

/// 文書の訳す文字列を集める
fn texts(html: &str) -> Vec<String> {
    let page = Page::parse(html, Syntax::Html);
    collect(page.document())
        .iter()
        .map(|unit| unit.text().to_owned())
        .collect()
}

/// 訳文の対応表で文書を訳し、`<body>` の中身と結果を返す
///
/// 語句ごとの訳し直しに回った単位は、`answer` で語句を訳して書き戻す
fn translate(html: &str, answer: impl Fn(&str) -> String) -> (String, Vec<Outcome>) {
    let page = Page::parse(html, Syntax::Html);
    let units = collect(page.document());
    let outcomes: Vec<Outcome> = units
        .iter()
        .map(|unit| match unit.apply(&answer(unit.text())) {
            Outcome::Retry => {
                let texts: Vec<String> =
                    unit.retry_texts().iter().map(|text| answer(text)).collect();
                unit.apply_retry(&texts)
            }
            outcome => outcome,
        })
        .collect();
    let out = page.serialize();
    let start = out.find("<body>").map_or(0, |at| at + "<body>".len());
    let end = out.rfind("</body>").unwrap_or(out.len());
    (out[start..end].to_owned(), outcomes)
}

/// ブロック要素ごとに段落を分け、空白を詰めること
#[test]
fn collects_blocks_and_collapses_whitespace() {
    let html = "<h1>Title</h1><div>Intro\n   text<p>Para one.</p>tail</div><pre>code</pre><title>t</title>";
    assert_eq!(texts(html), ["Title", "Intro text", "tail", "Para one."]);
}

/// インライン要素のタグを 1 つのプレースホルダにまとめ、外側を包むタグは外すこと
#[test]
fn inline_tags_become_placeholders() {
    assert_eq!(
        texts("<p>Click <a href=\"x\"><b>here</b></a> now.</p>"),
        ["Click Zxqa here Zxqb now."]
    );
    assert_eq!(
        texts("<li><a href=\"x\">Whole link</a></li>"),
        ["Whole link"]
    );
    assert_eq!(texts("<p>Run <code>make</code></p>"), ["Run Zxqa"]);
    assert_eq!(texts("<p><img src=\"a.png\"> Caption<br></p>"), ["Caption"]);
}

/// 訳さない要素・属性の指定と URL を残すこと
#[test]
fn keeps_untranslatable_parts() {
    let html = concat!(
        "<p translate=\"no\">Brand</p><p>See <span class=\"x notranslate\">Name</span> at https://example.com/a.</p>",
        "<script>var a = 'text';</script><style>p { color: red }</style>"
    );
    assert_eq!(texts(html), ["See Zxqa at Zxqb."]);
}

/// 決められた属性だけを訳すこと
#[test]
fn collects_translatable_attributes() {
    let html = concat!(
        "<head><meta name=\"description\" content=\"About  us\"><meta name=\"author\" content=\"Me\"></head>",
        "<img src=\"a.png\" alt=\"A cat\" class=\"photo\"><input placeholder=\"Search\" value=\"v\">",
        "<abbr title=\"HyperText\">HTML</abbr>"
    );
    assert_eq!(
        texts(html),
        ["About us", "A cat", "Search", "HyperText", "HTML"]
    );
}

/// 訳文のプレースホルダからタグを戻し、属性と外側の空白を保つこと
#[test]
fn apply_restores_tags() {
    let html = "<p>
  Click <a href=\"x\" title=\"Go\">here</a> now.
</p>";
    let (body, outcomes) = translate(html, |text| match text {
        "Go" => "移動".to_owned(),
        "Click Zxqa here Zxqb now." => "今すぐ Zxqa ここ Zxqb をクリック。".to_owned(),
        other => panic!("unexpected {other}"),
    });
    assert_eq!(outcomes, [Outcome::Translated, Outcome::Translated]);
    assert_eq!(
        body,
        "<p>
  今すぐ <a href=\"x\" title=\"移動\">ここ</a> をクリック。
</p>"
    );
}

/// 入れ子を保ったまま順番が入れ替わったタグを戻すこと
#[test]
fn apply_accepts_reordered_pairs() {
    let html = "<p><b>Alpha</b> and <i>Beta</i> here</p>";
    let (body, outcomes) = translate(html, |text| {
        assert_eq!(text, "Zxqa Alpha Zxqb and Zxqc Beta Zxqd here");
        "ZxqcベータZxqdとZxqaアルファZxqb".to_owned()
    });
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(body, "<p><i>ベータ</i>と<b>アルファ</b></p>");
}

/// 戻せなかったタグや入れ子の崩れたタグは外して訳文を使うこと
#[test]
fn apply_drops_lost_tags() {
    let html = "<p>Click <a href=\"x\">here</a> now <b>please</b>.</p>";
    let (body, outcomes) = translate(html, |_| "Zxqc どうか Zxqd ここをクリック Zxqa".to_owned());
    assert_eq!(outcomes, [Outcome::Simplified]);
    assert_eq!(body, "<p><b>どうか</b> ここをクリック</p>");

    let (body, outcomes) = translate(html, |_| "Zxqb ここ Zxqa Zxqc 今 Zxqd".to_owned());
    assert_eq!(outcomes, [Outcome::Simplified]);
    assert_eq!(body, "<p>ここ 今</p>");
}

/// モデルが 1 文字だけ崩したプレースホルダを当て、句読点の前と外したタグの跡に空白を残さないこと
#[test]
fn apply_tolerates_near_placeholders_and_tidies_spaces() {
    let html = "<p>設定は<em>自動的に</em>保存されます。<a href=\"h\">ヘルプ</a>を見る。</p>";
    let (body, outcomes) = translate(html, |text| {
        assert_eq!(
            text,
            "設定はZxqa自動的にZxqb保存されます。ZxqcヘルプZxqdを見る。"
        );
        "Settings are saved Xxqa automatically. See Zxqc help Zxqd.".to_owned()
    });
    assert_eq!(outcomes, [Outcome::Simplified]);
    assert_eq!(
        body,
        "<p>Settings are saved automatically. See <a href=\"h\">help</a>.</p>"
    );
    assert_eq!(near_placeholder_at("a Zxab b", 2, "Zxqb"), Some(6));
    assert_eq!(near_placeholder_at("a Zyab b", 2, "Zxqb"), None);
    assert_eq!(near_placeholder_at("aZxab", 1, "Zxqb"), None);
}

/// コードなどの残す部分が訳文から消えた段落は原文のまま残すこと
#[test]
fn apply_keeps_original_when_content_is_lost() {
    let html = "<p>Run <code>make</code> now.</p>";
    let (body, outcomes) = translate(html, |_| "今すぐ実行する。".to_owned());
    assert_eq!(outcomes, [Outcome::Kept]);
    assert_eq!(body, html);
}

/// リンクだけが並ぶ段落は、タグを戻せなければ語句ごとに訳し直すこと
#[test]
fn labels_only_runs_retry_by_phrase() {
    let html = "<nav><a href=\"/\">Home</a> | <a href=\"/docs\">Docs</a></nav>";
    let (body, outcomes) = translate(html, |text| match text {
        "Zxqa Home Zxqb | Zxqc Docs Zxqd" => "Zxqa ホーム Zxab".to_owned(),
        "Home" => "ホーム".to_owned(),
        "Docs" => "文書".to_owned(),
        other => panic!("unexpected {other}"),
    });
    assert_eq!(outcomes, [Outcome::Translated]);
    assert_eq!(
        body,
        "<nav><a href=\"/\">ホーム</a> | <a href=\"/docs\">文書</a></nav>"
    );
}

/// 改行 (`<br>`) で段落を区切ること
#[test]
fn line_breaks_split_runs() {
    assert_eq!(
        texts("<p>Line one.<br>Line <span>two<br/>three</span>.</p>"),
        ["Line one.", "Line", "two", "three"]
    );
}

/// ルビは読みを落として親文字の訳だけを残すこと
#[test]
fn ruby_drops_reading() {
    let html = "<p><ruby>漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>を読む</p>";
    let (body, _) = translate(html, |text| {
        assert_eq!(text, "Zxqa漢字Zxqbを読む");
        "Read Zxqa kanji Zxqb".to_owned()
    });
    assert_eq!(body, "<p>Read <ruby>kanji</ruby></p>");
}

/// 改行をまたぐ日本語は空白を入れずにつなぐこと
#[test]
fn collapse_joins_japanese_lines() {
    assert_eq!(collapse("日本\n  語の文"), "日本語の文");
    assert_eq!(collapse("one\n two\u{a0} three"), "one two three");
    assert_eq!(collapse("日本 語"), "日本 語");
}
