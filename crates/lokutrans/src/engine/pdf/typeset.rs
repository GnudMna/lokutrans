//! 訳文を矩形へ流し込む
//!
//! 文字幅を測って折り返し、収まらなければ行間を詰めてから文字を小さくする
//! 英数字の並びは単語として分けず、行頭・行末の禁則は前後の文字と組にして守る

// ======================================================================
// 定数
// ======================================================================

/// 行頭に置かない文字
const NO_LINE_START: &str =
    "、。，．・：；？！ー）」』】〕〉》’”ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ々,.)]}:;!?%";
/// 行末に置かない文字
const NO_LINE_END: &str = "（「『【〔〈《‘“([{";
/// 既定の行送り (フォントサイズ比)
const LEADING: f32 = 1.25;
/// 詰めたときの行送り (フォントサイズ比)
const TIGHT_LEADING: f32 = 1.1;
/// 縮小の刻み (pt)
const SHRINK_STEP: f32 = 0.25;
/// 元のサイズに対する縮小の下限
const MIN_SCALE: f32 = 0.5;
/// 縮小の絶対下限 (pt)
const MIN_SIZE: f32 = 4.0;

// ======================================================================
// 型
// ======================================================================

/// 文字の送り幅を返す
pub(crate) trait Measure {
    /// 1pt あたりの送り幅を返す
    ///
    /// # Arguments
    /// * `self` - 計測器
    /// * `ch` - 文字
    ///
    /// # Returns
    /// * `f32` - フォントサイズ 1pt のときの幅 (pt)
    fn advance(&self, ch: char) -> f32;

    /// 文字列の幅を返す
    ///
    /// # Arguments
    /// * `self` - 計測器
    /// * `text` - 文字列
    /// * `size` - フォントサイズ (pt)
    ///
    /// # Returns
    /// * `f32` - 幅 (pt)
    fn width(&self, text: &str, size: f32) -> f32 {
        text.chars().map(|ch| self.advance(ch)).sum::<f32>() * size
    }
}

/// 流し込みの結果
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fitted {
    /// 使うフォントサイズ (pt)
    pub size: f32,
    /// 行送り (pt)
    pub leading: f32,
    /// 折り返した行
    pub lines: Vec<String>,
    /// 下限まで縮めても収まらなかったか
    pub overflow: bool,
}

// ======================================================================
// 関数
// ======================================================================

/// 訳文を幅 `width`・高さ `height` の矩形へ収める
///
/// 元のサイズ・通常の行送りで試し、収まらなければ行送りを詰め、それでも無理なら元の半分まで文字を小さくする
///
/// # Arguments
/// * `text` - 訳文
/// * `measure` - 文字幅の計測器
/// * `width` - 使える幅 (pt)
/// * `height` - 使える高さ (pt)
/// * `size` - 元のフォントサイズ (pt)
///
/// # Returns
/// * `Fitted` - サイズ・行送り・折り返した行
#[must_use]
pub(crate) fn fit(
    text: &str,
    measure: &impl Measure,
    width: f32,
    height: f32,
    size: f32,
) -> Fitted {
    fit_within(text, measure, width, height, size, MIN_SCALE)
}

/// 縮小の下限を指定して訳文を矩形へ収める
///
/// 手順は `fit` と同じ。下限は元のサイズに対する比と絶対下限の大きい方
///
/// # Arguments
/// * `text` - 訳文
/// * `measure` - 文字幅の計測器
/// * `width` - 使える幅 (pt)
/// * `height` - 使える高さ (pt)
/// * `size` - 元のフォントサイズ (pt)
/// * `min_scale` - 元のサイズに対する縮小の下限
///
/// # Returns
/// * `Fitted` - サイズ・行送り・折り返した行。下限でも収まらなければ `overflow`
#[must_use]
pub(crate) fn fit_within(
    text: &str,
    measure: &impl Measure,
    width: f32,
    height: f32,
    size: f32,
    min_scale: f32,
) -> Fitted {
    let floor = (size * min_scale).max(MIN_SIZE).min(size);
    let mut current = size;
    loop {
        for ratio in [LEADING, TIGHT_LEADING] {
            let leading = current * ratio;
            let lines = wrap(text, measure, current, width);
            if block_height(lines.len(), current, leading) <= height + 0.01 {
                return Fitted {
                    size: current,
                    leading,
                    lines,
                    overflow: false,
                };
            }
        }
        if current <= floor {
            let leading = current * TIGHT_LEADING;
            return Fitted {
                size: current,
                leading,
                lines: wrap(text, measure, current, width),
                overflow: true,
            };
        }
        current = (current - SHRINK_STEP).max(floor);
    }
}

