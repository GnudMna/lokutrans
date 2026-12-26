//! 固有名詞などの用語集
//!
//! 翻訳前に元の語句をプレースホルダへ退避し、翻訳後に指定した訳へ戻す
//! 長い語句を先に当て、語を空白で区切る言語は単語境界、日本語・中国語・タイ語などは部分一致で探す
//! URL とメールアドレスの一部には当てない
//! プレースホルダは架空の固有名詞 (`Zxqa` など) にする。モデルが訳さずに写しやすい
//! 用語ごとに元の言語と訳の言語を持ち、その組 (両方向なら逆の組も) で訳すときだけ使う

use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_general_category::{GeneralCategory, get_general_category};

use crate::detect::{Language, TranslationDirection, is_hangul};
use crate::engine::pdf::is_unspaced;
use crate::error::Error;
use crate::paths;

// ======================================================================
// 定数
// ======================================================================

/// 用語の最大文字数
pub const MAX_TERM_CHARS: usize = 80;
/// 登録できる用語の上限
pub const MAX_GLOSSARY_ENTRIES: usize = 200;
/// プレースホルダの接頭辞の候補
///
/// 原文に (大文字小文字を問わず) 含まれない最初の候補を使う
/// 私用領域の文字や `G0` はモデルが落とす・崩すため、固有名詞に見える綴りにする
const PLACEHOLDER_PREFIXES: [&str; 4] = ["Zxq", "Qzv", "Vxk", "Jqz"];
/// URL の末尾から外す記号 (文末の句読点、閉じ記号、Markdown の強調やコードの記号)
const URL_TRAILING: [char; 15] = [
    '.', ',', ';', ':', '!', '?', '\'', '"', ')', ']', '}', '`', '*', '_', '~',
];
/// URL の途中に現れない ASCII の記号
const URL_STOPS: [char; 3] = ['<', '>', '"'];
/// メールアドレスの `@` より前に使う、単語を作る文字以外の記号
const EMAIL_LOCAL_SYMBOLS: [char; 4] = ['.', '%', '+', '-'];

// ======================================================================
// 型
// ======================================================================

/// 用語を使う翻訳方向
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum GlossaryScope {
    /// 英日だけ
    EnJa,
    /// 日英だけ
    JaEn,
    /// 両方向。英日は `source` → `target`、日英は逆
    #[default]
    Both,
}

impl GlossaryScope {
    /// 方向の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 適用範囲
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EnJa => "英→日",
            Self::JaEn => "日→英",
            Self::Both => "両方向",
        }
    }

    /// 指定した翻訳方向で使うか
    ///
    /// # Arguments
    /// * `self` - 適用範囲
    /// * `direction` - 実際の翻訳方向
    ///
    /// # Returns
    /// * `bool` - 使うなら `true`
    #[must_use]
    pub const fn applies_to(self, direction: TranslationDirection) -> bool {
        matches!(
            (self, direction),
            (Self::Both, _)
                | (Self::EnJa, TranslationDirection::EnJa)
                | (Self::JaEn, TranslationDirection::JaEn)
        )
    }
}

/// 1 件の用語
///
/// 元の語句の言語から訳し先の言語へ訳すときに使い、両方向なら逆の組でも使う
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
    /// 元の語句 (英語と日本語の両方向は英語側)
    pub source: String,
    /// 訳し先
    pub target: String,
    /// 元の語句の言語
    pub source_language: Language,
    /// 訳し先の言語
    pub target_language: Language,
    /// 逆の組でも使うか
    #[serde(default)]
    pub bidirectional: bool,
}

impl GlossaryEntry {
    /// 元の語句と訳し先の言語を返す
    ///
    /// # Arguments
    /// * `self` - 用語
    ///
    /// # Returns
    /// * `(Language, Language)` - 元の語句の言語と訳し先の言語
    #[must_use]
    pub fn languages(&self) -> (Language, Language) {
        (self.source_language, self.target_language)
    }

    /// 逆の組でも使うか
    ///
    /// # Arguments
    /// * `self` - 用語
    ///
    /// # Returns
    /// * `bool` - 両方向なら `true`
    #[must_use]
    pub fn is_bidirectional(&self) -> bool {
        self.bidirectional
    }

    /// 使う組の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 用語
    ///
    /// # Returns
    /// * `String` - `英語 → 日本語` / `英語 ⇄ 日本語` のような表示
    #[must_use]
    pub fn label(&self) -> String {
        let (source, target) = self.languages();
        let arrow = if self.is_bidirectional() {
            "⇄"
        } else {
            "→"
        };
        format!("{} {arrow} {}", source.label(), target.label())
    }

