//! `document` のテスト

use super::*;

/// 全セグメントを `<原文>` に包んだ訳で組み直す
fn tagged(document: &Document, style: RenderStyle) -> String {
    let translations: Vec<Option<String>> = document
        .segments()
        .iter()
        .map(|segment| Some(format!("<{segment}>")))
        .collect();
    document.render(&translations, style)
}

fn markdown(text: &str) -> Document {
    Document::parse(text, TextFormat::Markdown)
}

/// プレーンテキストは空行で段落に分け、空行・改行コード・末尾の改行を保つこと
#[test]
fn plain_text_splits_paragraphs_and_keeps_layout() {
    let document = Document::parse("One.\nTwo.\r\n\r\n\r\nThree.\r\n", TextFormat::Plain);
    assert_eq!(document.segments(), ["One.\nTwo.", "Three."]);
    assert_eq!(
        tagged(&document, RenderStyle::Translated),
        "<One.\r\nTwo.>\r\n\r\n\r\n<Three.>\r\n"
    );
}

/// 末尾に改行が無い入力は、改行を足さないこと
#[test]
fn keeps_missing_trailing_newline() {
    let document = Document::parse("Hello.", TextFormat::Plain);
    assert_eq!(tagged(&document, RenderStyle::Translated), "<Hello.>");
    let document = Document::parse("Hello.\n", TextFormat::Plain);
    assert_eq!(tagged(&document, RenderStyle::Translated), "<Hello.>\n");
}

/// 訳が無い段落は原文のまま残すこと
#[test]
fn missing_translation_keeps_original() {
    let document = Document::parse("A.\n\nB.", TextFormat::Plain);
    let translations = vec![Some("あ".to_owned()), None];
    assert_eq!(
        document.render(&translations, RenderStyle::Translated),
        "あ\n\nB."
    );
}

/// 対訳では、訳が原文と違う段落の原文のあとに空行を挟んで訳文を置くこと
#[test]
fn bilingual_places_translation_after_original() {
    let document = Document::parse("A.\n\n---\n\nB.\n", TextFormat::Markdown);
    let translations = vec![Some("あ".to_owned()), Some("B.".to_owned())];
    assert_eq!(
        document.render(&translations, RenderStyle::Bilingual),
        "A.\n\nあ\n\n---\n\nB.\n"
    );
}

/// コードフェンスの中は、閉じていなくても末尾まで訳さずに残すこと
#[test]
fn markdown_keeps_fenced_code() {
    let document = markdown(
        "Intro text.\n```rust\nlet x = 1; // not text\n```\nAfter.\n~~~~\nunclosed\n\nstill code",
    );
    assert_eq!(document.segments(), ["Intro text.", "After."]);
    let output = tagged(&document, RenderStyle::Translated);
    assert!(output.contains("```rust\nlet x = 1; // not text\n```"));
    assert!(output.ends_with("~~~~\nunclosed\n\nstill code"));
    // バッククォートを含む行はフェンスではなく本文
    assert_eq!(markdown("``` not a `fence`").segments().len(), 1);
}

/// 箇条書きの記号と同じ行から始まるコードブロックは、閉じフェンスまで訳さずに残すこと
#[test]
fn markdown_keeps_fenced_code_opened_on_list_marker_line() {
    for marker in ["- ", "* ", "+ ", "1. ", "12) ", "- - "] {
        let pad = " ".repeat(marker.len());
        let code = format!("{marker}```sh\n{pad}echo hello\n\n{pad}ls\n{pad}```");
        let document = markdown(&format!("Intro.\n{code}\n\nAfter."));
        assert_eq!(document.segments(), ["Intro.", "After."], "{marker}");
        assert!(tagged(&document, RenderStyle::Translated).contains(&code));
    }
}

/// 箇条書きの中のコードブロックは、閉じていなくても項目の終わりで終えること
#[test]
fn markdown_ends_unclosed_fence_with_its_list_item() {
    let document = markdown("- ```sh\n  echo hello\n- Next item.\n\nAfter.");
    assert_eq!(document.segments(), ["- Next item.", "After."]);
}