/// 行数から組んだ高さを返す (1 行目の上端から最終行の下端まで)
fn block_height(lines: usize, size: f32, leading: f32) -> f32 {
    let extra = u16::try_from(lines.saturating_sub(1)).unwrap_or(u16::MAX);
    size + leading * f32::from(extra)
}

/// 訳文を幅 `width` で折り返す
///
/// 英数字の並びは途中で切らない。幅を超える 1 語だけは文字単位で切る
///
/// # Arguments
/// * `text` - 訳文
/// * `measure` - 文字幅の計測器
/// * `size` - フォントサイズ (pt)
/// * `width` - 使える幅 (pt)
///
/// # Returns
/// * `Vec<String>` - 折り返した行 (行末の空白は除く)
#[must_use]
pub(crate) fn wrap(text: &str, measure: &impl Measure, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.0_f32;
    for token in tokenize(text) {
        let token_width = measure.width(&token, size);
        // 行末に来る空白ははみ出してよいので、収まるかは空白を除いた幅で見る
        let visible_width = measure.width(token.trim_end(), size);
        if !current.is_empty() && current_width + visible_width > width + 0.01 {
            push_line(&mut lines, &current);
            current.clear();
            current_width = 0.0;
            if token.trim().is_empty() {
                continue;
            }
        }
        if current.is_empty() && token_width > width && token.chars().count() > 1 {
            // 1 語だけで幅を超えるときは文字単位で切る
            for ch in token.chars() {
                let ch_width = measure.advance(ch) * size;
                if !current.is_empty() && current_width + ch_width > width + 0.01 {
                    push_line(&mut lines, &current);
                    current.clear();
                    current_width = 0.0;
                }
                current.push(ch);
                current_width += ch_width;
            }
            continue;
        }
        let token = if current.is_empty() {
            token.trim_start().to_owned()
        } else {
            token
        };
        current_width += measure.width(&token, size);
        current.push_str(&token);
    }
    push_line(&mut lines, &current);
    lines
}

fn push_line(lines: &mut Vec<String>, line: &str) {
    let line = line.trim_end();
    if !line.is_empty() {
        lines.push(line.to_owned());
    }
}

/// 折り返しの単位へ分ける
///
/// 英数字と一部の記号の並びは 1 単位にし、後ろの空白も含める。それ以外は 1 文字ずつ
/// 行頭禁則の文字は前の単位へ、行末禁則の文字は次の単位へつなぐ
///
/// # Arguments
/// * `text` - 訳文
///
/// # Returns
/// * `Vec<String>` - 折り返しの単位
#[must_use]
pub(crate) fn tokenize(text: &str) -> Vec<String> {
    let mut raw: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        if is_word_char(ch) {
            word.push(ch);
            continue;
        }
        if ch == ' ' && !word.is_empty() {
            word.push(ch);
            raw.push(std::mem::take(&mut word));
            continue;
        }
        if !word.is_empty() {
            raw.push(std::mem::take(&mut word));
        }
        raw.push(ch.to_string());
    }
    if !word.is_empty() {
        raw.push(word);
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut carry = String::new();
    for token in raw {
        let first = token.chars().next().unwrap_or(' ');
        if NO_LINE_START.contains(first)
            && carry.is_empty()
            && let Some(prev) = tokens.last_mut()
        {
            prev.push_str(&token);
            continue;
        }
        let last = token.chars().last().unwrap_or(' ');
        if token.chars().count() == 1 && NO_LINE_END.contains(last) {
            carry.push_str(&token);
            continue;
        }
        let mut merged = std::mem::take(&mut carry);
        merged.push_str(&token);
        tokens.push(merged);
    }
    if !carry.is_empty() {
        tokens.push(carry);
    }
    tokens
}