    /// 一覧の中で用語を見分けるための鍵を返す
    ///
    /// 言語の組と向きが同じで、元の語句が同じ用語は同じものとみなす (大文字小文字は問わない)
    ///
    /// # Arguments
    /// * `self` - 用語
    ///
    /// # Returns
    /// * `String` - `en-ja-both` のような組と向き
    #[must_use]
    pub fn key(&self) -> String {
        let (source, target) = self.languages();
        let way = if self.is_bidirectional() {
            "both"
        } else {
            "one-way"
        };
        format!("{}-{}-{way}", source.code(), target.code())
    }
}

/// 用語集の読み込み結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryLoad {
    /// 使う用語集
    pub glossary: Glossary,
    /// 以後保存してよいか
    pub persistable: bool,
    /// 壊れて退避したときなどの説明
    pub warning: Option<String>,
}

/// 翻訳後にプレースホルダを戻すための対応
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlossaryRestore {
    /// プレースホルダと戻す文字列
    replacements: Vec<(String, String)>,
    /// プレースホルダが消えたときに使う元語句と訳
    leftovers: Vec<(String, String)>,
}

/// 用語集
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Glossary {
    /// 登録した用語
    #[serde(default)]
    pub entries: Vec<GlossaryEntry>,
}

/// 用語の追加に失敗した理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlossaryAddError {
    /// 元または訳が空
    Empty,
    /// 文字数が上限を超える
    TooLong,
    /// 件数が上限
    TooMany,
    /// 元の言語と訳し先の言語が同じ
    SameLanguage,
}

impl GlossaryAddError {
    /// ユーザー向けの説明を返す
    ///
    /// # Arguments
    /// * `self` - 失敗理由
    ///
    /// # Returns
    /// * `&'static str` - 表示文言
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Empty => "元の語句と訳し先を入力してください",
            Self::TooLong => "語句が長すぎます",
            Self::TooMany => "用語集の件数が上限です",
            Self::SameLanguage => "元の言語と訳し先の言語には違う言語を選んでください",
        }
    }
}

// ======================================================================
// 読み書き
// ======================================================================

impl Glossary {
    /// 既定パスから用語集を読む
    ///
    /// ファイルが無いときは空。壊れているときは退避して空にする
    ///
    /// # Returns
    /// * `GlossaryLoad` - 使う用語集と、以後保存してよいか
    #[must_use]
    pub fn load() -> GlossaryLoad {
        let path = paths::glossary_file();
        crate::persist::adopt_installed_file(&paths::installed_glossary_file(), &path, "用語集");
        Self::load_recovering(&path)
    }

    /// 指定パスから読み、壊れていれば退避する
    ///
    /// # Arguments
    /// * `path` - 読み込み元
    ///
    /// # Returns
    /// * `GlossaryLoad` - 使う用語集
    #[must_use]
    pub fn load_recovering(path: &Path) -> GlossaryLoad {
        let loaded = crate::persist::load_recovering(path, Self::load_from, |path, error| {
            crate::persist::recover_corrupt(
                path,
                error,
                crate::persist::TomlKind::GLOSSARY,
                Some(Self::save_to),
            )
        });
        GlossaryLoad {
            glossary: loaded.value,
            persistable: loaded.persistable,
            warning: loaded.warning,
        }
    }

    /// 指定パスから読む
    ///
    /// # Arguments
    /// * `path` - TOML パス
    ///
    /// # Returns
    /// * `Result<Self, Error>` - 読み込んだ用語集
    ///
    /// # Errors
    /// ファイルはあるが内容が不正な場合
    pub fn load_from(path: &Path) -> Result<Self, Error> {
        crate::persist::read_toml::<Self>(path, Self::sanitize)
    }

    /// 既定パスへ保存する
    ///
    /// # Arguments
    /// * `self` - 保存する用語集
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 書き込みまたは差し替えに失敗した場合
    pub fn save(&self) -> Result<(), Error> {
        self.save_to(&paths::glossary_file())
    }

    /// 指定パスへ保存する
    ///
    /// # Arguments
    /// * `self` - 保存する用語集
    /// * `path` - 書き込み先
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// 書き込みまたは差し替えに失敗した場合
    pub fn save_to(&self, path: &Path) -> Result<(), Error> {
        crate::persist::write_toml(self, path)
    }

    /// 空・長すぎる項目と、言語の組が壊れた項目を落とす
    fn sanitize(&mut self) {
        self.entries.retain(|entry| sanitize_entry(entry).is_some());
        if self.entries.len() > MAX_GLOSSARY_ENTRIES {
            self.entries.truncate(MAX_GLOSSARY_ENTRIES);
        }
    }

