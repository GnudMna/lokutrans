//! 言語判定と翻訳方向の解決
//!
//! 仮名を重視した文字種スコアから日英を決め、ユーザー指定の方向モードと組み合わせる
//! 漢字のみ・数字のみなどは自信が低いので、UI で方向の固定を促せる
//! 多言語を訳せる系統 (Hy-MT3) では、訳せる言語の中から原文の言語を推定する (`multilingual`)
//! 翻訳方向の型は `direction`、文字種の判定は `script` に置く

mod direction;
mod languages;
mod multilingual;
mod script;

pub use direction::{DirectionMode, TranslationDirection};
pub use languages::{Language, LanguagePair};
pub use multilingual::guess_source_language;
pub use script::{analyze_language, is_hangul, is_japanese_char, is_kana, is_kanji};

// ======================================================================
// 定数
// ======================================================================

/// 文単位の判定で、英語として単独で扱う最小の語数
///
/// これより短い英字 (`Rust` のような名前や見出し) は、前後の日本語に従わせる
const MIN_STANDALONE_ENGLISH_WORDS: usize = 2;

// ======================================================================
// 型
// ======================================================================

/// 言語判定の自信
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionConfidence {
    /// 仮名がある、またはラテン文字だけのとき
    High,
    /// 漢字のみ・数字のみ・ハングル・日英が拮抗しているとき
    Low,
}

/// 自動判定の結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageGuess {
    /// 採用する言語
    pub language: Language,
    /// 判定の自信
    pub confidence: DetectionConfidence,
}

impl DetectionConfidence {
    /// 自信が低いか
    ///
    /// # Arguments
    /// * `self` - 判定の自信
    ///
    /// # Returns
    /// * `bool` - 低ければ `true`
    #[must_use]
    pub const fn is_low(self) -> bool {
        matches!(self, Self::Low)
    }
}

impl LanguageGuess {
    /// 実際に使う翻訳方向
    ///
    /// # Arguments
    /// * `self` - 自動判定の結果
    ///
    /// # Returns
    /// * `TranslationDirection` - 日本語なら日英、それ以外は日本語へ
    #[must_use]
    pub const fn direction(self) -> TranslationDirection {
        TranslationDirection::with_auto_target(self.language)
    }
}

/// テキストが日本語か英語かを文字種スコアで判定する
///
/// 自信の高低は捨て、採用する言語だけを返す
///
/// # Arguments
/// * `text` - 判定する入力
///
/// # Returns
/// * `Language` - 日本語または英語
#[must_use]
pub fn detect_language(text: &str) -> Language {
    analyze_language(text).language
}

/// 方向モードと入力から、実際の翻訳方向を決める
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向モード
/// * `text` - 自動判定に使う入力
///
/// # Returns
/// * `TranslationDirection` - 実際に使う英日または日英
#[must_use]
pub fn resolve_direction(mode: DirectionMode, text: &str) -> TranslationDirection {
    resolve_direction_in(mode, text, false)
}

/// 方向モードと入力から、訳せる言語の範囲に合わせて実際の翻訳方向を決める
///
/// `multilingual` が `false` のときは英日・日英だけを返す (ほかの言語を含むモードは `DirectionMode::bilingual` で直す)
/// `true` のときは訳せる言語の中から原文の言語を推定する
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向モード
/// * `text` - 自動判定に使う入力
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
///
/// # Returns
/// * `TranslationDirection` - 実際に使う方向
#[must_use]
pub fn resolve_direction_in(
    mode: DirectionMode,
    text: &str,
    multilingual: bool,
) -> TranslationDirection {
    if !multilingual {
        return mode
            .bilingual()
            .fixed()
            .unwrap_or_else(|| analyze_language(text).direction());
    }
    if let Some(direction) = mode.fixed() {
        return direction;
    }
    direction_for_source(mode, guess_source_language(text).language)
}

/// 推定した原文の言語と、固定していない方向モードから方向を決める
///
/// 訳し先だけを固定したモードで、原文が訳し先と同じ言語なら自動の訳し先にする
fn direction_for_source(mode: DirectionMode, source: Language) -> TranslationDirection {
    match mode {
        DirectionMode::Into(target) => TranslationDirection::between(source, target)
            .unwrap_or_else(|| TranslationDirection::with_auto_target(source)),
        _ => TranslationDirection::with_auto_target(source),
    }
}

/// 方向モードと 1 文から、訳せる言語の範囲に合わせてその文を訳す方向を決める
///
/// 自動のときは文ごとに判定する。自信が低い文と、語数の少ないラテン文字の文は
/// 判定の根拠が弱いので `fallback` (文書全体の方向) に従わせる
/// 多言語では、漢字だけの文が従うのは `fallback` の原文が日本語か中国語のときだけで、ほかは中国語として訳す
/// 手動モードでは入力を見ず、固定した方向を返す。`multilingual` の意味は `resolve_direction_in` と同じ
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向モード
/// * `sentence` - 判定する 1 文
/// * `fallback` - 判定の根拠が弱いときに使う方向
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
///
/// # Returns
/// * `TranslationDirection` - その文を訳す方向
#[must_use]
pub fn resolve_sentence_direction_in(
    mode: DirectionMode,
    sentence: &str,
    fallback: TranslationDirection,
    multilingual: bool,
) -> TranslationDirection {
    let mode = if multilingual { mode } else { mode.bilingual() };
    if let Some(direction) = mode.fixed() {
        return direction;
    }
    if multilingual {
        let guess = guess_source_language(sentence);
        // 漢字だけの文は英語やフランス語の文ではないので、漢字を使わない言語の方向には従わせない
        let whole = fallback.source_language();
        let foreign_to_whole =
            guess.language.is_chinese() && whole != Language::Ja && !whole.is_chinese();
        let is_weak = guess.confidence.is_low() && !foreign_to_whole;
        return if is_weak || is_too_short_for_latin(sentence, guess.language) {
            fallback
        } else {
            direction_for_source(mode, guess.language)
        };
    }
    let guess = analyze_language(sentence);
    let too_short_for_english = guess.language == Language::En
        && count_latin_words(sentence) < MIN_STANDALONE_ENGLISH_WORDS;
    if guess.confidence.is_low() || too_short_for_english {
        fallback
    } else {
        guess.direction()
    }
}