/// 単語の一部として切らずに扱う文字か
fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            '_' | '-'
                | '.'
                | '/'
                | '#'
                | '\''
                | '%'
                | '+'
                | '<'
                | '>'
                | '='
                | '['
                | ']'
                | ':'
                | ','
                | '*'
                | '&'
                | '@'
        )
        || (ch.is_alphabetic() && !ch.is_ascii() && !super::extract::is_cjk(ch))
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 半角は 0.5、それ以外は 1.0 の幅とみなす計測器
    struct Fixed;

    impl Measure for Fixed {
        fn advance(&self, ch: char) -> f32 {
            if ch.is_ascii() { 0.5 } else { 1.0 }
        }
    }

    /// 英単語を途中で切らずに折り返すこと
    #[test]
    fn wrap_keeps_words_together() {
        // 1pt あたり半角 0.5 → 10pt で 1 文字 5pt。幅 50pt は 10 文字
        let lines = wrap("alpha beta gamma", &Fixed, 10.0, 50.0);
        assert_eq!(lines, vec!["alpha beta", "gamma"]);
    }

    /// 和文は 1 文字ずつ折り返し、句読点を行頭に置かないこと
    #[test]
    fn wrap_applies_kinsoku() {
        // 10pt で全角 1 文字 10pt。幅 30pt は 3 文字
        // 「、」は前の「う」と組になり、「う、」ごと次の行へ送る
        let lines = wrap("あいう、えお", &Fixed, 10.0, 30.0);
        assert_eq!(lines, vec!["あい", "う、え", "お"]);
    }

    /// 開き括弧を行末に残さないこと
    #[test]
    fn tokenize_attaches_opening_bracket_to_next() {
        assert_eq!(tokenize("あ（い"), vec!["あ", "（い"]);
        assert_eq!(tokenize("あ。い"), vec!["あ。", "い"]);
        assert_eq!(tokenize("GIC の"), vec!["GIC ", "の"]);
    }

    /// 幅を超える 1 語は文字単位で切ること
    #[test]
    fn wrap_breaks_overlong_word() {
        let lines = wrap("abcdefghij", &Fixed, 10.0, 20.0);
        assert_eq!(lines, vec!["abcd", "efgh", "ij"]);
    }

    /// 収まるときは元のサイズのまま使うこと
    #[test]
    fn fit_keeps_size_when_room() {
        let fitted = fit("あいう", &Fixed, 100.0, 20.0, 10.0);
        assert!((fitted.size - 10.0).abs() < f32::EPSILON);
        assert_eq!(fitted.lines, vec!["あいう"]);
        assert!(!fitted.overflow);
    }

    /// 収まらないときは行送りを詰め、それでも無理なら縮小すること
    #[test]
    fn fit_tightens_then_shrinks() {
        // 2 行・10pt: 通常 10+12.5=22.5、詰めて 10+11=21
        let tight = fit("あいうえ", &Fixed, 20.0, 21.0, 10.0);
        assert!((tight.size - 10.0).abs() < f32::EPSILON);
        assert!((tight.leading - 11.0).abs() < 0.01);

        let shrunk = fit("あいうえ", &Fixed, 20.0, 15.0, 10.0);
        assert!(shrunk.size < 10.0);
        assert!(!shrunk.overflow);
    }

    /// 下限まで縮めても収まらなければ溢れとして返すこと
    #[test]
    fn fit_reports_overflow_at_floor() {
        let fitted = fit("あいうえおかきくけこ", &Fixed, 10.0, 5.0, 10.0);
        assert!(fitted.overflow);
        assert!((fitted.size - 5.0).abs() < f32::EPSILON);
    }
}