    /// 用語を追加する
    ///
    /// 同じ範囲で同じ元語句があれば上書きする
    ///
    /// # Arguments
    /// * `self` - 用語集
    /// * `source` - 元の語句
    /// * `target` - 訳し先
    /// * `scope` - 適用範囲
    ///
    /// # Returns
    /// * `Result<bool, GlossaryAddError>` - 新規なら `true`、上書きなら `false`
    ///
    /// # Errors
    /// 空・長すぎ・件数上限・予約文字のとき
    pub fn add(
        &mut self,
        source: &str,
        target: &str,
        scope: GlossaryScope,
    ) -> Result<bool, GlossaryAddError> {
        let (source_language, target_language) = match scope {
            GlossaryScope::JaEn => (Language::Ja, Language::En),
            GlossaryScope::EnJa | GlossaryScope::Both => (Language::En, Language::Ja),
        };
        self.add_between(
            source,
            target,
            source_language,
            target_language,
            scope == GlossaryScope::Both,
        )
    }

    /// 言語の組を指定して用語を追加する
    ///
    /// 同じ組と向きで同じ元語句があれば上書きする
    ///
    /// # Arguments
    /// * `self` - 用語集
    /// * `source` - 元の語句
    /// * `target` - 訳し先
    /// * `source_language` - 元の語句の言語
    /// * `target_language` - 訳し先の言語
    /// * `bidirectional` - 逆の組でも使うか
    ///
    /// # Returns
    /// * `Result<bool, GlossaryAddError>` - 新規なら `true`、上書きなら `false`
    ///
    /// # Errors
    /// 空・長すぎ・件数上限・同じ言語どうしのとき
    pub fn add_between(
        &mut self,
        source: &str,
        target: &str,
        source_language: Language,
        target_language: Language,
        bidirectional: bool,
    ) -> Result<bool, GlossaryAddError> {
        if source_language == target_language {
            return Err(GlossaryAddError::SameLanguage);
        }
        // 日英の両方向は英日の両方向と同じ用語として、英語側を元の語句にそろえて保存する
        let entry = if bidirectional
            && (source_language, target_language) == (Language::Ja, Language::En)
        {
            parse_entry(target, source, Language::En, Language::Ja, true)?
        } else {
            parse_entry(
                source,
                target,
                source_language,
                target_language,
                bidirectional,
            )?
        };
        let key = entry.key();
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|item| item.key() == key && same_term(&item.source, &entry.source))
        {
            *existing = entry;
            return Ok(false);
        }
        if self.entries.len() >= MAX_GLOSSARY_ENTRIES {
            return Err(GlossaryAddError::TooMany);
        }
        self.entries.push(entry);
        Ok(true)
    }

    /// 指定位置の用語を消す
    ///
    /// # Arguments
    /// * `self` - 用語集
    /// * `index` - 消す位置
    ///
    /// # Returns
    /// * `bool` - 消したら `true`
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.entries.remove(index);
            true
        } else {
            false
        }
    }

    /// 入力から用語を退避し、戻し情報を返す
    ///
    /// # Arguments
    /// * `self` - 用語集
    /// * `text` - 翻訳する原文
    /// * `direction` - 実際の翻訳方向
    ///
    /// # Returns
    /// * `(String, GlossaryRestore)` - 退避後の文と、翻訳後の戻し
    #[must_use]
    pub fn protect(
        &self,
        text: &str,
        direction: TranslationDirection,
    ) -> (String, GlossaryRestore) {
        protect_text(&self.entries, text, direction)
    }
}

impl GlossaryRestore {
    /// 翻訳結果のプレースホルダを指定訳へ戻す
    ///
    /// 戻しきれないものがあっても、できるところまで適用した文を返す
    ///
    /// # Arguments
    /// * `self` - 戻し情報
    /// * `translated` - エンジンの出力
    ///
    /// # Returns
    /// * `String` - 用語を適用した文
    #[must_use]
    pub fn apply(&self, translated: &str) -> String {
        self.substitute(translated).0
    }

    /// 翻訳結果のプレースホルダをすべて指定訳へ戻せたときだけ、その文を返す
    ///
    /// プレースホルダは大文字小文字の違いと文字間の空白を許して探し、
    /// 見つからないものは 1 文字の違い・過不足 (`Zxqas` など) まで許して探し直す
    /// モデルがプレースホルダを消した場合は、残っている元語句を置き換える
    ///
    /// # Arguments
    /// * `self` - 戻し情報
    /// * `translated` - エンジンの出力
    ///
    /// # Returns
    /// * `Option<String>` - 用語を適用した文。戻せない用語や崩れたプレースホルダが残れば `None`
    #[must_use]
    pub fn restore(&self, translated: &str) -> Option<String> {
        let (out, complete) = self.substitute(translated);
        complete.then_some(out)
    }

