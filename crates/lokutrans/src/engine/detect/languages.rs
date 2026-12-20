//! 訳せる言語の一覧と、言語の組
//!
//! FuguMT・quickmt は英語と日本語だけ、Hy-MT3 は一覧のすべてを訳せる
//! 保存や画面とのやり取りには言語コード (`ja` / `zh-hant` など) を使う

use serde::{Deserialize, Deserializer, Serialize, Serializer};

// ======================================================================
// 型
// ======================================================================

/// 言語
///
/// 並びは画面の選択肢の順 (日本語・英語のあとに話者の多い順を目安に並べる)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Language {
    /// 日本語
    Ja,
    /// 英語
    En,
    /// 中国語 (簡体字)
    ZhHans,
    /// 中国語 (繁体字)
    ZhHant,
    /// 韓国語
    Ko,
    /// フランス語
    Fr,
    /// ドイツ語
    De,
    /// スペイン語
    Es,
    /// ポルトガル語
    Pt,
    /// イタリア語
    It,
    /// ロシア語
    Ru,
    /// アラビア語
    Ar,
    /// ヒンディー語
    Hi,
    /// インドネシア語
    Id,
    /// ベトナム語
    Vi,
    /// タイ語
    Th,
    /// トルコ語
    Tr,
    /// オランダ語
    Nl,
    /// ポーランド語
    Pl,
    /// ウクライナ語
    Uk,
    /// マレー語
    Ms,
    /// フィリピノ語
    Tl,
    /// チェコ語
    Cs,
    /// スウェーデン語
    Sv,
    /// デンマーク語
    Da,
    /// フィンランド語
    Fi,
    /// ノルウェー語 (ブークモール)
    Nb,
    /// ギリシャ語
    El,
    /// ハンガリー語
    Hu,
    /// ヘブライ語
    He,
}

/// 言語ごとの固定情報
struct LanguageInfo {
    /// 保存と画面で使うコード
    code: &'static str,
    /// 画面に出す名前
    label: &'static str,
    /// 英語の依頼文に書く言語名 (モデルカードの表記)
    english: &'static str,
    /// 中国語の依頼文に書く言語名 (モデルカードの表記)
    chinese: &'static str,
}

impl Language {
    /// 訳せるすべての言語 (画面に並べる順)
    pub const ALL: [Self; 30] = [
        Self::Ja,
        Self::En,
        Self::ZhHans,
        Self::ZhHant,
        Self::Ko,
        Self::Fr,
        Self::De,
        Self::Es,
        Self::Pt,
        Self::It,
        Self::Ru,
        Self::Ar,
        Self::Hi,
        Self::Id,
        Self::Vi,
        Self::Th,
        Self::Tr,
        Self::Nl,
        Self::Pl,
        Self::Uk,
        Self::Ms,
        Self::Tl,
        Self::Cs,
        Self::Sv,
        Self::Da,
        Self::Fi,
        Self::Nb,
        Self::El,
        Self::Hu,
        Self::He,
    ];