/// 訳し先を固定した多言語の翻訳で、主な方向と行ごとの方向を決める
///
/// 訳し先の言語で書かれた行は訳さない (`None`)。主な方向は、訳す行に `whole` があれば `whole`、無ければ先頭の訳す行の方向
/// 全行が訳し先の言語なら何も訳さないことになるので、その場合の扱いは呼び出し側で決める
///
/// # Arguments
/// * `target` - 固定した訳し先
/// * `lines` - 翻訳の単位の並び
/// * `whole` - 文書全体の方向
///
/// # Returns
/// * `(TranslationDirection, Vec<Option<TranslationDirection>>)` - 主な方向と、行ごとの方向
#[must_use]
pub fn resolve_lines_into(
    target: Language,
    lines: &[&str],
    whole: TranslationDirection,
) -> (TranslationDirection, Vec<Option<TranslationDirection>>) {
    let directions: Vec<Option<TranslationDirection>> = lines
        .iter()
        .map(|line| direction_into(target, line, whole))
        .collect();
    let mut translated = directions.iter().flatten().copied();
    let first = translated.next().unwrap_or(whole);
    let primary = if first == whole || translated.any(|direction| direction == whole) {
        whole
    } else {
        first
    };
    (primary, directions)
}

/// 訳し先を固定したときに 1 行を訳す方向を決める。訳さずに残す行は `None`
///
/// 自信が低くても推定した言語で決める (普通の英文も自信が低くなりやすく、文書全体の言語とみなすと訳し残す)
/// 語数の少ないラテン文字の文と、日本語・中国語の文書中の漢字だけの文は、文書全体の言語で書かれたとみなす
fn direction_into(
    target: Language,
    line: &str,
    fallback: TranslationDirection,
) -> Option<TranslationDirection> {
    let guess = guess_source_language(line);
    let whole = fallback.source_language();
    let is_low = guess.confidence.is_low();
    let follows_whole = is_too_short_for_latin(line, guess.language)
        || (is_low && guess.language.is_chinese() && (whole == Language::Ja || whole.is_chinese()));
    let written = if follows_whole { whole } else { guess.language };
    if written == target {
        return None;
    }
    // 推定の根拠が弱いときは、文書全体が訳し先以外の言語ならその方向に従う
    let inherits = follows_whole || (is_low && !written.is_chinese() && whole != target);
    if inherits {
        Some(fallback)
    } else {
        TranslationDirection::between(written, target)
    }
}

/// 語数が少なく、言語を判定する根拠にならないラテン文字の文か
fn is_too_short_for_latin(sentence: &str, guessed: Language) -> bool {
    !guessed.joins_without_space()
        && count_latin_words(sentence) < MIN_STANDALONE_ENGLISH_WORDS
        && sentence
            .chars()
            .all(|ch| !ch.is_alphabetic() || ch.is_ascii())
}

/// 英字を含む語の数を数える
fn count_latin_words(text: &str) -> usize {
    text.split_whitespace()
        .filter(|word| word.chars().any(|ch| ch.is_ascii_alphabetic()))
        .count()
}

/// 自動判定の結果 (言語・自信・方向) を返す
///
/// 手動モードでは自信を `High` とし、入力は見ない
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向モード
/// * `text` - 自動判定に使う入力
///
/// # Returns
/// * `LanguageGuess` - 採用する言語と自信
#[must_use]
pub fn resolve_language(mode: DirectionMode, text: &str) -> LanguageGuess {
    resolve_language_in(mode, text, false)
}

/// 訳せる言語の範囲に合わせて、自動判定の結果 (言語・自信) を返す
///
/// `multilingual` の意味は `resolve_direction_in` と同じ。手動モードでは自信を `High` とし、入力は見ない
///
/// # Arguments
/// * `mode` - ユーザーが選んだ方向モード
/// * `text` - 自動判定に使う入力
/// * `multilingual` - 多言語を訳せる系統 (Hy-MT3) か
///
/// # Returns
/// * `LanguageGuess` - 採用する言語と自信
#[must_use]
pub fn resolve_language_in(mode: DirectionMode, text: &str, multilingual: bool) -> LanguageGuess {
    let mode = if multilingual { mode } else { mode.bilingual() };
    if let Some(direction) = mode.fixed() {
        return LanguageGuess {
            language: direction.source_language(),
            confidence: DetectionConfidence::High,
        };
    }
    if multilingual {
        let guess = guess_source_language(text);
        return LanguageGuess {
            language: guess.language,
            confidence: guess.confidence,
        };
    }
    analyze_language(text)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
