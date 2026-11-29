//! Hy-MT3 向けの多言語の原文の推定
//!
//! 仮名があれば日本語、ハングルが多ければ韓国語とし、それ以外は whatlang で訳せる言語の中から推定する
//! 中国語は簡体字だけ・繁体字だけにある字の数で簡体と繁体を分ける

use std::sync::OnceLock;

use whatlang::{Detector, Lang};

use super::{DetectionConfidence, Language, analyze_language, is_hangul, is_kana};

// ======================================================================
// 定数
// ======================================================================

/// 簡体字だけで使う、よく出る字
const SIMPLIFIED_ONLY: &str =
    "们这说时国会来对发学东车门见长书开问关经电后为过还没让现间动体实点业种应边进头样";
/// 繁体字だけで使う、よく出る字 (`SIMPLIFIED_ONLY` と同じ順の対応)
const TRADITIONAL_ONLY: &str =
    "們這說時國會來對發學東車門見長書開問關經電後為過還沒讓現間動體實點業種應邊進頭樣";

// ======================================================================
// 型
// ======================================================================

/// 多言語の推定結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceGuess {
    /// 推定した言語
    pub language: Language,
    /// 推定の自信
    pub confidence: DetectionConfidence,
}

// ======================================================================
// 関数
// ======================================================================

/// 原文の言語を、訳せる言語の中から推定する
///
/// 仮名を含む文は日本語、ハングルが主な文は韓国語とする。推定できなければ英語・日本語の判定に従う
///
/// # Arguments
/// * `text` - 推定する原文
///
/// # Returns
/// * `SourceGuess` - 推定した言語と自信
#[must_use]
pub fn guess_source_language(text: &str) -> SourceGuess {
    let bilingual = analyze_language(text);
    if text.chars().any(is_kana) && bilingual.language == Language::Ja {
        return SourceGuess {
            language: Language::Ja,
            confidence: bilingual.confidence,
        };
    }
    if is_mostly_hangul(text) {
        return SourceGuess {
            language: Language::Ko,
            confidence: DetectionConfidence::High,
        };
    }
    match detector().detect(text) {
        Some(info) => {
            let language = map_lang(info.lang(), text);
            let confidence = if info.is_reliable() {
                DetectionConfidence::High
            } else {
                DetectionConfidence::Low
            };
            SourceGuess {
                language,
                confidence,
            }
        }
        None => SourceGuess {
            language: bilingual.language,
            confidence: DetectionConfidence::Low,
        },
    }
}

/// 訳せる言語だけを候補にした whatlang の判定器
fn detector() -> &'static Detector {
    static DETECTOR: OnceLock<Detector> = OnceLock::new();
    DETECTOR.get_or_init(|| {
        Detector::with_allowlist(vec![
            Lang::Eng,
            Lang::Jpn,
            Lang::Cmn,
            Lang::Kor,
            Lang::Fra,
            Lang::Deu,
            Lang::Spa,
            Lang::Por,
            Lang::Ita,
            Lang::Rus,
            Lang::Ara,
            Lang::Hin,
            Lang::Ind,
            Lang::Vie,
            Lang::Tha,
            Lang::Tur,
            Lang::Nld,
            Lang::Pol,
            Lang::Ukr,
            Lang::Tgl,
            Lang::Ces,
            Lang::Swe,
            Lang::Dan,
            Lang::Fin,
            Lang::Nob,
            Lang::Ell,
            Lang::Hun,
            Lang::Heb,
        ])
    })
}