    /// 言語ごとの固定情報
    const fn info(self) -> LanguageInfo {
        let (code, label, english, chinese) = match self {
            Self::Ja => ("ja", "日本語", "Japanese", "日语"),
            Self::En => ("en", "英語", "English", "英语"),
            Self::ZhHans => ("zh", "中国語 (簡体字)", "Chinese", "中文"),
            Self::ZhHant => (
                "zh-hant",
                "中国語 (繁体字)",
                "Traditional Chinese",
                "繁体中文",
            ),
            Self::Ko => ("ko", "韓国語", "Korean", "韩语"),
            Self::Fr => ("fr", "フランス語", "French", "法语"),
            Self::De => ("de", "ドイツ語", "German", "德语"),
            Self::Es => ("es", "スペイン語", "Spanish", "西班牙语"),
            Self::Pt => ("pt", "ポルトガル語", "Portuguese", "葡萄牙语"),
            Self::It => ("it", "イタリア語", "Italian", "意大利语"),
            Self::Ru => ("ru", "ロシア語", "Russian", "俄语"),
            Self::Ar => ("ar", "アラビア語", "Arabic", "阿拉伯语"),
            Self::Hi => ("hi", "ヒンディー語", "Hindi", "印地语"),
            Self::Id => ("id", "インドネシア語", "Indonesian", "印尼语"),
            Self::Vi => ("vi", "ベトナム語", "Vietnamese", "越南语"),
            Self::Th => ("th", "タイ語", "Thai", "泰语"),
            Self::Tr => ("tr", "トルコ語", "Turkish", "土耳其语"),
            Self::Nl => ("nl", "オランダ語", "Dutch", "荷兰语"),
            Self::Pl => ("pl", "ポーランド語", "Polish", "波兰语"),
            Self::Uk => ("uk", "ウクライナ語", "Ukrainian", "乌克兰语"),
            Self::Ms => ("ms", "マレー語", "Malay", "马来语"),
            Self::Tl => ("tl", "フィリピノ語", "Filipino", "菲律宾语"),
            Self::Cs => ("cs", "チェコ語", "Czech", "捷克语"),
            Self::Sv => ("sv", "スウェーデン語", "Swedish", "瑞典语"),
            Self::Da => ("da", "デンマーク語", "Danish", "丹麦语"),
            Self::Fi => ("fi", "フィンランド語", "Finnish", "芬兰语"),
            Self::Nb => ("nb", "ノルウェー語", "Norwegian", "挪威语"),
            Self::El => ("el", "ギリシャ語", "Greek", "希腊语"),
            Self::Hu => ("hu", "ハンガリー語", "Hungarian", "匈牙利语"),
            Self::He => ("he", "ヘブライ語", "Hebrew", "希伯来语"),
        };
        LanguageInfo {
            code,
            label,
            english,
            chinese,
        }
    }

    /// 保存と画面で使う言語コードを返す
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `&'static str` - `ja` / `en` / `zh-hant` など
    #[must_use]
    pub const fn code(self) -> &'static str {
        self.info().code
    }

    /// 言語コードから言語を返す
    ///
    /// # Arguments
    /// * `code` - `code` が返す形の言語コード
    ///
    /// # Returns
    /// * `Option<Self>` - 一覧に無ければ `None`
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| language.code() == code)
    }

    /// 言語の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名 (`日本語` など)
    #[must_use]
    pub const fn label(self) -> &'static str {
        self.info().label
    }

    /// 英語の依頼文に書く言語名を返す
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `&'static str` - `Japanese` など
    #[must_use]
    pub const fn english_name(self) -> &'static str {
        self.info().english
    }

    /// 中国語の依頼文に書く言語名を返す
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `&'static str` - `日语` など
    #[must_use]
    pub const fn chinese_name(self) -> &'static str {
        self.info().chinese
    }

    /// 中国語 (簡体字・繁体字) か
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `bool` - 中国語なら `true`
    #[must_use]
    pub const fn is_chinese(self) -> bool {
        matches!(self, Self::ZhHans | Self::ZhHant)
    }

    /// 文と文を空白を挟まずにつなぐ言語か
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `bool` - 日本語・中国語・タイ語なら `true`
    #[must_use]
    pub const fn joins_without_space(self) -> bool {
        matches!(self, Self::Ja | Self::ZhHans | Self::ZhHant | Self::Th)
    }

    /// PDF の訳文として正しく描けない言語か
    ///
    /// タイ語・ヒンディー語は候補フォントにグリフが無く、アラビア語・ヘブライ語は右から左への並べ替えと字形の連結を行わない
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `bool` - PDF の訳し先にできなければ `true`
    #[must_use]
    pub const fn is_unsupported_in_pdf(self) -> bool {
        matches!(self, Self::Ar | Self::He | Self::Hi | Self::Th)
    }

    /// FuguMT・quickmt でも訳せる言語 (英語か日本語) か
    ///
    /// # Arguments
    /// * `self` - 言語
    ///
    /// # Returns
    /// * `bool` - 英語か日本語なら `true`
    #[must_use]
    pub const fn is_en_or_ja(self) -> bool {
        matches!(self, Self::En | Self::Ja)
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Self::from_code(&code)
            .ok_or_else(|| serde::de::Error::custom(format!("知らない言語コードです: {code}")))
    }
}

/// 英語と日本語の組以外の、違う 2 言語の組
///
/// 英日・日英は `TranslationDirection::EnJa` / `JaEn` で表すため、この型には入れない
/// 作れるのは `TranslationDirection::between` だけ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguagePair {
    source: Language,
    target: Language,
}

