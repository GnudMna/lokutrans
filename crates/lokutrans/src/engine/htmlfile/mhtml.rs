//! MHTML (`multipart/related`) の読み取りと組み直し
//!
//! 先頭のヘッダーと境界で各部分に分け、ルートの HTML 部分だけを取り出す
//! 書き出しでは HTML 部分を UTF-8 の quoted-printable で入れ替え、画像や CSS などほかの部分は元のバイト列のまま残す

use crate::error::TextFileError;

// ======================================================================
// 定数
// ======================================================================

/// quoted-printable の 1 行の上限 (行末の `=` を除く)
const QP_LINE_LIMIT: usize = 75;
/// 並べた MHTML の原文の枠の Content-ID
pub const ORIGINAL_FRAME_ID: &str = "original@lokutrans.invalid";
/// 並べた MHTML の訳文の枠の Content-ID
pub const TRANSLATED_FRAME_ID: &str = "translated@lokutrans.invalid";

// ======================================================================
// 型
// ======================================================================

/// ヘッダーの 1 項目
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field<'a> {
    /// 小文字の名前
    name: String,
    /// 折り返しを戻した値
    value: String,
    /// 元のバイト列 (折り返しと行末を含む)
    raw: &'a [u8],
}

/// 1 つの部分
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part<'a> {
    /// 元のバイト列 (ヘッダーと本文)
    raw: &'a [u8],
    /// ヘッダー
    fields: Vec<Field<'a>>,
    /// 転送用の符号化をしたままの本文
    body: &'a [u8],
}

/// 読み取った MHTML
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive<'a> {
    /// 先頭のヘッダー
    fields: Vec<Field<'a>>,
    /// 境界の文字列
    boundary: String,
    /// 最初の境界より前
    preamble: &'a [u8],
    /// 各部分
    parts: Vec<Part<'a>>,
    /// 終わりの境界より後ろ
    epilogue: &'a [u8],
    /// ルートの HTML 部分の番号
    root: usize,
}

/// 境界で分けた本文
struct Sections<'a> {
    /// 最初の境界より前
    preamble: &'a [u8],
    /// 各部分 (ヘッダーと本文)
    parts: Vec<&'a [u8]>,
    /// 終わりの境界より後ろ
    epilogue: &'a [u8],
}

/// ルートの HTML 部分
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootHtml {
    /// 転送用の符号化を解いた本文
    pub bytes: Vec<u8>,
    /// `Content-Type` の `charset`
    pub charset: Option<String>,
    /// `Content-Location` (元のページの URL)
    pub location: Option<String>,
}

// ======================================================================
// パブリック関数
// ======================================================================

impl<'a> Archive<'a> {
    /// MHTML のバイト列を部分に分ける
    ///
    /// ルートは `start` の指す部分、無ければ最初の部分とし、それが HTML でなければ最初の HTML 部分にする
    ///
    /// # Arguments
    /// * `bytes` - ファイルの内容
    ///
    /// # Returns
    /// * `Result<Archive, TextFileError>` - 読み取った MHTML
    ///
    /// # Errors
    /// `multipart` の境界が無い、または HTML の部分が無い場合
    pub fn parse(bytes: &'a [u8]) -> Result<Self, TextFileError> {
        let (fields, body_start) = parse_fields(bytes);
        let content_type = field(&fields, "content-type").ok_or(TextFileError::InvalidMhtml)?;
        let (mime, params) = parse_content_type(content_type);
        if !mime.starts_with("multipart/") {
            return Err(TextFileError::InvalidMhtml);
        }
        let boundary = param(&params, "boundary").ok_or(TextFileError::InvalidMhtml)?;
        let Sections {
            preamble,
            parts: raws,
            epilogue,
        } = split_parts(&bytes[body_start..], boundary).ok_or(TextFileError::InvalidMhtml)?;
        let parts: Vec<Part<'a>> = raws
            .into_iter()
            .map(|raw| {
                let (fields, body_start) = parse_fields(raw);
                Part {
                    raw,
                    fields,
                    body: &raw[body_start..],
                }
            })
            .collect();
        let start = param(&params, "start").map(strip_angles);
        let preferred = start
            .and_then(|start| {
                parts.iter().position(|part| {
                    field(&part.fields, "content-id").map(strip_angles) == Some(start)
                })
            })
            .unwrap_or(0);
        let root = if parts.get(preferred).is_some_and(Part::is_html) {
            preferred
        } else {
            parts
                .iter()
                .position(Part::is_html)
                .ok_or(TextFileError::InvalidMhtml)?
        };
        Ok(Self {
            fields,
            boundary: boundary.to_owned(),
            preamble,
            parts,
            epilogue,
            root,
        })
    }

