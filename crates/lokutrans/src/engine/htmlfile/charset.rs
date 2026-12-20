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
fn meta_declared(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(PRESCAN_BYTES)];
    let mut index = 0;
    while let Some(offset) = find_ascii_ci(&head[index..], b"<meta") {
        let start = index + offset + b"<meta".len();
        let end = head[start..]
            .iter()
            .position(|&byte| byte == b'>')
            .map_or(head.len(), |at| start + at);
        let attrs = attributes(&head[start..end]);
        if let Some((_, value)) = attrs.iter().find(|(name, _)| name == "charset") {
            return Some(value.clone());
        }
        let is_content_type = attrs.iter().any(|(name, value)| {
            name == "http-equiv" && value.eq_ignore_ascii_case("content-type")
        });
        if is_content_type
            && let Some((_, content)) = attrs.iter().find(|(name, _)| name == "content")
            && let Some(charset) = charset_param(content)
        {
            return Some(charset);
        }
        index = end;
    }
    None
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
