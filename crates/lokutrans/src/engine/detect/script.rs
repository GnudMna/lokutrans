//! 文字種による言語判定
//!
//! 文字ごとの種別 (仮名・漢字・ハングル) と、文字種スコアから日英と自信を決める処理

use super::{DetectionConfidence, Language, LanguageGuess};

// ======================================================================
// 文字種
// ======================================================================

/// ひらがななら `true`
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - ひらがななら `true`
#[must_use]
pub fn is_hiragana(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{309F}')
}

/// 全角・半角カタカナなら `true`
///
/// 半角の濁点・半濁点 (U+FF9E / U+FF9F) も含む
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - カタカナなら `true`
#[must_use]
pub fn is_katakana(ch: char) -> bool {
    matches!(ch, '\u{30A0}'..='\u{30FF}' | '\u{FF66}'..='\u{FF9F}')
}

/// 仮名 (ひらがなまたはカタカナ) なら `true`
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - 仮名なら `true`
#[must_use]
pub fn is_kana(ch: char) -> bool {
    is_hiragana(ch) || is_katakana(ch)
}

/// 漢字なら `true`
///
/// CJK 統合漢字 (拡張A〜I を含む)・互換漢字・互換漢字補助・々を対象とする。
/// 中国語の漢字も含み、日本語判定では仮名より弱い信号として使う
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - 漢字なら `true`
#[must_use]
pub fn is_kanji(ch: char) -> bool {
    matches!(
        ch,
        '\u{3005}'
            // 拡張A
            | '\u{3400}'..='\u{4DBF}'
            // 基本ブロック
            | '\u{4E00}'..='\u{9FFF}'
            // 互換漢字
            | '\u{F900}'..='\u{FAFF}'
            // 拡張B〜F・I
            | '\u{20000}'..='\u{2EE5D}'
            // 互換漢字補助
            | '\u{2F800}'..='\u{2FA1F}'
            // 拡張G・H
            | '\u{30000}'..='\u{323AF}'
    )
}

/// ハングルなら `true`
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - ハングルなら `true`
#[must_use]
pub fn is_hangul(ch: char) -> bool {
    matches!(ch, '\u{1100}'..='\u{11FF}' | '\u{AC00}'..='\u{D7AF}')
}

/// ひらがな・カタカナ・漢字なら日本語文字とみなす
///
/// 漢字は中国語と共有するため、方向の自動判定では `analyze_language` を使う
///
/// # Arguments
/// * `ch` - 判定する文字
///
/// # Returns
/// * `bool` - 日本語文字なら `true`
#[must_use]
pub fn is_japanese_char(ch: char) -> bool {
    is_kana(ch) || is_kanji(ch)
}

pub(super) struct ScriptCounts {
    hiragana: usize,
    pub(super) katakana: usize,
    kanji: usize,
    latin: usize,
    hangul: usize,
}

impl ScriptCounts {
    pub(super) fn from_text(text: &str) -> Self {
        let mut counts = Self {
            hiragana: 0,
            katakana: 0,
            kanji: 0,
            latin: 0,
            hangul: 0,
        };
        for ch in text.chars() {
            if is_hiragana(ch) {
                counts.hiragana += 1;
            } else if is_katakana(ch) {
                counts.katakana += 1;
            } else if is_kanji(ch) {
                counts.kanji += 1;
            } else if is_hangul(ch) {
                counts.hangul += 1;
            } else if ch.is_ascii_alphabetic() {
                counts.latin += 1;
            }
        }
        counts
    }

    fn kana(&self) -> usize {
        self.hiragana + self.katakana
    }

    /// 仮名を漢字より強く、ひらがなを最重視する
    fn ja_score(&self) -> usize {
        self.hiragana
            .saturating_mul(4)
            .saturating_add(self.katakana.saturating_mul(2))
            .saturating_add(self.kanji)
    }
}

/// 文字種スコアから日本語か英語かを判定する
///
/// ひらがながあれば日本語とする。漢字のみや数字のみは自信を低くする
///
/// # Arguments
/// * `text` - 判定する入力
///
/// # Returns
/// * `LanguageGuess` - 言語と自信
#[must_use]
pub fn analyze_language(text: &str) -> LanguageGuess {
    let counts = ScriptCounts::from_text(text);
    let ja = counts.ja_score();
    let en = counts.latin;
    let kana = counts.kana();
    let language = pick_language(&counts, ja, en);
    let confidence = pick_confidence(&counts, ja, en, kana, language);
    LanguageGuess {
        language,
        confidence,
    }
}

fn pick_language(counts: &ScriptCounts, ja: usize, en: usize) -> Language {
    if counts.hiragana > 0 {
        // 英単語だらけの一文に仮名が 1 字だけ混ざる場合は英語のままにする
        if en > ja.saturating_mul(3) && counts.hiragana <= 2 {
            Language::En
        } else {
            Language::Ja
        }
    } else if counts.hangul > 0 && counts.hangul >= kana_or_kanji(counts) && counts.hangul >= en {
        Language::En
    } else if ja > en {
        Language::Ja
    } else {
        Language::En
    }
}

fn kana_or_kanji(counts: &ScriptCounts) -> usize {
    counts.kana().saturating_add(counts.kanji)
}

fn pick_confidence(
    counts: &ScriptCounts,
    ja: usize,
    en: usize,
    kana: usize,
    language: Language,
) -> DetectionConfidence {
    let scripts = counts.hiragana + counts.katakana + counts.kanji + counts.latin + counts.hangul;
    if scripts == 0 {
        return DetectionConfidence::Low;
    }
    if counts.hangul > 0 && kana == 0 {
        return DetectionConfidence::Low;
    }
    if counts.kanji > 0 && kana == 0 {
        return DetectionConfidence::Low;
    }
    if ja > 0 && en > 0 {
        let stronger = ja.max(en);
        let weaker = ja.min(en);
        if weaker.saturating_mul(2) >= stronger {
            return DetectionConfidence::Low;
        }
    }
    match language {
        Language::Ja if counts.hiragana > 0 || counts.katakana > 0 => DetectionConfidence::High,
        Language::En
            if counts.latin > 0 && counts.kanji == 0 && kana == 0 && counts.hangul == 0 =>
        {
            DetectionConfidence::High
        }
        _ => DetectionConfidence::Low,
    }
}
