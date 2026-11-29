//! 言語判定と翻訳方向の解決
//!
//! 仮名を重視した文字種スコアから日英を決め、ユーザー指定の方向モードと組み合わせる
//! 漢字のみ・数字のみなどは自信が低いので、UI で方向の固定を促せる
//! 多言語を訳せる系統 (Hy-MT3) では、訳せる言語の中から原文の言語を推定する (`multilingual`)

mod languages;
mod multilingual;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use languages::{Language, LanguagePair};
pub use multilingual::guess_source_language;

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

/// 実際に使う翻訳方向
///
/// 保存と画面では `{原文}-{訳文}` の言語コード (`en-ja` / `fr-ja` など) で表す
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TranslationDirection {
    /// 英語から日本語
    EnJa,
    /// 日本語から英語
    JaEn,
    /// 英日・日英以外の言語の組 (Hy-MT3 だけが訳せる)
    Other(LanguagePair),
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

impl TranslationDirection {
    /// 2 つの言語から方向を作る
    ///
    /// 英日・日英は `EnJa` / `JaEn` にそろえる
    ///
    /// # Arguments
    /// * `source` - 原文の言語
    /// * `target` - 訳文の言語
    ///
    /// # Returns
    /// * `Option<Self>` - 同じ言語どうしなら `None`
    #[must_use]
    pub const fn between(source: Language, target: Language) -> Option<Self> {
        match (source, target) {
            (Language::En, Language::Ja) => Some(Self::EnJa),
            (Language::Ja, Language::En) => Some(Self::JaEn),
            _ => match LanguagePair::new(source, target) {
                Some(pair) => Some(Self::Other(pair)),
                None => None,
            },
        }
    }

    /// 原文の言語から、訳し先を自動で選んだ方向を作る
    ///
    /// 日本語は英語へ、それ以外は日本語へ訳す
    ///
    /// # Arguments
    /// * `source` - 原文の言語
    ///
    /// # Returns
    /// * `Self` - 自動で選んだ方向
    #[must_use]
    pub const fn with_auto_target(source: Language) -> Self {
        let target = if matches!(source, Language::Ja) {
            Language::En
        } else {
            Language::Ja
        };
        match Self::between(source, target) {
            Some(direction) => direction,
            // 原文と訳文は必ず違う言語なので来ない
            None => Self::EnJa,
        }
    }

    /// 方向の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `String` - `英→日` / `日→英`、ほかの組は `フランス語→日本語` のような表示
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::EnJa => "英→日".to_owned(),
            Self::JaEn => "日→英".to_owned(),
            Self::Other(pair) => format!("{}→{}", pair.source().label(), pair.target().label()),
        }
    }

    /// 逆の方向を返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `TranslationDirection` - 原文と訳文の言語を入れ替えた方向
    #[must_use]
    pub const fn opposite(self) -> Self {
        match Self::between(self.target_language(), self.source_language()) {
            Some(direction) => direction,
            // 原文と訳文は必ず違う言語なので来ない
            None => self,
        }
    }

    /// 固定方向のモードへ写す
    ///
    /// # Arguments
    /// * `self` - 実際に使う方向
    ///
    /// # Returns
    /// * `DirectionMode` - `Auto` ではない固定方向
    #[must_use]
    pub const fn as_mode(self) -> DirectionMode {
        match self {
            Self::EnJa => DirectionMode::EnJa,
            Self::JaEn => DirectionMode::JaEn,
            Self::Other(pair) => DirectionMode::Pair(pair),
        }
    }

    /// 訳文の言語コードを返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `&'static str` - 英日なら `ja`、日英なら `en`
    #[must_use]
    pub const fn target_code(self) -> &'static str {
        self.target_language().code()
    }

    /// 原文の言語を返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `Language` - 英日なら英語、日英なら日本語
    #[must_use]
    pub const fn source_language(self) -> Language {
        match self {
            Self::EnJa => Language::En,
            Self::JaEn => Language::Ja,
            Self::Other(pair) => pair.source(),
        }
    }

    /// 訳文の言語を返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `Language` - 英日なら日本語、日英なら英語
    #[must_use]
    pub const fn target_language(self) -> Language {
        match self {
            Self::EnJa => Language::Ja,
            Self::JaEn => Language::En,
            Self::Other(pair) => pair.target(),
        }
    }

    /// 英日か日英か (FuguMT・quickmt でも訳せる方向か)
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `bool` - 英日・日英なら `true`
    #[must_use]
    pub const fn is_en_ja(self) -> bool {
        matches!(self, Self::EnJa | Self::JaEn)
    }

    /// 保存と画面で使うコードを返す
    ///
    /// # Arguments
    /// * `self` - 実際に使う翻訳方向
    ///
    /// # Returns
    /// * `String` - `en-ja` / `fr-ja` など
    #[must_use]
    pub fn code(self) -> String {
        format!(
            "{}-{}",
            self.source_language().code(),
            self.target_language().code()
        )
    }

    /// コードから方向を返す
    ///
    /// # Arguments
    /// * `code` - `code` が返す形のコード
    ///
    /// # Returns
    /// * `Option<Self>` - 形が違う、または同じ言語どうしなら `None`
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        let (source, target) = languages::split_pair_code(code)?;
        Self::between(source, target)
    }
}