/// 記号のあとの空白が 5 つ以上の行は、フェンスの開始とみなさないこと
///
/// 項目の中の字下げコードになるため
#[test]
fn markdown_ignores_fence_indented_after_list_marker() {
    let document = markdown("-     ```\n\nAfter.");
    assert_eq!(document.segments(), ["After."]);
}

/// 引用の中のコードブロックは、閉じフェンスまで訳さずに残すこと
#[test]
fn markdown_keeps_fenced_code_in_quotes() {
    for code in [
        "> ```sh\n> echo hello\n>\n> ls\n> ```",
        ">```\n>echo hello\n>```",
        "> > ~~~\n> > echo hello\n> > ~~~",
        "> - ```sh\n>   echo hello\n>   ```",
        "- > ```sh\n  > echo hello\n  > ```",
    ] {
        let document = markdown(&format!("> Intro.\n{code}\n> After."));
        assert_eq!(document.segments(), ["> Intro.", "> After."], "{code}");
        assert!(tagged(&document, RenderStyle::Translated).contains(code));
    }
}

/// 引用の中のコードブロックは、閉じていなくても引用の終わりで終えること
#[test]
fn markdown_ends_unclosed_fence_with_its_quote() {
    let document = markdown("> ```\n> echo hello\n\nAfter.");
    assert_eq!(document.segments(), ["After."]);
    let document = markdown("> ```\n> echo hello\nAfter.");
    assert_eq!(document.segments(), ["After."]);
}

/// 箇条書きの続きの行に深く字下げした引用でも、コードブロックを訳さずに残すこと
#[test]
fn markdown_keeps_fenced_code_in_quotes_indented_under_lists() {
    let code = "    > ```sh\n    > echo hello\n    > ```";
    for head in ["10. Item.\n", "10. Item.\n\n", "- Item.\n  - Nested.\n"] {
        let document = markdown(&format!("{head}{code}\n\nAfter."));
        assert!(
            document.segments().iter().all(|s| !s.contains("echo")),
            "{head}"
        );
        assert_eq!(
            document.segments().last().map(String::as_str),
            Some("After.")
        );
        assert!(tagged(&document, RenderStyle::Translated).contains(code));
    }
    // 箇条書きの外では字下げコードのままで、後ろの行を巻き込まない
    let document = markdown("Para.\n\n    > ```\n    code\n\nAfter.");
    assert_eq!(document.segments(), ["Para.", "After."]);
}

/// フロントマターは先頭にあるときだけ訳さずに残すこと
#[test]
fn markdown_keeps_front_matter_only_at_start() {
    let document = markdown("---\ntitle: Hello\n---\n\nBody.");
    assert_eq!(document.segments(), ["Body."]);
    // 先頭以外の `---` は水平線で、囲まれた文は本文
    let document = markdown("Body.\n\n---\ntitle: Hello\n---\n");
    assert_eq!(document.segments(), ["Body.", "---\ntitle: Hello\n---"]);
    // 閉じていなければ本文として扱う
    assert_eq!(markdown("---\nno end").segments().len(), 1);
}

/// HTML ブロックとコメントを訳さずに残し、インラインのタグで始まる段落は訳すこと
#[test]
fn markdown_keeps_html_blocks() {
    let document = markdown(
        "<div align=\"center\">\n  <img src=\"a.png\">\n</div>\n\n<!-- note\nmore -->\nText.\n\n<b>Bold</b> start.",
    );
    assert_eq!(document.segments(), ["Text.", "<b>Bold</b> start."]);
}

/// `pre` などの HTML ブロックは、空行を挟んでも終了タグの行まで訳さずに残すこと
#[test]
fn markdown_keeps_verbatim_html_blocks_with_blank_lines() {
    for code in [
        "<pre>\nfirst line\n\nsecond line\n</pre>",
        "<pre class=\"x\"><code>a\n\nb</code></pre>",
        "<SCRIPT>\nvar a;\n\nvar text;\n</Script>",
        "<style>\np {}\n\nq {}\n</style>",
        "<textarea>\none\n\ntwo\n</textarea>",
    ] {
        let document = markdown(&format!("Intro.\n{code}\nAfter."));
        assert_eq!(document.segments(), ["Intro.", "After."], "{code}");
        assert!(tagged(&document, RenderStyle::Translated).contains(code));
    }
    // 閉じていなければ末尾まで残す
    let document = markdown("<pre>\na\n\nb");
    assert_eq!(document.segments(), [""; 0]);
}