    /// ルートの HTML 部分を返す
    ///
    /// # Arguments
    /// * `self` - 読み取った MHTML
    ///
    /// # Returns
    /// * `RootHtml` - 符号化を解いた本文と文字コード・URL
    #[must_use]
    pub fn root_html(&self) -> RootHtml {
        let part = &self.parts[self.root];
        let charset = field(&part.fields, "content-type")
            .and_then(|value| param(&parse_content_type(value).1, "charset").map(str::to_owned));
        RootHtml {
            bytes: part.decoded_body(),
            charset,
            location: field(&part.fields, "content-location").map(|value| value.trim().to_owned()),
        }
    }

    /// ルートの HTML 部分を入れ替えた MHTML を返す
    ///
    /// # Arguments
    /// * `self` - 読み取った MHTML
    /// * `html` - 新しい HTML (UTF-8 で書き出す)
    ///
    /// # Returns
    /// * `Vec<u8>` - 書き出すバイト列
    #[must_use]
    pub fn with_root(&self, html: &str) -> Vec<u8> {
        let root = &self.parts[self.root];
        let kept: Vec<&Field<'_>> = root
            .fields
            .iter()
            .filter(|field| {
                !matches!(
                    field.name.as_str(),
                    "content-type" | "content-transfer-encoding"
                )
            })
            .collect();
        let mut part = Vec::new();
        part.extend_from_slice(b"Content-Type: text/html; charset=\"utf-8\"\r\n");
        for field in kept {
            part.extend_from_slice(field.raw);
        }
        part.extend_from_slice(&html_body(html));
        let parts: Vec<Vec<u8>> = self
            .parts
            .iter()
            .enumerate()
            .map(|(index, other)| {
                if index == self.root {
                    part.clone()
                } else {
                    other.raw.to_vec()
                }
            })
            .collect();
        self.assemble(&self.header_raw(false), &parts)
    }

