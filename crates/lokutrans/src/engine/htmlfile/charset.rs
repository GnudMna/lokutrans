//! HTML の文字コードの判定と読み込み
//!
//! BOM・呼び出し側が知っている宣言 (MHTML の `Content-Type`)・XML 宣言・`<meta>` の宣言の順に見る
//! どれにも宣言が無ければ、テキストファイルと同じく UTF-8 として読めるかを見て、読めなければ `Shift_JIS` とみなす

use encoding_rs::{Encoding, SHIFT_JIS, UTF_8};

use crate::error::TextFileError;
use crate::textfile::encoding;

// ======================================================================
// 定数
// ======================================================================

/// `<meta>` の宣言を探す先頭からの範囲 (バイト)
///
/// HTML の仕様は 1024 バイトだが、長いコメントの後ろに書くページもあるため広めに見る
const PRESCAN_BYTES: usize = 4096;
/// BOM の先頭バイト (UTF-8・UTF-16 LE・UTF-16 BE)
const BOM_PREFIXES: [&[u8]; 3] = [&[0xEF, 0xBB, 0xBF], &[0xFF, 0xFE], &[0xFE, 0xFF]];

// ======================================================================
// パブリック関数
// ======================================================================

/// HTML のバイト列を、宣言された文字コードで文字列にする
///
/// 宣言があればその文字コードで厳密に読み、宣言が無ければ UTF-8・`Shift_JIS` の順に厳密に試す
/// 宣言が実際と違うとみられる場合は、文字化けしたまま訳さないように断る
///
/// # Arguments
/// * `bytes` - HTML の内容
/// * `declared` - 外から分かっている文字コードの名前 (MHTML の `charset` など)
/// * `xml` - XML 宣言を見るか (XHTML)
///
/// # Returns
/// * `Result<String, TextFileError>` - 本文 (BOM は含まない)
///
/// # Errors
/// 宣言が無く、UTF-8・UTF-16 (BOM あり)・`Shift_JIS` のいずれとしても読めない場合は `TextFileError::Encoding`、
/// 宣言された文字コードと中身が合わない場合は `TextFileError::CharsetMismatch`
pub(super) fn decode(
    bytes: &[u8],
    declared: Option<&str>,
    xml: bool,
) -> Result<String, TextFileError> {
    if BOM_PREFIXES.iter().any(|bom| bytes.starts_with(bom)) {
        return encoding::decode(bytes).map(|decoded| decoded.text);
    }
    let label = declared
        .map(str::to_owned)
        .or_else(|| xml.then(|| xml_declared(bytes)).flatten())
        .or_else(|| meta_declared(bytes));
    match label.as_deref().and_then(resolve_label) {
        Some(codec) => decode_declared(bytes, codec),
        None => encoding::decode(bytes).map(|decoded| decoded.text),
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 文字コードの名前を `encoding_rs` の符号化方式にする
///
/// UTF-16 の宣言は、BOM が無い以上 ASCII 互換で書かれているので UTF-8 とみなす (HTML の仕様と同じ)
fn resolve_label(label: &str) -> Option<&'static Encoding> {
    Encoding::for_label(label.trim().as_bytes()).map(Encoding::output_encoding)
}

/// 宣言された文字コードで読み、中身と合わなければ断る
///
/// 復号に失敗しなくても文字化けする次の 2 つも断る
/// * UTF-8 以外の宣言で、中身が ASCII 以外を含む UTF-8 として読める
/// * `Shift_JIS` の宣言で、中身が EUC-JP とみられる
///
/// 1 バイトの文字コード (`windows-1252` など) の宣言で中身が `Shift_JIS` などの場合は、見分けられない
fn decode_declared(bytes: &[u8], codec: &'static Encoding) -> Result<String, TextFileError> {
    let is_utf8_in_disguise =
        codec != UTF_8 && !bytes.is_ascii() && std::str::from_utf8(bytes).is_ok();
    let is_euc_jp_in_disguise = codec == SHIFT_JIS && encoding::looks_like_euc_jp(bytes);
    if is_utf8_in_disguise || is_euc_jp_in_disguise {
        return Err(TextFileError::CharsetMismatch);
    }
    codec
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(std::borrow::Cow::into_owned)
        .ok_or(TextFileError::CharsetMismatch)
}

/// XML 宣言 (`<?xml ... encoding="..."?>`) の文字コードを返す
fn xml_declared(bytes: &[u8]) -> Option<String> {
    let head = bytes.strip_prefix(b"<?xml")?;
    let end = head.windows(2).position(|pair| pair == b"?>")?;
    attributes(&head[..end])
        .into_iter()
        .find(|(name, _)| name == "encoding")
        .map(|(_, value)| value)
}

/// 先頭近くの `<meta charset>` か `<meta http-equiv="content-type" content="...charset=...">` の文字コードを返す
///
/// HTML の仕様の事前走査と同じく、コメント・他のタグの属性値・DOCTYPE などの中の `<meta` は読み飛ばす
fn meta_declared(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(PRESCAN_BYTES)];
    let mut index = 0;
    while let Some(offset) = head[index..].iter().position(|&byte| byte == b'<') {
        let start = index + offset;
        let rest = &head[start..];
        index = if rest.starts_with(b"<!--") {
            // `<!-->` も閉じたコメントなので、開きの `--` から閉じを探す
            start + 2 + find_ascii_ci(&rest[2..], b"-->")? + b"-->".len()
        } else if is_meta_start(rest) {
            let name_end = start + b"<meta".len();
            let end = tag_end(head, name_end);
            if let Some(charset) = meta_charset(&head[name_end..end]) {
                return Some(charset);
            }
            end
        } else {
            match rest {
                [_, name, ..] | [_, b'/', name, ..] if name.is_ascii_alphabetic() => {
                    tag_end(head, start + 1)
                }
                // `<!DOCTYPE`・`<?` などは引用符を解釈せず、最初の `>` までを読み飛ばす
                [_, b'!' | b'?' | b'/', ..] => {
                    start + rest.iter().position(|&byte| byte == b'>')?
                }
                _ => start + 1,
            }
        };
    }
    None
}

