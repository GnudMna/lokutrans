//! テキストファイルの文字コードの判定と変換
//!
//! BOM があればそれに従い、無ければ UTF-8 として読めるかを見て、読めなければ `Shift_JIS` (CP932) とみなす
//! EUC-JP のかなは `Shift_JIS` の半角カナとしても読めてしまうため、EUC-JP として読むとかなになるものは断る
//! 保存は UTF-8 に統一する。入力が BOM 付き UTF-8 のときだけ BOM を付ける

use encoding_rs::{EUC_JP, SHIFT_JIS, UTF_16BE, UTF_16LE};

use crate::error::TextFileError;

// ======================================================================
// 定数
// ======================================================================

/// UTF-8 の BOM
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
/// UTF-16 (リトルエンディアン) の BOM
const UTF16_LE_BOM: [u8; 2] = [0xFF, 0xFE];
/// UTF-16 (ビッグエンディアン) の BOM
const UTF16_BE_BOM: [u8; 2] = [0xFE, 0xFF];

// ======================================================================
// 型
// ======================================================================

/// 読み込んだファイルの文字コード
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceEncoding {
    /// BOM なしの UTF-8
    Utf8,
    /// BOM 付きの UTF-8
    Utf8Bom,
    /// UTF-16 (リトルエンディアン)
    Utf16Le,
    /// UTF-16 (ビッグエンディアン)
    Utf16Be,
    /// `Shift_JIS` (CP932)
    ShiftJis,
}

impl SourceEncoding {
    /// 保存するときに BOM を付けるか
    ///
    /// # Arguments
    /// * `self` - 読み込んだ文字コード
    ///
    /// # Returns
    /// * `bool` - 入力が BOM 付き UTF-8 のときだけ `true`
    #[must_use]
    pub const fn writes_bom(self) -> bool {
        matches!(self, Self::Utf8Bom)
    }
}

/// 文字コードを判定して読み込んだ本文
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// 本文 (BOM は含まない)
    pub text: String,
    /// 読み込んだ文字コード
    pub encoding: SourceEncoding,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// ファイルのバイト列を文字列にする
///
/// # Arguments
/// * `bytes` - ファイルの内容
///
/// # Returns
/// * `Result<Decoded, TextFileError>` - 本文と判定した文字コード
///
/// # Errors
/// UTF-8・UTF-16 (BOM あり)・`Shift_JIS` のいずれとしても読めない場合、NUL を含む場合、
/// または EUC-JP で書かれているとみられる場合
pub fn decode(bytes: &[u8]) -> Result<Decoded, TextFileError> {
    if let Some(rest) = bytes.strip_prefix(&UTF8_BOM) {
        let text = std::str::from_utf8(rest).map_err(|_| TextFileError::Encoding)?;
        return Ok(Decoded {
            text: text.to_owned(),
            encoding: SourceEncoding::Utf8Bom,
        });
    }
    if let Some(rest) = bytes.strip_prefix(&UTF16_LE_BOM) {
        return decode_utf16(rest, SourceEncoding::Utf16Le);
    }
    if let Some(rest) = bytes.strip_prefix(&UTF16_BE_BOM) {
        return decode_utf16(rest, SourceEncoding::Utf16Be);
    }
    // BOM の無い UTF-16 やバイナリは、NUL を含むので読み込まない
    if bytes.contains(&0) {
        return Err(TextFileError::Encoding);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(Decoded {
            text: text.to_owned(),
            encoding: SourceEncoding::Utf8,
        });
    }
    let text = SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or(TextFileError::Encoding)?;
    if looks_like_euc_jp(bytes) {
        return Err(TextFileError::Encoding);
    }
    Ok(Decoded {
        text: text.into_owned(),
        encoding: SourceEncoding::ShiftJis,
    })
}

/// 本文を UTF-8 のバイト列にする
///
/// # Arguments
/// * `text` - 保存する本文
/// * `bom` - 先頭に BOM を付けるか
///
/// # Returns
/// * `Vec<u8>` - 保存するバイト列
#[must_use]
pub fn encode(text: &str, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + UTF8_BOM.len());
    if bom {
        bytes.extend_from_slice(&UTF8_BOM);
    }
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

// ======================================================================
// プライベート関数
// ======================================================================

/// `Shift_JIS` として読めたバイト列が、実は EUC-JP で書かれたものかを見る
///
/// EUC-JP のかな (0xA4・0xA5 で始まる 2 バイト) は `Shift_JIS` では半角カナ 2 文字として読めてしまう
/// EUC-JP として厳密に読め、かつかなを含むなら EUC-JP とみなす
/// 本物の `Shift_JIS` でこうなるのは、漢字の多くが EUC-JP では不正な 0x81–0x9F で始まるため、
/// 半角カナと 0xE0 以降で始まる漢字だけの文に限られる
pub(crate) fn looks_like_euc_jp(bytes: &[u8]) -> bool {
    EUC_JP
        .decode_without_bom_handling_and_without_replacement(bytes)
        .is_some_and(|text| text.chars().any(|c| matches!(c, '\u{3041}'..='\u{30FA}')))
}