    /// 原文と訳文の枠を並べたページをルートにした MHTML を返す
    ///
    /// ルートを並べるページに替え、原文と訳文は `Content-ID` で引く枠として足す
    ///
    /// # Arguments
    /// * `self` - 読み取った MHTML
    /// * `page` - 枠を並べるページ (`cid:` で `ORIGINAL_FRAME_ID` と `TRANSLATED_FRAME_ID` を引く)
    /// * `original` - 原文の HTML
    /// * `translated` - 訳文の HTML
    ///
    /// # Returns
    /// * `Vec<u8>` - 書き出すバイト列
    #[must_use]
    pub fn with_frames(&self, page: &str, original: &str, translated: &str) -> Vec<u8> {
        let location = field(&self.parts[self.root].fields, "content-location");
        let mut wrapper = b"Content-Type: text/html; charset=\"utf-8\"\r\n".to_vec();
        if let Some(location) = location {
            wrapper
                .extend_from_slice(format!("Content-Location: {}\r\n", location.trim()).as_bytes());
        }
        wrapper.extend_from_slice(&html_body(page));
        let mut parts = vec![wrapper];
        for (id, html) in [
            (ORIGINAL_FRAME_ID, original),
            (TRANSLATED_FRAME_ID, translated),
        ] {
            let mut frame = b"Content-Type: text/html; charset=\"utf-8\"\r\n".to_vec();
            frame.extend_from_slice(format!("Content-ID: <{id}>\r\n").as_bytes());
            frame.extend_from_slice(&html_body(html));
            parts.push(frame);
        }
        parts.extend(
            self.parts
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != self.root)
                .map(|(_, part)| part.raw.to_vec()),
        );
        self.assemble(&self.header_raw(true), &parts)
    }

    /// 先頭のヘッダーを返す
    ///
    /// `rewrite_type` なら、ルートが替わるので `Content-Type` から `start` を外して書き直す
    fn header_raw(&self, rewrite_type: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for field in &self.fields {
            if rewrite_type && field.name == "content-type" {
                out.extend_from_slice(
                    format!(
                        "Content-Type: multipart/related;\r\n\ttype=\"text/html\";\r\n\tboundary=\"{}\"\r\n",
                        self.boundary
                    )
                    .as_bytes(),
                );
            } else {
                out.extend_from_slice(field.raw);
            }
        }
        out.extend_from_slice(b"\r\n");
        out
    }

    /// ヘッダーと部分を境界でつなぐ
    fn assemble(&self, header: &[u8], parts: &[Vec<u8>]) -> Vec<u8> {
        let delimiter = format!("--{}", self.boundary);
        let mut out = header.to_vec();
        out.extend_from_slice(self.preamble);
        for part in parts {
            out.extend_from_slice(delimiter.as_bytes());
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(part);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(delimiter.as_bytes());
        out.extend_from_slice(b"--\r\n");
        out.extend_from_slice(self.epilogue);
        out
    }
}