/// `<meta` の後ろが空白か `/` で、`meta` 要素の開始タグかを返す
fn is_meta_start(bytes: &[u8]) -> bool {
    bytes
        .get(..b"<meta".len())
        .is_some_and(|name| name.eq_ignore_ascii_case(b"<meta"))
        && bytes
            .get(b"<meta".len())
            .is_some_and(|&byte| byte.is_ascii_whitespace() || byte == b'/')
}

/// タグを閉じる `>` の位置を返す (無ければ末尾)
///
/// 引用符で囲んだ属性値の中の `>` は数えない
fn tag_end(bytes: &[u8], from: usize) -> usize {
    let mut index = from;
    let mut expects_value = false;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'>' => return index,
            b'"' | b'\'' if expects_value => {
                let Some(at) = bytes[index + 1..].iter().position(|&next| next == byte) else {
                    break;
                };
                index += at + 1;
                expects_value = false;
            }
            b'=' => expects_value = true,
            _ => expects_value &= byte.is_ascii_whitespace(),
        }
        index += 1;
    }
    bytes.len()
}

/// `<meta>` の属性が宣言している文字コードを返す
fn meta_charset(tag: &[u8]) -> Option<String> {
    let attrs = attributes(tag);
    let value_of = |key: &str| {
        attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    if let Some(charset) = value_of("charset") {
        return Some(charset.to_owned());
    }
    value_of("http-equiv")
        .filter(|value| value.eq_ignore_ascii_case("content-type"))
        .and_then(|_| value_of("content"))
        .and_then(charset_param)
}

/// `text/html; charset=utf-8` のような値から `charset` の値を返す
fn charset_param(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let at = lower.find("charset")?;
    let rest = content[at + "charset".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let value: String = rest
        .trim_start_matches(['"', '\''])
        .chars()
        .take_while(|ch| !matches!(ch, ';' | '"' | '\'') && !ch.is_whitespace())
        .collect();
    (!value.is_empty()).then_some(value)
}

/// 大文字小文字を問わず ASCII の並びを探す
fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// タグの中の属性を (小文字の名前, 値) で返す
///
/// 宣言を探すためだけの簡易な読み取りで、文字参照は解かない
fn attributes(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    let mut attrs = Vec::new();
    let mut index = 0;
    let is_name_end = |ch: char| ch.is_whitespace() || matches!(ch, '=' | '/' | '?');
    while index < chars.len() {
        while index < chars.len() && (chars[index].is_whitespace() || chars[index] == '/') {
            index += 1;
        }
        let name_start = index;
        while index < chars.len() && !is_name_end(chars[index]) {
            index += 1;
        }
        let name: String = chars[name_start..index].iter().collect();
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if chars.get(index) == Some(&'=') {
            index += 1;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            match chars.get(index) {
                Some(&quote @ ('"' | '\'')) => {
                    index += 1;
                    while index < chars.len() && chars[index] != quote {
                        value.push(chars[index]);
                        index += 1;
                    }
                    index += 1;
                }
                _ => {
                    while index < chars.len() && !chars[index].is_whitespace() {
                        value.push(chars[index]);
                        index += 1;
                    }
                }
            }
        }
        if name.is_empty() {
            index += 1;
        } else {
            attrs.push((name.to_ascii_lowercase(), value));
        }
    }
    attrs
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use encoding_rs::{EUC_JP, SHIFT_JIS};

    use super::*;

    /// `<meta charset>` の宣言に従って読むこと
    #[test]
    fn decodes_with_meta_charset() {
        let html =
            "<html><head><meta charset=\"euc-jp\"><title>x</title></head><body>日本語</body>";
        let (bytes, _, _) = EUC_JP.encode(html);
        let text = decode(&bytes, None, false).expect("decode");
        assert!(text.contains("日本語"));
    }

    /// `http-equiv` の `content` にある `charset` を読むこと
    #[test]
    fn decodes_with_http_equiv() {
        let html = "<META HTTP-EQUIV='Content-Type' CONTENT='text/html; charset=Shift_JIS'>本文";
        let (bytes, _, _) = SHIFT_JIS.encode(html);
        assert!(
            decode(&bytes, None, false)
                .expect("decode")
                .ends_with("本文")
        );
    }

    /// コメントの中の `<meta>` は宣言とみなさないこと
    #[test]
    fn ignores_meta_in_comment() {
        // 本来の指定より前にあるコメントアウトした指定
        let html = "<!-- <meta charset=\"shift_jis\"> --><meta charset=\"utf-8\"><p>日本語</p>";
        assert_eq!(decode(html.as_bytes(), None, false).expect("utf8"), html);
        // 指定がコメントの中だけにある場合と、閉じていないコメント
        for html in [
            "<!-- a > b <meta charset=\"shift_jis\"> --><p>日本語</p>",
            "<!-- <meta charset=\"shift_jis\"><p>日本語</p>",
        ] {
            assert_eq!(meta_declared(html.as_bytes()), None, "{html}");
        }
        // `<!-->` はそれだけで閉じたコメント
        assert_eq!(
            meta_declared(b"<!--><meta charset=\"euc-jp\">").as_deref(),
            Some("euc-jp")
        );
    }

    /// 属性値の中の `<!--` や `<meta` に惑わされないこと
    #[test]
    fn ignores_markup_in_attribute_values() {
        for html in [
            "<a title=\"<!--\"><meta charset=\"euc-jp\">",
            "<a title = '> <meta charset=shift_jis>'><meta charset=\"euc-jp\">",
            "<meta content=\"<!-- >\"><meta charset=\"euc-jp\">",
            "<metadata charset=\"shift_jis\"><meta charset=\"euc-jp\">",
        ] {
            assert_eq!(
                meta_declared(html.as_bytes()).as_deref(),
                Some("euc-jp"),
                "{html}"
            );
        }
    }

    /// DOCTYPE・処理命令・名前の無い終了タグの中の `<meta` は宣言とみなさないこと
    #[test]
    fn ignores_meta_in_declarations() {
        for html in [
            "<!DOCTYPE html SYSTEM \"<meta charset=shift_jis>\"><meta charset=\"euc-jp\">",
            "<?pi <meta charset=shift_jis>?><meta charset=\"euc-jp\">",
            "</ <meta charset=shift_jis>><meta charset=\"euc-jp\">",
        ] {
            assert_eq!(
                meta_declared(html.as_bytes()).as_deref(),
                Some("euc-jp"),
                "{html}"
            );
        }
    }

    /// 大文字のタグ名と `/` で区切った属性でも宣言を読むこと
    #[test]
    fn reads_meta_in_any_spelling() {
        for html in ["<META CHARSET=\"euc-jp\">", "<meta/charset=\"euc-jp\">"] {
            assert_eq!(
                meta_declared(html.as_bytes()).as_deref(),
                Some("euc-jp"),
                "{html}"
            );
        }
    }

    /// XHTML では XML 宣言の文字コードを読むこと
    #[test]
    fn decodes_with_xml_declaration() {
        let xhtml = "<?xml version=\"1.0\" encoding=\"Shift_JIS\"?><html>表</html>";
        let (bytes, _, _) = SHIFT_JIS.encode(xhtml);
        assert!(decode(&bytes, None, true).expect("decode").contains('表'));
    }

    /// 外から渡した宣言を、文書内の宣言より優先すること
    #[test]
    fn declared_charset_wins() {
        let html = "<meta charset=\"euc-jp\">日本";
        let (bytes, _, _) = SHIFT_JIS.encode(html);
        assert!(
            decode(&bytes, Some("shift_jis"), false)
                .expect("decode")
                .ends_with("日本")
        );
    }

    /// 宣言が無ければ UTF-8・`Shift_JIS` の順に試し、UTF-16 の宣言は UTF-8 とみなすこと
    #[test]
    fn falls_back_without_declaration() {
        let (bytes, _, _) = SHIFT_JIS.encode("<p>日本語</p>");
        assert_eq!(decode(&bytes, None, false).expect("sjis"), "<p>日本語</p>");
        let utf8 = "<meta charset=\"utf-16\"><p>日本語</p>";
        assert_eq!(decode(utf8.as_bytes(), None, false).expect("utf8"), utf8);
        assert!(matches!(
            decode(b"\0\x01", None, false),
            Err(TextFileError::Encoding)
        ));
    }

    /// 宣言された文字コードで読めないバイト列は、置換文字にせず断ること
    #[test]
    fn rejects_bytes_invalid_for_declared_charset() {
        let (bytes, _, _) = SHIFT_JIS.encode("<meta charset=\"utf-8\"><p>日本語</p>");
        assert!(matches!(
            decode(&bytes, None, false),
            Err(TextFileError::CharsetMismatch)
        ));
    }

    /// 復号に失敗しなくても、宣言と中身が違えば断ること
    #[test]
    fn rejects_mismatch_that_decodes_without_error() {
        // UTF-8 の中身に別の宣言
        let utf8 = "<p>日本語</p>";
        assert!(matches!(
            decode(utf8.as_bytes(), Some("windows-1252"), false),
            Err(TextFileError::CharsetMismatch)
        ));
        // EUC-JP の中身に Shift_JIS の宣言
        let (bytes, _, _) = EUC_JP.encode("<p>これはかなです</p>");
        assert!(matches!(
            decode(&bytes, Some("shift_jis"), false),
            Err(TextFileError::CharsetMismatch)
        ));
    }

    /// ASCII だけの本文は、UTF-8 以外の宣言でも読むこと
    #[test]
    fn decodes_ascii_with_any_declaration() {
        let html = "<meta charset=\"shift_jis\"><p>hello</p>";
        assert_eq!(decode(html.as_bytes(), None, false).expect("ascii"), html);
    }
}