impl LanguagePair {
    /// 英日・日英以外の違う 2 言語なら組を作る
    pub(super) const fn new(source: Language, target: Language) -> Option<Self> {
        let en_ja = matches!(
            (source, target),
            (Language::En, Language::Ja) | (Language::Ja, Language::En)
        );
        if en_ja || source as u8 == target as u8 {
            None
        } else {
            Some(Self { source, target })
        }
    }

    /// 原文の言語を返す
    ///
    /// # Arguments
    /// * `self` - 言語の組
    ///
    /// # Returns
    /// * `Language` - 原文の言語
    #[must_use]
    pub const fn source(self) -> Language {
        self.source
    }

    /// 訳文の言語を返す
    ///
    /// # Arguments
    /// * `self` - 言語の組
    ///
    /// # Returns
    /// * `Language` - 訳文の言語
    #[must_use]
    pub const fn target(self) -> Language {
        self.target
    }
}

/// `{原文}-{訳文}` の形のコードを 2 つの言語に分ける
///
/// 言語コードにも `-` が入る (`zh-hant`) ため、一覧のコードと前から突き合わせる
///
/// # Arguments
/// * `value` - `fr-ja` / `zh-hant-en` など
///
/// # Returns
/// * `Option<(Language, Language)>` - 分けられなければ `None`
pub(super) fn split_pair_code(value: &str) -> Option<(Language, Language)> {
    Language::ALL.into_iter().find_map(|source| {
        let rest = value.strip_prefix(source.code())?.strip_prefix('-')?;
        Language::from_code(rest).map(|target| (source, target))
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 言語コードが重ならず、コードから言語へ戻せること
    #[test]
    fn codes_are_unique_and_roundtrip() {
        let mut codes: Vec<&str> = Language::ALL
            .iter()
            .map(|language| language.code())
            .collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Language::ALL.len());
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
            assert_ne!(language.label(), "");
            assert_ne!(language.english_name(), "");
            assert_ne!(language.chinese_name(), "");
        }
        assert_eq!(Language::from_code("xx"), None);
    }

    /// PDF の訳し先にできない言語がタイ語・ヒンディー語・アラビア語・ヘブライ語だけであること
    #[test]
    fn only_four_scripts_are_unsupported_in_pdf() {
        let mut blocked: Vec<Language> = Language::ALL
            .iter()
            .copied()
            .filter(|language| language.is_unsupported_in_pdf())
            .collect();
        blocked.sort_by_key(|language| language.code());
        assert_eq!(
            blocked,
            [Language::Ar, Language::He, Language::Hi, Language::Th]
        );
    }

    /// 組のコードを、`-` を含む言語コードでも 2 つに分けること
    #[test]
    fn split_pair_code_handles_hyphenated_codes() {
        assert_eq!(split_pair_code("fr-ja"), Some((Language::Fr, Language::Ja)));
        assert_eq!(
            split_pair_code("zh-hant-en"),
            Some((Language::ZhHant, Language::En))
        );
        assert_eq!(
            split_pair_code("ja-zh-hant"),
            Some((Language::Ja, Language::ZhHant))
        );
        assert_eq!(
            split_pair_code("zh-ja"),
            Some((Language::ZhHans, Language::Ja))
        );
        assert_eq!(split_pair_code("fr"), None);
        assert_eq!(split_pair_code("fr-xx"), None);
    }

    /// 英日・日英と同じ言語どうしは組にしないこと
    #[test]
    fn pair_rejects_en_ja_and_same_language() {
        assert_eq!(LanguagePair::new(Language::En, Language::Ja), None);
        assert_eq!(LanguagePair::new(Language::Ja, Language::En), None);
        assert_eq!(LanguagePair::new(Language::Fr, Language::Fr), None);
        let pair = LanguagePair::new(Language::Fr, Language::Ja).expect("pair");
        assert_eq!((pair.source(), pair.target()), (Language::Fr, Language::Ja));
    }

    /// 言語コードで保存し、知らないコードは読み込みで拒むこと
    #[test]
    fn language_serializes_as_code() {
        #[derive(Serialize, Deserialize)]
        struct Holder {
            language: Language,
        }
        let raw = toml::to_string(&Holder {
            language: Language::ZhHant,
        })
        .expect("serialize");
        assert_eq!(raw.trim(), "language = \"zh-hant\"");
        let back: Holder = toml::from_str(&raw).expect("deserialize");
        assert_eq!(back.language, Language::ZhHant);
        assert!(toml::from_str::<Holder>("language = \"xx\"").is_err());
    }
}