impl Part<'_> {
    /// HTML の部分か
    fn is_html(&self) -> bool {
        field(&self.fields, "content-type")
            .is_some_and(|value| parse_content_type(value).0 == "text/html")
    }

    /// 転送用の符号化を解いた本文を返す
    fn decoded_body(&self) -> Vec<u8> {
        let encoding = field(&self.fields, "content-transfer-encoding")
            .map(|value| value.trim().to_ascii_lowercase());
        match encoding.as_deref() {
            Some("base64") => decode_base64(self.body),
            Some("quoted-printable") => decode_qp(self.body),
            _ => self.body.to_vec(),
        }
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// ヘッダーを読み、(項目, 本文の開始位置) を返す
///
/// 空行でヘッダーが終わる。空行が無ければ全体をヘッダーとみなす
fn parse_fields(bytes: &[u8]) -> (Vec<Field<'_>>, usize) {
    let mut fields: Vec<Field<'_>> = Vec::new();
    let mut pos = 0;
    // 最後の項目の開始位置。折り返しの `raw` はここから取り直す
    let mut field_start = 0;
    while pos < bytes.len() {
        let end = bytes[pos..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(bytes.len(), |at| pos + at + 1);
        let line = &bytes[pos..end];
        let content = line.strip_suffix(b"\n").unwrap_or(line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        if content.is_empty() {
            return (fields, end);
        }
        let text = String::from_utf8_lossy(content);
        if content[0] == b' ' || content[0] == b'\t' {
            if let Some(last) = fields.last_mut() {
                last.value.push(' ');
                last.value.push_str(text.trim());
                // 間に `:` の無い壊れた行があれば、それも含めて元のまま残す
                last.raw = &bytes[field_start..end];
            }
        } else if let Some((name, value)) = text.split_once(':') {
            field_start = pos;
            fields.push(Field {
                name: name.trim().to_ascii_lowercase(),
                value: value.trim().to_owned(),
                raw: line,
            });
        }
        pos = end;
    }
    (fields, bytes.len())
}

/// 名前でヘッダーの値を引く
fn field<'b>(fields: &'b [Field<'_>], name: &str) -> Option<&'b str> {
    fields
        .iter()
        .find(|field| field.name == name)
        .map(|field| field.value.as_str())
}

/// `Content-Type` の値を (小文字の MIME 型, 引数) に分ける
fn parse_content_type(value: &str) -> (String, Vec<(String, String)>) {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in value.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            ';' if !quoted => pieces.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    pieces.push(current);
    let mime = pieces
        .first()
        .map_or_default(|mime| mime.trim().to_ascii_lowercase());
    let params = pieces
        .iter()
        .skip(1)
        .filter_map(|piece| {
            let (name, value) = piece.split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(value);
            Some((name.trim().to_ascii_lowercase(), value.to_owned()))
        })
        .collect();
    (mime, params)
}

/// 名前で引数の値を引く
fn param<'b>(params: &'b [(String, String)], name: &str) -> Option<&'b str> {
    params
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// `<id>` の山括弧を外す
fn strip_angles(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(value)
}

/// 本文を境界で前置き・各部分・後置きに分ける
///
/// 境界の行は行頭の `--境界` で始まり、直後が改行・空白・`--`・本文の終わりのいずれかになる
/// 部分の直後の改行は境界の一部として外す
fn split_parts<'b>(body: &'b [u8], boundary: &str) -> Option<Sections<'b>> {
    let delimiter = format!("--{boundary}");
    let delimiter = delimiter.as_bytes();
    let mut starts = Vec::new();
    let mut pos = 0;
    while let Some(offset) = body[pos..]
        .windows(delimiter.len())
        .position(|window| window == delimiter)
    {
        let at = pos + offset;
        pos = at + delimiter.len();
        let rest = &body[pos..];
        let terminated = matches!(rest.first(), None | Some(b'\r' | b'\n' | b' ' | b'\t'))
            || rest.starts_with(b"--");
        if (at == 0 || body[at - 1] == b'\n') && terminated {
            starts.push(at);
        }
    }
    let first = *starts.first()?;
    let preamble = &body[..first];
    let mut parts = Vec::new();
    let mut epilogue: &[u8] = &[];
    for (index, &start) in starts.iter().enumerate() {
        let after = start + delimiter.len();
        if body[after..].starts_with(b"--") {
            let line_end = body[after..]
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(body.len(), |at| after + at + 1);
            epilogue = &body[line_end..];
            break;
        }
        let content_start = body[after..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(body.len(), |at| after + at + 1);
        let content_end = starts.get(index + 1).map_or(body.len(), |&next| {
            let end = next.saturating_sub(1);
            if end > 0 && body[end - 1] == b'\r' {
                end - 1
            } else {
                end
            }
        });
        parts.push(&body[content_start..content_end.max(content_start)]);
    }
    (!parts.is_empty()).then_some(Sections {
        preamble,
        parts,
        epilogue,
    })
}

/// HTML 部分の `Content-Transfer-Encoding` から本文までを返す
fn html_body(html: &str) -> Vec<u8> {
    let mut out = b"Content-Transfer-Encoding: quoted-printable\r\n\r\n".to_vec();
    out.extend_from_slice(&encode_qp(html.as_bytes()));
    out
}

/// quoted-printable で符号化する
///
/// 改行は CRLF の改行として残し、1 行が上限を超えるところで `=` の折り返しを入れる
fn encode_qp(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 3 / 2);
    let lines: Vec<&[u8]> = bytes.split(|&byte| byte == b'\n').collect();
    for (index, line) in lines.iter().enumerate() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let mut width = 0;
        for (pos, &byte) in line.iter().enumerate() {
            let last = pos + 1 == line.len();
            let literal = (byte.is_ascii_graphic() && byte != b'=')
                || (matches!(byte, b' ' | b'\t') && !last);
            let piece_len = if literal { 1 } else { 3 };
            if width + piece_len > QP_LINE_LIMIT {
                out.extend_from_slice(b"=\r\n");
                width = 0;
            }
            if literal {
                out.push(byte);
            } else {
                out.extend_from_slice(format!("={byte:02X}").as_bytes());
            }
            width += piece_len;
        }
        if index + 1 < lines.len() {
            out.extend_from_slice(b"\r\n");
        }
    }
    out
}