/// 引用の中の字下げコードブロックは訳さずに残すこと
#[test]
fn markdown_keeps_indented_code_in_quotes() {
    for (head, code) in [
        ("", ">     let a;\n>\n>     let b;"),
        ("> Intro.\n>\n", ">     let a;"),
        ("Intro.\n", ">     let a;"),
        ("> Intro.\n", "> >     let a;"),
        ("- Item.\n\n", ">     let a;"),
        ("", ">\t\tlet a;\n>\t\tlet b;"),
    ] {
        let document = markdown(&format!("{head}{code}\n>\n> After."));
        assert!(
            document.segments().iter().all(|s| !s.contains("let")),
            "{head}{code}"
        );
        assert!(
            document.segments().iter().any(|s| s.contains("After.")),
            "{head}{code}"
        );
        assert!(tagged(&document, RenderStyle::Translated).contains(code));
    }
}

/// 引用の中でも、段落や箇条書きの続きの字下げはコードとみなさないこと
#[test]
fn markdown_translates_indented_continuation_in_quotes() {
    for text in [
        "> Para.\n>     continued",
        "> > Para.\n>     continued",
        "> - Item.\n>\n>     continued",
        "> 1. Item.\n>\n>     continued\n>\n>     more",
    ] {
        let document = markdown(text);
        assert!(
            document.segments().iter().any(|s| s.contains("continued")),
            "{text}"
        );
    }
}

/// 引用の中の HTML ブロックも訳さずに残すこと
#[test]
fn markdown_keeps_html_blocks_in_quotes() {
    for code in [
        "> <pre>\n> let a;\n>\n> let b;\n> </pre>",
        "> > <script>\n> > let a;\n> > </script>",
        "> <div>\n> let a;\n> </div>",
        "> <!-- let a;\n>\n> let b; -->",
    ] {
        let document = markdown(&format!("> Intro.\n{code}\n>\n> After."));
        assert!(
            document.segments().iter().all(|s| !s.contains("let")),
            "{code}"
        );
        assert!(tagged(&document, RenderStyle::Translated).contains(code));
    }
    // 閉じていなくても引用の終わりで終える
    let document = markdown("> <pre>\n> let a;\n\nAfter.");
    assert_eq!(document.segments(), ["After."]);
}

/// 引用の中の `img` や `br` などで始まる行は、HTML ブロックとみなさずに訳すこと
#[test]
fn markdown_translates_quoted_lines_starting_with_inline_like_tags() {
    for text in [
        "> <img src=\"a.png\"> This is the logo.",
        "> <source> This is the logo.",
        "> <picture> This is the logo.",
        "> First.\n> <br>\n> logo.",
        "> First.\n> <BR/> logo.",
    ] {
        let document = markdown(text);
        assert_eq!(document.segments(), [text], "{text}");
    }
}

/// 箇条書きの下に深く字下げした引用でも、字下げコードと HTML ブロックを残すこと
#[test]
fn markdown_keeps_code_in_quotes_indented_under_lists() {
    for code in [
        "    >     let a;\n    >\n    >     let b;",
        "    > <pre>\n    > let a;\n    >\n    > let b;\n    > </pre>",
    ] {
        for head in ["10. Item.\n\n", "- Item.\n  - Nested.\n\n"] {
            let document = markdown(&format!("{head}{code}\n\nAfter."));
            assert!(
                document.segments().iter().all(|s| !s.contains("let")),
                "{head}{code}"
            );
            assert_eq!(
                document.segments().last().map(String::as_str),
                Some("After.")
            );
            assert!(tagged(&document, RenderStyle::Translated).contains(code));
        }
    }
    // 引用の中の段落の続きは訳す
    let document = markdown("- Item.\n\n    > Para.\n    >     continued");
    assert!(document.segments().iter().any(|s| s.contains("continued")));
}

