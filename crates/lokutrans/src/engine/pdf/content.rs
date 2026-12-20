//! コンテンツストリームの読み取りと、文字を描く命令の差し替え
//!
//! ストリーム全体を組み立て直すと情報が落ちるため、命令の位置だけを調べて対象のバイト列を差し替える

use std::collections::BTreeSet;
use std::ops::Range;

// ======================================================================
// 型
// ======================================================================

/// 命令の引数
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operand {
    /// 数値
    Number(f32),
    /// 名前 (`/` を除き、`#xx` を戻したバイト列)
    Name(Vec<u8>),
    /// 文字列。中身が空でないかだけを持つ
    Text(bool),
    /// 配列・辞書などその他
    Other,
}

/// 命令 1 つ
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Operation {
    /// 命令名
    pub operator: Vec<u8>,
    /// 引数
    pub operands: Vec<Operand>,
    /// 最初の引数から命令名の終わりまでの位置
    pub span: Range<usize>,
}

impl Operation {
    /// 文字を描く命令で、`PDFium` が文字のオブジェクトを作るか
    pub(crate) fn shows_text(&self) -> bool {
        matches!(self.operator.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"")
            && self.operands.contains(&Operand::Text(true))
    }

    /// 引数がすべて数値なら返す
    pub(crate) fn numbers<const N: usize>(&self) -> Option<[f32; N]> {
        let values: Vec<f32> = self
            .operands
            .iter()
            .filter_map(|operand| match operand {
                Operand::Number(value) => Some(*value),
                _ => None,
            })
            .collect();
        values.try_into().ok()
    }
}

/// 引数か命令名の 1 語
enum Token {
    Operand(Operand),
    Operator(Vec<u8>),
    /// 配列・辞書の開き
    Open,
    /// 配列・辞書の閉じ
    Close,
}

/// バイト列の読み取り位置
struct Lexer<'a> {
    data: &'a [u8],
    at: usize,
}

