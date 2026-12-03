//! 翻訳方向の型
//!
//! 実際に使う方向 (`TranslationDirection`) と、ユーザーが選ぶ方向 (`DirectionMode`) の表示名・コード・変換を持つ

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Language, LanguagePair};

// ======================================================================
// 型
// ======================================================================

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
        let (source, target) = super::languages::split_pair_code(code)?;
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