/// BOM を除いた UTF-16 のバイト列を文字列にする
fn decode_utf16(bytes: &[u8], encoding: SourceEncoding) -> Result<Decoded, TextFileError> {
    let codec = if encoding == SourceEncoding::Utf16Be {
        UTF_16BE
    } else {
        UTF_16LE
    };
    let text = codec
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or(TextFileError::Encoding)?;
    Ok(Decoded {
        text: text.into_owned(),
        encoding,
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// BOM なしの UTF-8 を、そのまま読むこと
    #[test]
    fn decodes_plain_utf8() {
        let decoded = decode("こんにちは, world".as_bytes()).expect("utf8");
        assert_eq!(decoded.text, "こんにちは, world");
        assert_eq!(decoded.encoding, SourceEncoding::Utf8);
        assert!(!decoded.encoding.writes_bom());
    }

    /// BOM 付きの UTF-8 は BOM を本文に含めず、保存時に BOM を戻すこと
    #[test]
    fn decodes_utf8_bom_and_restores_it() {
        let mut bytes = UTF8_BOM.to_vec();
        bytes.extend_from_slice("Hello".as_bytes());
        let decoded = decode(&bytes).expect("bom");
        assert_eq!(decoded.text, "Hello");
        assert_eq!(decoded.encoding, SourceEncoding::Utf8Bom);
        assert_eq!(encode(&decoded.text, decoded.encoding.writes_bom()), bytes);
    }

    /// UTF-8 として不正なバイト列は `Shift_JIS` として読むこと
    #[test]
    fn falls_back_to_shift_jis() {
        let (bytes, _, _) = SHIFT_JIS.encode("日本語のテキスト\r\n");
        assert!(std::str::from_utf8(&bytes).is_err());
        let decoded = decode(&bytes).expect("sjis");
        assert_eq!(decoded.text, "日本語のテキスト\r\n");
        assert_eq!(decoded.encoding, SourceEncoding::ShiftJis);
        // 保存は UTF-8 で、BOM は付けない
        assert_eq!(
            encode(&decoded.text, decoded.encoding.writes_bom()),
            "日本語のテキスト\r\n".as_bytes()
        );
    }

    /// かなが中心の EUC-JP は `Shift_JIS` の半角カナとして読めてしまうが、文字化けさせずに断ること
    #[test]
    fn rejects_kana_only_euc_jp() {
        let (bytes, _, _) = EUC_JP.encode("ひらがなとカタカナ");
        assert!(
            SHIFT_JIS
                .decode_without_bom_handling_and_without_replacement(&bytes)
                .is_some()
        );
        assert!(matches!(decode(&bytes), Err(TextFileError::Encoding)));
        let (bytes, _, _) = EUC_JP.encode("Hello, こんにちは\r\n");
        assert!(matches!(decode(&bytes), Err(TextFileError::Encoding)));
    }

    /// 半角カナを含む `Shift_JIS` は、これまでどおり読むこと
    #[test]
    fn keeps_shift_jis_with_halfwidth_kana() {
        for text in ["ﾃｽﾄ", "ｶﾀｶﾅ", "半角ｶﾅと全角カナ\r\n"] {
            let (bytes, _, _) = SHIFT_JIS.encode(text);
            let decoded = decode(&bytes).expect("sjis");
            assert_eq!(decoded.text, text);
            assert_eq!(decoded.encoding, SourceEncoding::ShiftJis);
        }
    }

    /// UTF-16 は BOM でエンディアンを見分けること
    #[test]
    fn decodes_utf16_with_bom() {
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("Hi あ".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&le).expect("le").text, "Hi あ");
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("Hi あ".encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        let decoded = decode(&be).expect("be");
        assert_eq!(decoded.text, "Hi あ");
        assert_eq!(decoded.encoding, SourceEncoding::Utf16Be);
    }

    /// NUL を含むバイナリや、どの文字コードでも読めないバイト列を断ること
    #[test]
    fn rejects_binary_and_undecodable_bytes() {
        assert!(matches!(
            decode(&[0x89, b'P', b'N', b'G', 0, 1, 2]),
            Err(TextFileError::Encoding)
        ));
        // 先頭バイトだけで終わる Shift_JIS は不正
        assert!(matches!(
            decode(&[b'a', 0x81]),
            Err(TextFileError::Encoding)
        ));
        // 対にならないサロゲートを含む UTF-16 は不正
        assert!(matches!(
            decode(&[0xFF, 0xFE, 0x00, 0xD8]),
            Err(TextFileError::Encoding)
        ));
    }
}