impl std::fmt::Display for TranslationDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

impl Serialize for TranslationDirection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.code())
    }
}

impl<'de> Deserialize<'de> for TranslationDirection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Self::from_code(&code)
            .ok_or_else(|| serde::de::Error::custom(format!("知らない翻訳方向です: {code}")))
    }
}

/// 「訳す元: 自動」で訳し先だけを決めたモードのコードの接頭辞
const INTO_PREFIX: &str = "auto-";

/// ユーザーが選ぶ翻訳方向
///
/// 保存と画面では `auto` / `en-ja` / `fr-ja` / `auto-fr` のようなコードで表す
/// 画面の型では `string` として書き出す (`webui` の各フィールドで `#[ts(type = "string")]` を付ける)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DirectionMode {
    /// 入力から自動判定する (日本語なら英語へ、それ以外は日本語へ)
    #[default]
    Auto,
    /// 英語から日本語へ固定する
    EnJa,
    /// 日本語から英語へ固定する
    JaEn,
    /// 英日・日英以外の言語の組に固定する (Hy-MT3 だけが訳せる)
    Pair(LanguagePair),
    /// 原文は自動判定し、訳し先だけを固定する。原文が訳し先と同じ言語なら自動の訳し先にする
    Into(Language),
}

impl DirectionMode {
    /// 固定した方向を返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `Option<TranslationDirection>` - 手動モードなら固定した方向。`Auto` は `None`
    #[must_use]
    pub const fn fixed(self) -> Option<TranslationDirection> {
        match self {
            Self::Auto | Self::Into(_) => None,
            Self::EnJa => Some(TranslationDirection::EnJa),
            Self::JaEn => Some(TranslationDirection::JaEn),
            Self::Pair(pair) => Some(TranslationDirection::Other(pair)),
        }
    }

    /// 訳す元と訳し先の選択からモードを作る
    ///
    /// 訳し先が自動なら、日本語は英語へ、それ以外は日本語へ訳す固定方向にする
    /// 訳す元と訳し先が同じ言語なら、訳し先を自動とみなす
    ///
    /// # Arguments
    /// * `source` - 訳す元。`None` は自動判定
    /// * `target` - 訳し先。`None` は自動
    ///
    /// # Returns
    /// * `Self` - 選択に合うモード
    #[must_use]
    pub const fn from_choices(source: Option<Language>, target: Option<Language>) -> Self {
        match (source, target) {
            (None, None) => Self::Auto,
            (None, Some(target)) => Self::Into(target),
            (Some(source), Some(target)) => match TranslationDirection::between(source, target) {
                Some(direction) => direction.as_mode(),
                None => TranslationDirection::with_auto_target(source).as_mode(),
            },
            (Some(source), None) => TranslationDirection::with_auto_target(source).as_mode(),
        }
    }

    /// 訳す元の選択を返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `Option<Language>` - 固定した原文の言語。自動判定なら `None`
    #[must_use]
    pub const fn source_choice(self) -> Option<Language> {
        match self.fixed() {
            Some(direction) => Some(direction.source_language()),
            None => None,
        }
    }