/// 字下げコードは直前が空行で箇条書きの外にあるときだけ訳さずに残すこと
#[test]
fn markdown_keeps_indented_code_outside_lists() {
    let document = markdown("Para.\n\n    code line\n    more code\n\nAfter.");
    assert_eq!(document.segments(), ["Para.", "After."]);
    let document = markdown("- item\n\n    continued text\n\nPlain.");
    assert_eq!(
        document.segments(),
        ["- item", "    continued text", "Plain."]
    );
}

/// 参照リンクの定義を訳さずに残し、名前を集めること
#[test]
fn markdown_collects_reference_definitions() {
    let document =
        markdown("See [Docs].\n\n[Docs]: https://example.com \"Docs\"\n[^1]: Footnote text.");
    assert_eq!(document.segments(), ["See [Docs].", "[^1]: Footnote text."]);
    assert!(document.labels().contains("docs"));
}

/// 見出しは次の行と結合せず、単独で訳すこと
#[test]
fn markdown_headings_stand_alone() {
    let document = markdown("# Title\nlowercase follows here\n## Next\n");
    assert_eq!(
        document.segments(),
        ["# Title", "lowercase follows here", "## Next"]
    );
}

/// 表はセルごとに訳し、区切り行・空のセル・記号だけのセルを残すこと
#[test]
fn markdown_translates_table_cells() {
    let table = "| Name | Note |\n|:-----|:----:|\n| `a\\|b` | Fast \\| easy |\n| x | |";
    let document = markdown(table);
    assert_eq!(
        document.segments(),
        ["Name", "Note", "`a\\|b`", "Fast \\| easy", "x"]
    );
    assert_eq!(
        tagged(&document, RenderStyle::Translated),
        "| <Name> | <Note> |\n|:-----|:----:|\n| <`a\\|b`> | <Fast \\| easy> |\n| <x> | |"
    );
}

/// 表のセルの訳文は改行を空白にし、`|` を逃がすこと
#[test]
fn table_cell_translation_is_escaped() {
    let document = markdown("| A |\n|---|\n| B |");
    let translations = vec![Some("あ".to_owned()), Some("い|\nう".to_owned())];
    assert_eq!(
        document.render(&translations, RenderStyle::Translated),
        "| あ |\n|---|\n| い\\| う |"
    );
    // 対訳でも表は 1 つの表として原文のあとに訳文の表を置く
    assert!(
        document
            .render(&translations, RenderStyle::Bilingual)
            .contains("| B |\n\n| あ |")
    );
}

/// `|` を含む段落でも、区切り行が続かなければ表とみなさないこと
#[test]
fn pipes_without_delimiter_row_are_not_tables() {
    let document = markdown("a | b\nc | d");
    assert_eq!(document.segments(), ["a | b\nc | d"]);
}

/// 空の入力は訳す段落を持たないこと
#[test]
fn empty_input_has_no_segments() {
    assert_eq!(
        Document::parse("", TextFormat::Markdown).segments().len(),
        0
    );
    assert_eq!(
        Document::parse("\n\n", TextFormat::Plain).segments().len(),
        0
    );
    assert_eq!(
        tagged(
            &Document::parse("\n\n", TextFormat::Plain),
            RenderStyle::Translated
        ),
        "\n\n"
    );
}

fn subtitle(text: &str) -> Document {
    Document::parse(text, TextFormat::Subtitle)
}

/// 字幕は番号・タイムコード・設定を残し、キューの本文だけを訳す単位にすること
#[test]
fn subtitle_translates_only_cue_text() {
    let document = subtitle(
        "WEBVTT\n\nNOTE memo\n\nintro\n00:00.000 --> 00:02.000 align:start\nHello there.\nHow are you?\n\n2\n00:03,000 --> 00:04,000\nBye.\n",
    );
    assert_eq!(document.segments(), ["Hello there.\nHow are you?", "Bye."]);
    assert_eq!(
        tagged(&document, RenderStyle::Translated),
        "WEBVTT\n\nNOTE memo\n\nintro\n00:00.000 --> 00:02.000 align:start\n<Hello there.\nHow are you?>\n\n2\n00:03,000 --> 00:04,000\n<Bye.>\n"
    );
}