/// quoted-printable を解く
fn decode_qp(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte != b'=' {
            out.push(byte);
            index += 1;
            continue;
        }
        let rest = &bytes[index + 1..];
        if rest.starts_with(b"\r\n") {
            index += 3;
        } else if rest.starts_with(b"\n") {
            index += 2;
        } else if let Some(value) = rest
            .get(..2)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(value);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    out
}

/// base64 を解く (空白と改行は読み飛ばす)
fn decode_base64(bytes: &[u8]) -> Vec<u8> {
    let value = |byte: u8| -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut buffer = 0_u32;
    let mut bits = 0;
    for &byte in bytes {
        if byte == b'=' {
            break;
        }
        let Some(sextet) = value(byte) else {
            continue;
        };
        // 使い終えた上位のビットは捨て、桁あふれさせない
        buffer = ((buffer << 6) | sextet) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits).to_le_bytes()[0]);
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

    /// Chrome が保存する形の MHTML
    const SAMPLE: &str = concat!(
        "From: <Saved by Blink>\r\n",
        "Subject: Sample\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/related;\r\n",
        "\ttype=\"text/html\";\r\n",
        "\tboundary=\"----MultipartBoundary--abc----\"\r\n",
        "\r\n",
        "------MultipartBoundary--abc----\r\n",
        "Content-Type: text/html\r\n",
        "Content-ID: <frame-1@mhtml.blink>\r\n",
        "Content-Transfer-Encoding: quoted-printable\r\n",
        "Content-Location: https://example.com/page\r\n",
        "\r\n",
        "<html><head><meta charset=3D\"utf-8\"></head><body><p>Hello wo=\r\n",
        "rld</p></body></html>\r\n",
        "------MultipartBoundary--abc----\r\n",
        "Content-Type: image/png\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "Content-Location: https://example.com/a.png\r\n",
        "\r\n",
        "iVBORw0KGgo=\r\n",
        "------MultipartBoundary--abc------\r\n",
    );

    /// ルートの HTML を取り出し、quoted-printable を解くこと
    #[test]
    fn parse_reads_root_html() {
        let archive = Archive::parse(SAMPLE.as_bytes()).expect("parse");
        assert_eq!(archive.parts.len(), 2);
        let root = archive.root_html();
        assert_eq!(
            String::from_utf8(root.bytes).expect("utf8"),
            "<html><head><meta charset=\"utf-8\"></head><body><p>Hello world</p></body></html>"
        );
        assert_eq!(root.location.as_deref(), Some("https://example.com/page"));
        assert_eq!(root.charset, None);
    }

    /// ルートを入れ替えてもほかの部分とヘッダーをそのまま残すこと
    #[test]
    fn with_root_keeps_other_parts() {
        let archive = Archive::parse(SAMPLE.as_bytes()).expect("parse");
        let out = archive.with_root("<p>こんにちは</p>");
        let reparsed = Archive::parse(&out).expect("reparse");
        let root = reparsed.root_html();
        assert_eq!(
            String::from_utf8(root.bytes).expect("utf8"),
            "<p>こんにちは</p>"
        );
        assert_eq!(root.charset.as_deref(), Some("utf-8"));
        assert_eq!(root.location.as_deref(), Some("https://example.com/page"));
        assert_eq!(reparsed.parts[1], archive.parts[1]);
        assert!(out.starts_with(b"From: <Saved by Blink>\r\nSubject: Sample\r\n"));
    }

    /// 並べたページをルートにし、原文と訳文を Content-ID の枠として足すこと
    #[test]
    fn with_frames_adds_frame_parts() {
        let archive = Archive::parse(SAMPLE.as_bytes()).expect("parse");
        let out = archive.with_frames("<iframe></iframe>", "<p>a</p>", "<p>b</p>");
        let reparsed = Archive::parse(&out).expect("reparse");
        assert_eq!(reparsed.parts.len(), 4);
        assert_eq!(reparsed.root, 0);
        assert_eq!(
            String::from_utf8(reparsed.root_html().bytes).expect("utf8"),
            "<iframe></iframe>"
        );
        assert_eq!(
            field(&reparsed.parts[2].fields, "content-id"),
            Some("<translated@lokutrans.invalid>")
        );
        assert_eq!(reparsed.parts[3], archive.parts[1]);
    }

    /// `start` があればそれが指す部分をルートにし、境界が無ければ断ること
    #[test]
    fn parse_follows_start_and_rejects_non_multipart() {
        let text = concat!(
            "Content-Type: multipart/related; boundary=b; start=\"<two>\"\r\n\r\n",
            "--b\r\nContent-Type: text/html\r\nContent-ID: <one>\r\n\r\none\r\n",
            "--b\r\nContent-Type: text/html; charset=shift_jis\r\nContent-ID: <two>\r\n\r\ntwo\r\n",
            "--b--\r\n"
        );
        let archive = Archive::parse(text.as_bytes()).expect("parse");
        let root = archive.root_html();
        assert_eq!(root.bytes, b"two");
        assert_eq!(root.charset.as_deref(), Some("shift_jis"));

        assert!(Archive::parse(b"Content-Type: text/html\r\n\r\n<p>x</p>").is_err());
        assert!(
            Archive::parse(b"Content-Type: multipart/related; boundary=z\r\n\r\nnone").is_err()
        );
    }

    /// 境界で始まるだけの本文の行は区切りとみなさないこと
    #[test]
    fn split_ignores_lines_that_only_share_the_boundary_prefix() {
        let text = concat!(
            "Content-Type: multipart/related; boundary=abc\r\n\r\n",
            "--abc \t\r\nContent-Type: text/html\r\n\r\none\r\n--abcdef\r\n--abc-x\r\ntwo\r\n",
            "--abc\nContent-Type: text/plain\n\nthree\n",
            "--abc--"
        );
        let archive = Archive::parse(text.as_bytes()).expect("parse");
        // 行末の空白、LF だけの改行、改行の無い終わりの境界は区切りとして扱う
        assert_eq!(archive.parts.len(), 2);
        assert_eq!(
            archive.root_html().bytes,
            b"one\r\n--abcdef\r\n--abc-x\r\ntwo"
        );
        assert_eq!(archive.parts[1].body, b"three");
    }

    /// 壊れた行を挟んだ折り返しでもヘッダーの元のバイト列が欠けないこと
    #[test]
    fn folded_field_raw_survives_a_broken_line() {
        let header = b"Subject: a\r\nbroken\r\n b\r\n";
        let (fields, _) = parse_fields(header);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "a b");
        assert_eq!(fields[0].raw, header);
    }

    /// quoted-printable を往復させても元に戻り、1 行の上限を守ること
    #[test]
    fn quoted_printable_round_trips() {
        let text = format!("{}\nline = two \n日本語", "a".repeat(200));
        let encoded = encode_qp(text.as_bytes());
        assert!(
            encoded
                .split(|&byte| byte == b'\n')
                .all(|line| line.len() <= QP_LINE_LIMIT + 2)
        );
        let decoded = String::from_utf8(decode_qp(&encoded)).expect("utf8");
        assert_eq!(decoded, text.replace('\n', "\r\n"));
    }

    /// base64 を解くこと
    #[test]
    fn base64_decodes() {
        assert_eq!(decode_base64(b"aGVs\r\nbG8="), b"hello");
        assert_eq!(decode_base64(b"5pel5pys"), "日本".as_bytes());
    }
}