    /// 訳し先の選択を返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `Option<Language>` - 固定した訳文の言語。自動なら `None`
    #[must_use]
    pub const fn target_choice(self) -> Option<Language> {
        match self {
            Self::Auto => None,
            Self::Into(target) => Some(target),
            Self::EnJa | Self::JaEn | Self::Pair(_) => match self.fixed() {
                Some(direction) => Some(direction.target_language()),
                None => None,
            },
        }
    }

    /// 英語・日本語以外を含み、Hy-MT3 でしか訳せないモードか
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `bool` - ほかの言語の組か、英語・日本語以外への訳し先を固定していれば `true`
    #[must_use]
    pub const fn is_multilingual(self) -> bool {
        match self {
            Self::Auto | Self::EnJa | Self::JaEn => false,
            Self::Pair(_) => true,
            Self::Into(target) => !target.is_en_or_ja(),
        }
    }

    /// 英語と日本語だけを訳す系統 (FuguMT・quickmt) で使えるモードへ直す
    ///
    /// 訳し先だけを英語・日本語に固定したモードは英日・日英の固定にし、ほかの言語を含むモードは自動にする
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `Self` - `Auto` / `EnJa` / `JaEn` のいずれか
    #[must_use]
    pub const fn bilingual(self) -> Self {
        match self {
            Self::EnJa | Self::Into(Language::Ja) => Self::EnJa,
            Self::JaEn | Self::Into(Language::En) => Self::JaEn,
            Self::Auto | Self::Pair(_) | Self::Into(_) => Self::Auto,
        }
    }

    /// 方向モードの表示名を返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `String` - UI 向けの表示名
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Auto => "自動".to_owned(),
            Self::Into(target) => format!("自動→{}", target.label()),
            Self::EnJa | Self::JaEn | Self::Pair(_) => self
                .fixed()
                .map_or_else(String::new, TranslationDirection::label),
        }
    }

    /// 方向モードの短い説明を返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `String` - ホバー説明向けの文言
    #[must_use]
    pub fn description(self) -> String {
        match self {
            Self::Auto => {
                "仮名を重視して英日・日英を決めます。漢字のみなど自信が低いときはヒントが出ます"
                    .to_owned()
            }
            Self::EnJa => "英語から日本語へ翻訳します".to_owned(),
            Self::JaEn => "日本語から英語へ翻訳します".to_owned(),
            Self::Pair(pair) => format!(
                "{}から{}へ翻訳します (Hy-MT3)",
                pair.source().label(),
                pair.target().label()
            ),
            Self::Into(target) => format!("原文の言語を推定し、{}へ翻訳します", target.label()),
        }
    }

    /// 保存と画面で使うコードを返す
    ///
    /// # Arguments
    /// * `self` - ユーザーが選んだ方向モード
    ///
    /// # Returns
    /// * `String` - `auto` / `en-ja` / `fr-ja` / `auto-fr` など
    #[must_use]
    pub fn code(self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::Into(target) => format!("{INTO_PREFIX}{}", target.code()),
            Self::EnJa | Self::JaEn | Self::Pair(_) => self
                .fixed()
                .map_or_else(String::new, TranslationDirection::code),
        }
    }

    /// コードからモードを返す
    ///
    /// # Arguments
    /// * `code` - `code` が返す形のコード
    ///
    /// # Returns
    /// * `Option<Self>` - 形が違えば `None`
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        if code == "auto" {
            return Some(Self::Auto);
        }
        if let Some(target) = code.strip_prefix(INTO_PREFIX) {
            return Language::from_code(target).map(Self::Into);
        }
        TranslationDirection::from_code(code).map(TranslationDirection::as_mode)
    }
}

impl Serialize for DirectionMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.code())
    }
}

impl<'de> Deserialize<'de> for DirectionMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Self::from_code(&code)
            .ok_or_else(|| serde::de::Error::custom(format!("知らない翻訳方向です: {code}")))
    }
}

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

struct ScriptCounts {
    hiragana: usize,
    katakana: usize,
    kanji: usize,
    latin: usize,
    hangul: usize,
}

impl ScriptCounts {
    fn from_text(text: &str) -> Self {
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
        let too_short_for_latin = !guess.language.joins_without_space()
            && count_latin_words(sentence) < MIN_STANDALONE_ENGLISH_WORDS
            && sentence
                .chars()
                .all(|ch| !ch.is_alphabetic() || ch.is_ascii());
        return if guess.confidence.is_low() || too_short_for_latin {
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