/// whatlang の言語を訳せる言語へ写す
///
/// マレー語は whatlang に無く、インドネシア語と判定される。中国語は字で簡体と繁体を分ける
fn map_lang(lang: Lang, text: &str) -> Language {
    match lang {
        Lang::Jpn => Language::Ja,
        Lang::Cmn => chinese_variant(text),
        Lang::Kor => Language::Ko,
        Lang::Fra => Language::Fr,
        Lang::Deu => Language::De,
        Lang::Spa => Language::Es,
        Lang::Por => Language::Pt,
        Lang::Ita => Language::It,
        Lang::Rus => Language::Ru,
        Lang::Ara => Language::Ar,
        Lang::Hin => Language::Hi,
        Lang::Ind => Language::Id,
        Lang::Vie => Language::Vi,
        Lang::Tha => Language::Th,
        Lang::Tur => Language::Tr,
        Lang::Nld => Language::Nl,
        Lang::Pol => Language::Pl,
        Lang::Ukr => Language::Uk,
        Lang::Tgl => Language::Tl,
        Lang::Ces => Language::Cs,
        Lang::Swe => Language::Sv,
        Lang::Dan => Language::Da,
        Lang::Fin => Language::Fi,
        Lang::Nob => Language::Nb,
        Lang::Ell => Language::El,
        Lang::Hun => Language::Hu,
        Lang::Heb => Language::He,
        // 候補に入れていない言語は来ないが、来たら英語として扱う
        _ => Language::En,
    }
}

/// 中国語の文が簡体字か繁体字かを決める
///
/// 繁体字だけの字が簡体字だけの字より多ければ繁体字とする。同数なら簡体字
fn chinese_variant(text: &str) -> Language {
    let simplified = text
        .chars()
        .filter(|ch| SIMPLIFIED_ONLY.contains(*ch))
        .count();
    let traditional = text
        .chars()
        .filter(|ch| TRADITIONAL_ONLY.contains(*ch))
        .count();
    if traditional > simplified {
        Language::ZhHant
    } else {
        Language::ZhHans
    }
}

/// 字の過半がハングルか (空白・記号・数字は数えない)
fn is_mostly_hangul(text: &str) -> bool {
    let letters = text.chars().filter(|ch| ch.is_alphabetic()).count();
    let hangul = text.chars().filter(|ch| is_hangul(*ch)).count();
    letters > 0 && hangul.saturating_mul(2) > letters
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(text: &str) -> Language {
        guess_source_language(text).language
    }

    /// 主な言語の文を推定できること
    #[test]
    fn guesses_major_languages() {
        assert_eq!(
            guess("今日はいい天気ですね。散歩に行きましょう。"),
            Language::Ja
        );
        assert_eq!(
            guess("The weather is nice today, so let's go for a walk."),
            Language::En
        );
        assert_eq!(
            guess("Il fait beau aujourd'hui, allons nous promener dans le parc."),
            Language::Fr
        );
        assert_eq!(
            guess("Heute ist das Wetter schön, lass uns im Park spazieren gehen."),
            Language::De
        );
        assert_eq!(
            guess("Hoy hace buen tiempo, vamos a dar un paseo por el parque."),
            Language::Es
        );
        assert_eq!(
            guess("Сегодня хорошая погода, давайте погуляем в парке."),
            Language::Ru
        );
        assert_eq!(
            guess("오늘은 날씨가 좋네요. 공원에 산책하러 갑시다."),
            Language::Ko
        );
        assert_eq!(guess("วันนี้อากาศดี ไปเดินเล่นที่สวนกันเถอะ"), Language::Th);
    }

    /// 中国語を簡体字と繁体字に分けること
    #[test]
    fn splits_simplified_and_traditional_chinese() {
        assert_eq!(
            guess("我们今天在这里说话，时间过得很快。"),
            Language::ZhHans
        );
        assert_eq!(
            guess("我們今天在這裡說話，時間過得很快。"),
            Language::ZhHant
        );
    }

    /// 推定できない入力は英語・日本語の判定に従い、自信を低くすること
    #[test]
    fn falls_back_to_bilingual_guess() {
        let digits = guess_source_language("12345");
        assert_eq!(digits.language, Language::En);
        assert!(digits.confidence.is_low());
    }
}