    /// 用語を退避せずに訳した文の元語句を指定訳へ置き換える
    ///
    /// # Arguments
    /// * `self` - 戻し情報
    /// * `translated` - 退避していない原文の訳
    ///
    /// # Returns
    /// * `(String, bool)` - 置き換え後の文と、すべての用語の指定訳が文に入ったか
    #[must_use]
    pub fn apply_unprotected(&self, translated: &str) -> (String, bool) {
        let mut terms: Vec<(&str, &str)> = self
            .leftovers
            .iter()
            .map(|(find, target)| (find.as_str(), target.as_str()))
            .collect();
        terms.sort_by_key(|(find, _)| std::cmp::Reverse(find.len()));
        let out = replace_terms(translated, &terms).0;
        // モデルが自分で指定訳を出した場合も、適用できたとみなす
        let lower = folded(&out);
        let applied = terms
            .iter()
            .all(|(_, target)| lower.contains(&folded(target)));
        (out, applied)
    }

    /// プレースホルダを置き換えた文と、すべての用語を戻せたかを返す
    ///
    /// 一度の走査で置き換えるので、戻した訳がほかのプレースホルダに当たることはない
    fn substitute(&self, translated: &str) -> (String, bool) {
        if self.replacements.is_empty() {
            return (translated.to_owned(), true);
        }
        let prefix = self.prefix();
        let (mut pieces, mut found) = self.split(translated, &[]);
        if found.contains(&false) {
            let fuzzy: Vec<bool> = found.iter().map(|&found| !found).collect();
            (pieces, found) = self.split(translated, &fuzzy);
        }

        // 取りこぼし補正は地の文だけにかけ、戻し済みの訳を二重に置き換えない
        let mut missing: Vec<(&str, &str)> = self
            .leftovers
            .iter()
            .zip(&found)
            .filter(|(_, found)| !**found)
            .map(|((find, target), _)| (find.as_str(), target.as_str()))
            .collect();
        missing.sort_by_key(|(find, _)| std::cmp::Reverse(find.len()));

        let mut used = vec![false; missing.len()];
        let mut broken = false;
        let mut out = String::with_capacity(translated.len());
        for (text, restored) in pieces {
            if restored {
                out.push_str(&text);
                continue;
            }
            // 原文に無い接頭辞を選んでいるので、地の文に残っていれば崩れたプレースホルダ
            broken |= text.replace(' ', "").to_ascii_lowercase().contains(&prefix);
            let (replaced, hits) = replace_terms(&text, &missing);
            for (flag, hit) in used.iter_mut().zip(hits) {
                *flag |= hit;
            }
            out.push_str(&replaced);
        }
        // 同じ語句が複数落ちたときは、どれか 1 つが当たっていればよい
        let all_used = missing.iter().all(|(find, _)| {
            missing
                .iter()
                .zip(&used)
                .any(|((other, _), &hit)| hit && same_term(find, other))
        });
        (out, all_used && !broken)
    }