impl Lexer<'_> {
    /// 空白とコメントを飛ばす
    fn skip_blank(&mut self) {
        while let Some(&byte) = self.data.get(self.at) {
            if is_space(byte) {
                self.at += 1;
            } else if byte == b'%' {
                while self
                    .data
                    .get(self.at)
                    .is_some_and(|&byte| byte != b'\n' && byte != b'\r')
                {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }

    /// 区切り文字か空白の手前までを読む
    fn word(&mut self) -> &[u8] {
        let start = self.at;
        while self
            .data
            .get(self.at)
            .is_some_and(|&byte| !is_space(byte) && !is_delimiter(byte))
        {
            self.at += 1;
        }
        &self.data[start..self.at]
    }

    /// 次の 1 語と開始位置を返す
    fn next(&mut self) -> Option<(usize, Token)> {
        self.skip_blank();
        let start = self.at;
        let byte = *self.data.get(self.at)?;
        let token = match byte {
            b'(' => Token::Operand(Operand::Text(self.literal_string())),
            b'<' if self.data.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                Token::Open
            }
            b'>' if self.data.get(self.at + 1) == Some(&b'>') => {
                self.at += 2;
                Token::Close
            }
            b'<' => Token::Operand(Operand::Text(self.hex_string())),
            b'[' => {
                self.at += 1;
                Token::Open
            }
            b']' => {
                self.at += 1;
                Token::Close
            }
            b'/' => {
                self.at += 1;
                let name = decode_name(self.word());
                Token::Operand(Operand::Name(name))
            }
            _ if is_delimiter(byte) => {
                self.at += 1;
                Token::Operand(Operand::Other)
            }
            _ => {
                let word = self.word();
                let number = std::str::from_utf8(word)
                    .ok()
                    .and_then(|text| text.parse::<f32>().ok());
                match number {
                    Some(value) => Token::Operand(Operand::Number(value)),
                    None if matches!(word, b"true" | b"false" | b"null") => {
                        Token::Operand(Operand::Other)
                    }
                    None => Token::Operator(word.to_vec()),
                }
            }
        };
        Some((start, token))
    }

    /// `(...)` を読み、中身があるかを返す
    fn literal_string(&mut self) -> bool {
        self.at += 1;
        let start = self.at;
        let mut depth = 1_usize;
        while let Some(&byte) = self.data.get(self.at) {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return self.at - 1 > start;
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// `<...>` を読み、中身があるかを返す
    fn hex_string(&mut self) -> bool {
        self.at += 1;
        let mut filled = false;
        while let Some(&byte) = self.data.get(self.at) {
            self.at += 1;
            if byte == b'>' {
                break;
            }
            filled |= byte.is_ascii_hexdigit();
        }
        filled
    }

    /// インライン画像の `ID` の後ろから `EI` の終わりまで飛ばす
    fn skip_inline_image(&mut self) {
        // `ID` の直後の空白 1 文字はデータに含まない
        self.at += 1;
        while self.at + 2 <= self.data.len() {
            let ends = &self.data[self.at..self.at + 2] == b"EI"
                && self.at > 0
                && is_space(self.data[self.at - 1])
                && self
                    .data
                    .get(self.at + 2)
                    .is_none_or(|&byte| is_space(byte));
            if ends {
                self.at += 2;
                return;
            }
            self.at += 1;
        }
        self.at = self.data.len();
    }
}

// ======================================================================
// 関数
// ======================================================================

fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// 名前の `#xx` を元のバイトへ戻す
fn decode_name(raw: &[u8]) -> Vec<u8> {
    let mut name = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((&first, tail)) = rest.split_first() {
        let escaped = (first == b'#')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escaped {
            name.push(byte);
            rest = &tail[2..];
        } else {
            name.push(first);
            rest = tail;
        }
    }
    name
}

/// コンテンツストリームを命令の列にする
///
/// インライン画像は読み飛ばす
///
/// # Arguments
/// * `data` - 展開済みのストリーム
///
/// # Returns
/// * `Vec<Operation>` - 現れる順の命令
pub(crate) fn parse(data: &[u8]) -> Vec<Operation> {
    let mut lexer = Lexer { data, at: 0 };
    let mut operations = Vec::new();
    let mut operands = Vec::new();
    let mut start = None;
    let mut depth = 0_usize;
    // 配列の中に中身のある文字列があるか (`TJ` 用)
    let mut array_text = false;
    while let Some((at, token)) = lexer.next() {
        start.get_or_insert(at);
        match token {
            Token::Open => {
                if depth == 0 {
                    array_text = false;
                }
                depth += 1;
            }
            Token::Close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    operands.push(if array_text {
                        Operand::Text(true)
                    } else {
                        Operand::Other
                    });
                }
            }
            Token::Operand(operand) if depth > 0 => {
                array_text |= operand == Operand::Text(true);
            }
            Token::Operand(operand) => operands.push(operand),
            Token::Operator(_) if depth > 0 => {}
            Token::Operator(operator) => {
                if operator == b"ID" {
                    lexer.skip_inline_image();
                }
                operations.push(Operation {
                    operator,
                    operands: std::mem::take(&mut operands),
                    span: start.take().unwrap_or(at)..lexer.at,
                });
            }
        }
    }
    operations
}

/// 指定した順番の文字を描かないようにした内容を返す
///
/// 後ろに続く文字の位置が命令の文字送りに依存するときは、描画モードを非表示にして送りだけ残す
/// それ以外は命令を取り除き、原文がファイルに残らないようにする
///
/// # Arguments
/// * `data` - 展開済みのストリーム
/// * `targets` - 消す命令の順番 (`Operation::shows_text` を満たすものを 0 から数える)
/// * `inherited_mode` - 呼び出し元から引き継ぐ文字の描画モード
///
/// # Returns
/// * `Vec<u8>` - 差し替えた内容
pub(crate) fn hide_text(data: &[u8], targets: &BTreeSet<usize>, inherited_mode: u8) -> Vec<u8> {
    let operations = parse(data);
    let mut mode = inherited_mode;
    let mut saved = Vec::new();
    let mut ordinal = 0;
    let mut out = Vec::with_capacity(data.len());
    let mut copied = 0;
    for (index, operation) in operations.iter().enumerate() {
        match operation.operator.as_slice() {
            b"q" => saved.push(mode),
            b"Q" => mode = saved.pop().unwrap_or(mode),
            b"Tr" => {
                if let Some(&Operand::Number(value)) = operation.operands.first() {
                    mode = (0..=7_u8)
                        .find(|&mode| (f32::from(mode) - value).abs() < 0.5)
                        .unwrap_or(0);
                }
            }
            _ => {}
        }
        if !operation.shows_text() {
            continue;
        }
        let target = targets.contains(&ordinal);
        ordinal += 1;
        if !target {
            continue;
        }
        out.extend_from_slice(&data[copied..operation.span.start]);
        copied = operation.span.end;
        let original = &data[operation.span.clone()];
        if advance_matters(&operations[index + 1..], targets, ordinal) {
            // 切り抜きに使う描画モードでは、切り抜きだけを残す
            let hidden = if mode >= 4 { 7 } else { 3 };
            out.extend_from_slice(format!("{hidden} Tr ").as_bytes());
            out.extend_from_slice(original);
            out.extend_from_slice(format!(" {mode} Tr").as_bytes());
        } else if mode >= 4 {
            out.extend_from_slice(b"7 Tr ");
            out.extend_from_slice(original);
            out.extend_from_slice(format!(" {mode} Tr").as_bytes());
        } else {
            match (operation.operator.as_slice(), operation.operands.as_slice()) {
                (b"'", _) => out.extend_from_slice(b"T*"),
                (b"\"", [Operand::Number(word), Operand::Number(character), _]) => {
                    out.extend_from_slice(format!("{word} Tw {character} Tc T*").as_bytes());
                }
                _ => {}
            }
        }
    }
    out.extend_from_slice(&data[copied..]);
    out
}

/// 位置を指定し直す前に、残す文字が続くか
fn advance_matters(rest: &[Operation], targets: &BTreeSet<usize>, mut ordinal: usize) -> bool {
    for operation in rest {
        if matches!(
            operation.operator.as_slice(),
            b"Td" | b"TD" | b"Tm" | b"T*" | b"ET" | b"'" | b"\""
        ) {
            return false;
        }
        if operation.shows_text() {
            if !targets.contains(&ordinal) {
                return true;
            }
            ordinal += 1;
        }
    }
    false
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn hide(data: &str, targets: &[usize]) -> String {
        let targets = targets.iter().copied().collect();
        String::from_utf8(hide_text(data.as_bytes(), &targets, 0)).expect("utf-8")
    }

    /// 文字列・配列・辞書・コメント・インライン画像の中身を命令と取り違えないこと
    #[test]
    fn parse_skips_nested_contents() {
        let data = b"% Tj\n(a \\) Tj (b)) Tj [(c) -20 <41>] TJ /P <</MCID 0 /T (Tj)>> BDC \
            BI /W 1 ID \x00Tj( EI Q () Tj <> Tj /F#31 Do";
        let operations = parse(data);
        let names: Vec<&[u8]> = operations
            .iter()
            .map(|operation| operation.operator.as_slice())
            .collect();
        let expected: [&[u8]; 9] = [
            b"Tj", b"TJ", b"BDC", b"BI", b"ID", b"Q", b"Tj", b"Tj", b"Do",
        ];
        assert_eq!(names, expected);
        // 空の文字列は `PDFium` がオブジェクトを作らないので数えない
        assert_eq!(operations.iter().filter(|op| op.shows_text()).count(), 2);
        assert_eq!(operations[8].operands, [Operand::Name(b"F1".to_vec())]);
    }

    /// 対象の命令だけを取り除き、ほかのバイト列は変えないこと
    #[test]
    fn hide_text_removes_only_targets() {
        let data = "BT 1 0 0 1 0 0 Tm (one) Tj 0 -12 Td (two) Tj ET";
        assert_eq!(hide(data, &[0]), "BT 1 0 0 1 0 0 Tm  0 -12 Td (two) Tj ET");
        assert_eq!(hide(data, &[]), data);
    }

    /// 残す文字が文字送りに続くときは、非表示にして送りを残すこと
    #[test]
    fn hide_text_keeps_advance_for_following_text() {
        assert_eq!(
            hide("BT (one) Tj (two) Tj ET", &[0]),
            "BT 3 Tr (one) Tj 0 Tr (two) Tj ET"
        );
        // 後ろもすべて消すなら送りは要らない
        assert_eq!(hide("BT (one) Tj (two) Tj ET", &[0, 1]), "BT   ET");
    }

    /// 改行を伴う命令は改行と字間の指定を残すこと
    #[test]
    fn hide_text_keeps_line_breaks() {
        assert_eq!(hide("BT (one) ' ET", &[0]), "BT T* ET");
        assert_eq!(hide("BT 1 2 (one) \" ET", &[0]), "BT 1 Tw 2 Tc T* ET");
    }
}
