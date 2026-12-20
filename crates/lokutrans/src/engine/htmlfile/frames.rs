//! 原文と訳文を左右の枠に並べるページ
//!
//! 2 つの `<iframe>` を横に並べ、間に縦の境界線を引く。HTML / XHTML のどちらとしても読める書き方にする
//! HTML ファイルでは本文を `srcdoc` に入れ、MHTML では `cid:` で同じファイルの中の部分を引く

// ======================================================================
// 型
// ======================================================================

/// 枠に表示する文書
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameSource<'a> {
    /// 本文をそのまま埋め込む (`srcdoc`)
    Inline(&'a str),
    /// URL で引く (`src`)
    Url(&'a str),
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 原文と訳文を左右に並べたページを返す
///
/// # Arguments
/// * `title` - ページのタイトル (元の文書のタイトル)
/// * `original` - 左の枠に表示する原文
/// * `translated` - 右の枠に表示する訳文
///
/// # Returns
/// * `String` - ページの本文
#[must_use]
pub fn side_by_side_page(
    title: Option<&str>,
    original: FrameSource<'_>,
    translated: FrameSource<'_>,
) -> String {
    let title = title.map_or_else(
        || "原文と訳文".to_owned(),
        |title| format!("{title} (原文と訳文)"),
    );
    format!(
        concat!(
            "<!DOCTYPE html>\n",
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" lang=\"ja\">\n",
            "<head>\n",
            "<meta charset=\"utf-8\" />\n",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n",
            "<title>{title}</title>\n",
            "<style>\n",
            "html, body {{ height: 100%; margin: 0; }}\n",
            "body {{ display: flex; }}\n",
            "iframe {{ flex: 1 1 50%; min-width: 0; height: 100%; border: 0; }}\n",
            "iframe + iframe {{ border-left: 1px solid #888; }}\n",
            "</style>\n",
            "</head>\n",
            "<body>\n",
            "<iframe title=\"原文\" {original}></iframe>\n",
            "<iframe title=\"訳文\" {translated}></iframe>\n",
            "</body>\n",
            "</html>\n"
        ),
        title = escape(&title),
        original = frame_attr(original),
        translated = frame_attr(translated),
    )
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 枠の中身を指す属性を返す
fn frame_attr(source: FrameSource<'_>) -> String {
    match source {
        FrameSource::Inline(html) => format!("srcdoc=\"{}\"", escape(html)),
        FrameSource::Url(url) => format!("src=\"{}\"", escape(url)),
    }
}

/// 属性値と本文に使えるよう、`&` `<` `>` `"` と改行・タブを文字参照にする
///
/// XML は属性値にそのまま書いた改行とタブを空白に置き換えるため、`.xhtml` でも残るようにする
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(ch),
        }
    }
    out
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 本文を `srcdoc` に文字参照で埋め込み、タイトルを付けること
    #[test]
    fn inline_frames_escape_documents() {
        let page = side_by_side_page(
            Some("A & B"),
            FrameSource::Inline("<p class=\"x\">a & b</p>"),
            FrameSource::Inline("<p>訳</p>"),
        );
        assert!(page.contains("<title>A &amp; B (原文と訳文)</title>"));
        assert!(page.contains(
            "<iframe title=\"原文\" srcdoc=\"&lt;p class=&quot;x&quot;&gt;a &amp; b&lt;/p&gt;\"></iframe>"
        ));
        assert!(page.contains("<iframe title=\"訳文\" srcdoc=\"&lt;p&gt;訳&lt;/p&gt;\"></iframe>"));
    }

    /// `srcdoc` の改行とタブを文字参照にすること
    #[test]
    fn inline_frames_keep_line_breaks_and_tabs() {
        let page = side_by_side_page(
            None,
            FrameSource::Inline("<pre>a\r\n\tb</pre>"),
            FrameSource::Inline("<pre>訳\n文</pre>"),
        );
        assert!(page.contains("srcdoc=\"&lt;pre&gt;a&#13;&#10;&#9;b&lt;/pre&gt;\""));
        assert!(page.contains("srcdoc=\"&lt;pre&gt;訳&#10;文&lt;/pre&gt;\""));
    }

    /// URL の枠は `src` で引くこと
    #[test]
    fn url_frames_use_src() {
        let page = side_by_side_page(None, FrameSource::Url("cid:a"), FrameSource::Url("cid:b"));
        assert!(page.contains("<title>原文と訳文</title>"));
        assert!(page.contains("src=\"cid:a\""));
        assert!(page.contains("src=\"cid:b\""));
    }
}