    /// プレースホルダの接頭辞を小文字で返す
    fn prefix(&self) -> String {
        self.replacements
            .first()
            .and_then(|(token, _)| token.get(..PLACEHOLDER_PREFIXES[0].len()))
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    /// 訳文を、戻した訳 (`true`) とそれ以外の地の文 (`false`) に分ける
    ///
    /// `fuzzy` が立つプレースホルダは、1 文字だけ崩れた綴りも当てる
    fn split(&self, translated: &str, fuzzy: &[bool]) -> (Vec<(String, bool)>, Vec<bool>) {
        // 長いプレースホルダ (Zxqaa) を短いもの (Zxqa) より先に試す
        let mut order: Vec<usize> = (0..self.replacements.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(self.replacements[index].0.len()));

        let prefix = self.prefix();
        let mut found = vec![false; self.replacements.len()];
        let mut pieces: Vec<(String, bool)> = Vec::new();
        let mut plain = String::new();
        let mut pos = 0;
        while let Some(ch) = translated[pos..].chars().next() {
            let hit = order
                .iter()
                .find_map(|&index| {
                    match_placeholder_at(translated, pos, &self.replacements[index].0)
                        .map(|end| (index, end))
                })
                .or_else(|| self.broken_placeholder_at(translated, pos, &prefix, fuzzy));
            if let Some((index, end)) = hit {
                if !plain.is_empty() {
                    pieces.push((std::mem::take(&mut plain), false));
                }
                pieces.push((self.replacements[index].1.clone(), true));
                found[index] = true;
                pos = end;
            } else {
                plain.push(ch);
                pos += ch.len_utf8();
            }
        }
        if !plain.is_empty() {
            pieces.push((plain, false));
        }
        (pieces, found)
    }

    /// `pos` から崩れたプレースホルダが出ていれば、その番号と終端を返す
    ///
    /// 候補が 2 つ以上あるときは、別の用語を当てないよう一致なしとする
    fn broken_placeholder_at(
        &self,
        text: &str,
        pos: usize,
        prefix: &str,
        fuzzy: &[bool],
    ) -> Option<(usize, usize)> {
        if text[..pos]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
        {
            return None;
        }
        let length = text[pos..]
            .bytes()
            .take_while(u8::is_ascii_alphanumeric)
            .count();
        let word = text[pos..pos + length].to_ascii_lowercase();
        let mut candidates = self
            .replacements
            .iter()
            .enumerate()
            .filter(|&(index, (token, _))| {
                fuzzy.get(index) == Some(&true)
                    && (near_placeholder_at(text, pos, token).is_some()
                        // 過不足は接頭辞が残る語に限り、単語の途中の綴りを拾わない
                        || (word.starts_with(prefix)
                            && differs_by_insertion(&word, &token.to_ascii_lowercase())))
            });
        let (index, _) = candidates.next()?;
        candidates.next().is_none().then_some((index, pos + length))
    }

    /// 何件退避したか
    ///
    /// # Arguments
    /// * `self` - 戻し情報
    ///
    /// # Returns
    /// * `usize` - 件数
    #[must_use]
    pub fn count(&self) -> usize {
        self.replacements.len()
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

fn parse_entry(
    source: &str,
    target: &str,
    source_language: Language,
    target_language: Language,
    bidirectional: bool,
) -> Result<GlossaryEntry, GlossaryAddError> {
    let source = source.trim();
    let target = target.trim();
    if source.is_empty() || target.is_empty() {
        return Err(GlossaryAddError::Empty);
    }
    if source.chars().count() > MAX_TERM_CHARS || target.chars().count() > MAX_TERM_CHARS {
        return Err(GlossaryAddError::TooLong);
    }
    Ok(GlossaryEntry {
        source: source.to_owned(),
        target: target.to_owned(),
        source_language,
        target_language,
        bidirectional,
    })
}

/// 読み込んだ用語を確かめる
///
/// 元の語句と訳し先は同じ言語であってはならない
fn sanitize_entry(entry: &GlossaryEntry) -> Option<GlossaryEntry> {
    if entry.source_language == entry.target_language {
        return None;
    }
    parse_entry(
        &entry.source,
        &entry.target,
        entry.source_language,
        entry.target_language,
        entry.bidirectional,
    )
    .ok()
}

/// 原文に含まれない接頭辞を選ぶ
///
/// # Arguments
/// * `text` - 退避前の原文
///
/// # Returns
/// * `&'static str` - 接頭辞。すべて含まれるときは先頭の候補
pub(crate) fn choose_prefix(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    PLACEHOLDER_PREFIXES
        .into_iter()
        .find(|prefix| !lower.contains(&prefix.to_ascii_lowercase()))
        .unwrap_or(PLACEHOLDER_PREFIXES[0])
}

/// `index` 番目のプレースホルダを返す
///
/// 数字はモデルが分かち書きしやすいので、添字は英小文字 (a..z, aa..) で表す
///
/// # Arguments
/// * `prefix` - `choose_prefix` で選んだ接頭辞
/// * `index` - 0 始まりの出現番号
///
/// # Returns
/// * `String` - `Zxqa` のような綴り
pub(crate) fn placeholder(prefix: &str, index: usize) -> String {
    const LETTERS: &[u8; 26] = b"abcdefghijklmnopqrstuvwxyz";
    let mut suffix = Vec::new();
    let mut rest = index;
    loop {
        suffix.push(char::from(LETTERS[rest % 26]));
        rest /= 26;
        if rest == 0 {
            break;
        }
        rest -= 1;
    }
    let mut out = String::from(prefix);
    out.extend(suffix.iter().rev());
    out
}

/// `start` からプレースホルダが出ていれば、その終端を返す
///
/// モデルは大文字小文字を変えたり (`ZxQb`)、文字の間に空白を挟んだりするので、両方を許す
/// 前後が英数字なら別の語の一部とみなして当てない
///
/// # Arguments
/// * `text` - エンジンの出力
/// * `start` - 照合を始めるバイト位置
/// * `token` - プレースホルダ
///
/// # Returns
/// * `Option<usize>` - 一致した範囲の終端バイト位置
pub(crate) fn match_placeholder_at(text: &str, start: usize, token: &str) -> Option<usize> {
    if text[..start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    let bytes = text.as_bytes();
    let mut pos = start;
    for (index, expected) in token.bytes().enumerate() {
        if index > 0 {
            while bytes.get(pos) == Some(&b' ') {
                pos += 1;
            }
        }
        if !bytes.get(pos)?.eq_ignore_ascii_case(&expected) {
            return None;
        }
        pos += 1;
    }
    if bytes.get(pos).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    Some(pos)
}

/// `start` からプレースホルダと 1 文字だけ違う語が出ていれば、その終端を返す
///
/// 大文字小文字は問わない。前後が英数字なら別の語の一部とみなして当てない
///
/// # Arguments
/// * `text` - エンジンの出力
/// * `start` - 照合を始めるバイト位置
/// * `token` - プレースホルダ
///
/// # Returns
/// * `Option<usize>` - 一致した語の終端バイト位置
pub(crate) fn near_placeholder_at(text: &str, start: usize, token: &str) -> Option<usize> {
    if text[..start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    let word_len = text[start..]
        .bytes()
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    if word_len != token.len() {
        return None;
    }
    let differences = text[start..start + word_len]
        .bytes()
        .zip(token.bytes())
        .filter(|(left, right)| !left.eq_ignore_ascii_case(right))
        .count();
    (differences <= 1).then_some(start + word_len)
}

/// 片方の ASCII 文字列に 1 文字足すと、もう片方になるか
fn differs_by_insertion(left: &str, right: &str) -> bool {
    let (short, long) = if left.len() < right.len() {
        (left.as_bytes(), right.as_bytes())
    } else {
        (right.as_bytes(), left.as_bytes())
    };
    if long.len() != short.len() + 1 {
        return false;
    }
    let same = short.iter().zip(long).take_while(|(a, b)| a == b).count();
    short[same..] == long[same + 1..]
}

/// 方向に応じた (探す語句, 戻す訳) を返す
///
/// 用語の組と同じ向きなら元の語句を探し、両方向の用語を逆の組で訳すときは訳し先を探す
fn match_pair(entry: &GlossaryEntry, direction: TranslationDirection) -> Option<(&str, &str)> {
    let (source, target) = entry.languages();
    let translating = (direction.source_language(), direction.target_language());
    if translating == (source, target) {
        Some((entry.source.as_str(), entry.target.as_str()))
    } else if entry.is_bidirectional() && translating == (target, source) {
        Some((entry.target.as_str(), entry.source.as_str()))
    } else {
        None
    }
}

fn protect_text(
    entries: &[GlossaryEntry],
    text: &str,
    direction: TranslationDirection,
) -> (String, GlossaryRestore) {
    if text.is_empty() || entries.is_empty() {
        return (text.to_owned(), GlossaryRestore::default());
    }

    let mut ranked: Vec<(&str, &str, bool)> = entries
        .iter()
        .filter_map(|entry| {
            match_pair(entry, direction)
                .map(|(find, replace)| (find, replace, entry.is_bidirectional()))
        })
        .filter(|(find, _, _)| !find.is_empty())
        .collect();
    // 長い語句を先に、同じ語句 (大文字小文字違い) を隣り合わせにし、範囲を絞った指定を「両方向」より先に並べる
    ranked.sort_by_cached_key(|(find, _, is_both)| {
        (
            std::cmp::Reverse(find.chars().count()),
            folded(find),
            *is_both,
        )
    });
    // 同じ語句 (大文字小文字違いを含む) は先頭の 1 件だけ残す
    ranked.dedup_by(|a, b| same_term(a.0, b.0));
    let pairs: Vec<(&str, &str)> = ranked
        .into_iter()
        .map(|(find, replace, _)| (find, replace))
        .collect();

    let literals = literal_ranges(text);
    let mut used = vec![false; text.len()];
    let mut spans = Vec::new();
    for (find, replace) in pairs {
        let needle = folded(find);
        let mut start = 0;
        while start < text.len() {
            let end = match_len(&text[start..], &needle)
                .map(|len| start + len)
                .filter(|&end| {
                    range_free(&used, start, end)
                        && at_word_boundary(text, start, end)
                        && !splits_literal(&literals, start, end)
                });
            if let Some(end) = end {
                mark_used(&mut used, start, end);
                spans.push((start, end, replace));
                start = end;
            } else {
                // 1 バイトずつ進めると多バイト文字の途中を指して panic するため 1 文字進める
                start += char_len_at(text, start);
            }
        }
    }
    spans.sort_by_key(|(start, _, _)| *start);

    let prefix = choose_prefix(text);
    let mut out = String::with_capacity(text.len());
    let mut replacements = Vec::with_capacity(spans.len());
    let mut leftovers = Vec::with_capacity(spans.len());
    let mut cursor = 0;
    for (start, end, replace) in spans {
        out.push_str(&text[cursor..start]);
        let find = text[start..end].to_owned();
        let token = placeholder(prefix, replacements.len());
        out.push_str(&token);
        replacements.push((token, replace.to_owned()));
        leftovers.push((find, replace.to_owned()));
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    (
        out,
        GlossaryRestore {
            replacements,
            leftovers,
        },
    )
}

fn range_free(used: &[bool], start: usize, end: usize) -> bool {
    !used[start..end].iter().any(|flag| *flag)
}

fn mark_used(used: &mut [bool], start: usize, end: usize) {
    for flag in &mut used[start..end] {
        *flag = true;
    }
}

/// 前の文字に付く結合文字 (アクセント記号・母音記号など) か
fn is_mark(ch: char) -> bool {
    matches!(
        get_general_category(ch),
        GeneralCategory::NonspacingMark
            | GeneralCategory::SpacingMark
            | GeneralCategory::EnclosingMark
    )
}

/// 空白で区切る語を作る文字か
///
/// 日本語・中国語・タイ語などは語を空白で区切らないので含めない
/// ハングルは助詞が語の後ろに付くので別に扱う (`at_word_boundary`)
fn is_word_char(ch: char) -> bool {
    ch == '_' || (ch.is_alphanumeric() && !is_unspaced(ch) && !is_hangul(ch))
}

/// `pos` にある文字のバイト長
fn char_len_at(text: &str, pos: usize) -> usize {
    text[pos..].chars().next().map_or(1, char::len_utf8)
}

/// 大文字小文字を揃えた文字を返す
///
/// 小文字が複数の文字になるもの (`İ`) はそのまま返す。ギリシャ語の語末形 `ς` は `σ` に揃える
fn fold(ch: char) -> char {
    let mut lower = ch.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some('ς'), None) => 'σ',
        (Some(single), None) => single,
        _ => ch,
    }
}

fn folded(term: &str) -> String {
    term.chars().map(fold).collect()
}

/// 大文字小文字だけが違う同じ語句か
fn same_term(left: &str, right: &str) -> bool {
    left.chars().map(fold).eq(right.chars().map(fold))
}

/// `text` の先頭が `needle` (`folded` 済み) に一致すれば、一致した `text` 側のバイト長を返す
///
/// 大文字と小文字でバイト長が違う文字があるため、`needle` の長さは使えない
fn match_len(text: &str, needle: &str) -> Option<usize> {
    let mut chars = text.chars();
    for expected in needle.chars() {
        if fold(chars.next()?) != expected {
            return None;
        }
    }
    Some(text.len() - chars.as_str().len())
}

/// 語句を大文字小文字を区別せず、単語境界を守って訳へ置き換える
///
/// 一度の走査で置き換えるので、置き換えた訳が別の語句に当たることはない
/// すでに指定訳になっている箇所は置き換えず、当たったものとして数える (`OpenAI社` の中の `OpenAI`)
/// 指定訳かどうかは大文字小文字を区別せずに調べる
/// 同じ位置に複数が当たるときは `terms` の先頭側を使う
///
/// # Arguments
/// * `text` - 置き換え対象の文
/// * `terms` - (探す語句, 訳) の並び。長い語句を先に置く
///
/// # Returns
/// * `(String, Vec<bool>)` - 置き換え後の文と、`terms` ごとに当たったか
fn replace_terms(text: &str, terms: &[(&str, &str)]) -> (String, Vec<bool>) {
    let needles: Vec<String> = terms.iter().map(|(find, _)| folded(find)).collect();
    let literals = literal_ranges(text);
    let done: Vec<(usize, usize)> = terms
        .iter()
        .filter(|(_, target)| !target.is_empty())
        .flat_map(|(_, target)| {
            let needle = folded(target);
            text.char_indices().filter_map(move |(start, _)| {
                match_len(&text[start..], &needle).map(|len| (start, start + len))
            })
        })
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut used = vec![false; terms.len()];
    let mut pos = 0;
    while pos < text.len() {
        let hit = needles.iter().enumerate().find_map(|(index, needle)| {
            match_len(&text[pos..], needle)
                .filter(|&len| {
                    len > 0
                        && at_word_boundary(text, pos, pos + len)
                        && !splits_literal(&literals, pos, pos + len)
                })
                .map(|len| (index, len))
        });
        if let Some((index, len)) = hit {
            let translated = done
                .iter()
                // 範囲が同じなら置き換えても重ならないので、指定訳の大文字小文字に直す
                .any(|&(first, last)| first <= pos && pos + len <= last && last - first > len);
            out.push_str(if translated {
                &text[pos..pos + len]
            } else {
                terms[index].1
            });
            used[index] = true;
            pos += len;
        } else {
            let next = pos + char_len_at(text, pos);
            out.push_str(&text[pos..next]);
            pos = next;
        }
    }
    (out, used)
}

/// 書き換えてはいけない URL とメールアドレスの範囲 (開始, 終了のバイト位置) を返す
///
/// URL は `://` を含むものと `www.` で始まるもの。範囲どうしは重なることがある
fn literal_ranges(text: &str) -> Vec<(usize, usize)> {
    let schemes = text.match_indices("://").filter_map(|(at, separator)| {
        url_range(text, scheme_start(text, at)?, at + separator.len())
    });
    let hosts = text.char_indices().filter_map(|(at, _)| {
        let head = text.as_bytes().get(at..at + 4)?;
        let starts_host = head.eq_ignore_ascii_case(b"www.")
            && !text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ch != '_' && is_word_char(ch));
        starts_host.then(|| url_range(text, at, at + 4))?
    });
    let emails = text
        .match_indices('@')
        .filter_map(|(at, _)| email_range(text, at));
    schemes.chain(hosts).chain(emails).collect()
}

/// `://` の位置 `end` で終わるスキームの先頭を返す
fn scheme_start(text: &str, end: usize) -> Option<usize> {
    let head = text[..end]
        .trim_end_matches(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'));
    let scheme = &text[head.len()..end];
    let first = scheme.find(|ch: char| ch.is_ascii_alphabetic())?;
    Some(head.len() + first)
}

/// `start` から始まる URL の範囲を返す
///
/// 空白と、日本語などの語を空白で区切らない文字の手前で終える。アクセント付きの文字などは URL に含める
///
/// # Arguments
/// * `text` - 調べる文
/// * `start` - URL の先頭のバイト位置
/// * `body` - `://` や `www.` の次のバイト位置
///
/// # Returns
/// * `Option<(usize, usize)>` - URL の範囲。`body` より後ろが無ければ `None`
fn url_range(text: &str, start: usize, body: usize) -> Option<(usize, usize)> {
    let rest = &text[body..];
    let length = rest
        .find(|ch: char| {
            let part = if ch.is_ascii() {
                ch.is_ascii_graphic() && !URL_STOPS.contains(&ch)
            } else {
                is_word_char(ch) || is_mark(ch)
            };
            !part
        })
        .unwrap_or(rest.len());
    let length = rest[..length].trim_end_matches(URL_TRAILING).len();
    (length > 0).then_some((start, body + length))
}

/// `at` の `@` を含むメールアドレスの範囲を返す
///
/// ドメインは `.` を含み、末尾が 2 文字以上の文字であること
fn email_range(text: &str, at: usize) -> Option<(usize, usize)> {
    let local = text[..at].trim_end_matches(|ch: char| {
        is_word_char(ch) || is_mark(ch) || EMAIL_LOCAL_SYMBOLS.contains(&ch)
    });
    let rest = &text[at + 1..];
    let length = rest
        .find(|ch: char| !(is_word_char(ch) || is_mark(ch) || matches!(ch, '.' | '-')))
        .unwrap_or(rest.len());
    let domain = rest[..length].trim_end_matches(['.', '-', '_']);
    let (_, top) = domain.rsplit_once('.')?;
    let valid =
        local.len() < at && top.chars().count() >= 2 && top.chars().all(char::is_alphabetic);
    valid.then_some((local.len(), at + 1 + domain.len()))
}

/// `start..end` が URL やメールアドレスの一部だけに掛かるか
///
/// URL やメールアドレスの全体を含む語句は、利用者が指定したものとして当てる
fn splits_literal(literals: &[(usize, usize)], start: usize, end: usize) -> bool {
    literals
        .iter()
        .any(|&(first, last)| start < last && first < end && !(start <= first && last <= end))
}

/// `start..end` の語句が前後の単語の一部になっていないか
///
/// 語句の端が単語を作る文字 (英数字・キリル文字など) か `_` のときだけ、その側の隣を調べる
/// ハングルは助詞を許すため前側だけを調べる
/// 日本語や記号で終わる語句は隣が何であっても当てる
/// 結合文字は直前の文字の一部とみなす
fn at_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let term = &text[start..end];
    let previous = text[..start].chars().rev().find(|&ch| !is_mark(ch));
    let head_free = match term.chars().next() {
        Some(first) if is_hangul(first) => !previous.is_some_and(is_hangul),
        Some(first) if is_word_char(first) => !previous.is_some_and(is_word_char),
        _ => true,
    };
    let last = term.chars().rev().find(|&ch| !is_mark(ch));
    let tail_free = !last.is_some_and(is_word_char)
        || !text[end..]
            .chars()
            .next()
            .is_some_and(|ch| is_word_char(ch) || is_mark(ch));
    head_free && tail_free
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