/// 本文の両端のタグは訳す文字列へ入れず、訳文の前後へそのまま置くこと
#[test]
fn subtitle_keeps_edge_tags_outside_segment() {
    let document = subtitle("1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>Hello <b>you</b>.</i>\n");
    assert_eq!(document.segments(), ["Hello <b>you</b>."]);
    assert_eq!(
        tagged(&document, RenderStyle::Translated),
        "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i><Hello <b>you</b>.></i>\n"
    );
}

/// 文字や数字が無い本文とタグだけの本文は、訳さずに残すこと
#[test]
fn subtitle_leaves_symbol_only_cues() {
    let document = subtitle(
        "1\n00:00:01,000 --> 00:00:02,000\n♪♪\n\n2\n00:00:03,000 --> 00:00:04,000\n<i></i>\n",
    );
    assert_eq!(document.segments().len(), 0);
}

/// 字幕の対訳は、空行を挟まずに次の行へ訳文を置き、訳文の空行は除くこと
#[test]
fn subtitle_bilingual_has_no_blank_line() {
    let document = subtitle("1\n00:00:01,000 --> 00:00:02,000\n<i>Hello.</i>\n");
    let translations = vec![Some("こんにちは。\n\n".to_owned())];
    assert_eq!(
        document.render(&translations, RenderStyle::Bilingual),
        "1\n00:00:01,000 --> 00:00:02,000\n<i>Hello.</i>\n<i>こんにちは。</i>\n"
    );
    // 訳が原文と同じなら重ねない
    let same = vec![Some("Hello.".to_owned())];
    assert_eq!(
        document.render(&same, RenderStyle::Bilingual),
        "1\n00:00:01,000 --> 00:00:02,000\n<i>Hello.</i>\n"
    );
}

/// タイムコードの無いブロックは、数字で始まる行があっても訳さないこと
#[test]
fn subtitle_block_without_timing_is_raw() {
    let document = subtitle("WEBVTT\n\nSTYLE\n::cue { color: red }\n\n12 monkeys\nare here\n");
    assert_eq!(document.segments().len(), 0);
}

/// タグの隣の改行は本文へ入れず、タグの側に残して原文のまま組み直せること
#[test]
fn subtitle_moves_whitespace_beside_tags_out_of_segment() {
    let text = "00:00:01,000 --> 00:00:02,500\n1\n{\\an8}";
    let document = subtitle(text);
    assert_eq!(document.segments(), ["1"]);
    let none = vec![None];
    assert_eq!(document.render(&none, RenderStyle::Translated), text);
}

/// 空行なしで続くキューも、番号とタイムコードを訳さずに別のキューとして読むこと
#[test]
fn subtitle_splits_cues_without_blank_line() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\nHello.\n2\n00:00:03,000 --> 00:00:04,000\nBye.\n00:00:05,000 --> 00:00:06,000\nSee you.\n";
    let document = subtitle(text);
    assert_eq!(document.segments(), ["Hello.", "Bye.", "See you."]);
    let none = vec![None; 3];
    assert_eq!(document.render(&none, RenderStyle::Translated), text);
}

/// 引用の中の表は、引用の記号と区切りを残してセルごとに訳すこと
#[test]
fn splits_quoted_table_into_cells() {
    let text = "> Intro.\n> | foo | A short text |\n> |---|---|\n> | bar | Next |\n> > a | b";
    let document = markdown(text);
    assert_eq!(
        document.segments(),
        [
            "> Intro.",
            "foo",
            "A short text",
            "bar",
            "Next",
            "> > a | b"
        ]
    );
    // 訳が無ければ元のまま組み直す
    let untranslated = vec![None; document.segments().len()];
    assert_eq!(
        document.render(&untranslated, RenderStyle::Translated),
        text
    );
}
