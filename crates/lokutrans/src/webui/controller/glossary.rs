//! 用語集の画面
//!
//! 固有名詞などの指定訳を追加・削除する。
//! 変えた用語集は次の翻訳から使う

use lokutrans::Language;

use super::{Controller, PersistStore};
use crate::desktop::status::StatusTone;
use crate::webui::view::{GLOSSARY_BOTH, GlossaryView, glossary_view};

/// 画面から届いた、足す用語
pub(in crate::webui) struct NewTerm<'a> {
    /// 元の語句
    pub source: &'a str,
    /// 訳し先
    pub target: &'a str,
    /// 元の語句の言語 (言語コード)
    pub source_language: &'a str,
    /// 訳し先の言語 (言語コード)
    pub target_language: &'a str,
    /// 向き (`both` / `one-way`)
    pub way: &'a str,
}

impl Controller {
    /// 用語集の画面の状態を組み立てる
    ///
    /// # Returns
    /// * `GlossaryView` - 画面へ送る状態
    pub(super) fn glossary_page(&self) -> GlossaryView {
        glossary_view(
            &self.glossary.entries,
            self.persist.glossary,
            self.glossary_message.as_deref(),
            self.glossary_added,
        )
    }

    /// 用語を足して保存する
    ///
    /// 同じ組と向きで同じ語句があれば訳を上書きする。入力の誤りは用語集の画面とステータスへ出す
    ///
    /// # Arguments
    /// * `term` - 画面から届いた用語
    pub(super) fn add_glossary(&mut self, term: &NewTerm<'_>) {
        let languages = Language::from_code(term.source_language)
            .zip(Language::from_code(term.target_language));
        let Some((source_language, target_language)) = languages else {
            let message = "言語を選び直してください";
            self.glossary_message = Some(message.to_owned());
            self.set_status(message, StatusTone::Error);
            return;
        };
        match self.glossary.add_between(
            term.source,
            term.target,
            source_language,
            target_language,
            term.way == GLOSSARY_BOTH,
        ) {
            Ok(created) => {
                // 保存できなくてもこの起動中の翻訳には使うので、入力欄は空にさせる
                self.glossary_added += 1;
                if !self.persist_glossary() {
                    return;
                }
                let message = if created {
                    "用語を追加しました"
                } else {
                    "同じ語句の訳を更新しました"
                };
                self.glossary_message = Some(message.to_owned());
                self.set_status(message, StatusTone::Ok);
            }
            Err(error) => {
                self.glossary_message = Some(error.message().to_owned());
                self.set_status(error.message(), StatusTone::Error);
            }
        }
    }

    /// 用語を 1 件消して保存する
    ///
    /// 画面が見ていた用語と一覧の用語が違えば (操作のあいだに一覧が変わった) 消さない
    ///
    /// # Arguments
    /// * `index` - 一覧での位置
    /// * `source` - 画面が見ていた語句
    /// * `key` - 画面が見ていた組と向き
    pub(super) fn remove_glossary(&mut self, index: usize, source: &str, key: &str) {
        let matches = self
            .glossary
            .entries
            .get(index)
            .is_some_and(|entry| entry.source == source && entry.key() == key);
        if !matches {
            let message = "用語集が変わったため消しませんでした。もう一度選んでください";
            self.glossary_message = Some(message.to_owned());
            self.set_status(message, StatusTone::Neutral);
            return;
        }
        if self.glossary.remove(index) && self.persist_glossary() {
            self.glossary_message = Some("用語を削除しました".to_owned());
            self.set_status("用語を削除しました", StatusTone::Ok);
        }
    }

    /// 用語集を保存する。失敗はステータス・通知・用語集の画面へ出す
    ///
    /// # Returns
    /// * `bool` - 保存できたときだけ `true`
    fn persist_glossary(&mut self) -> bool {
        if !self.persist.glossary {
            log::warn!("用語集ファイルが壊れているため保存しません");
            return false;
        }
        match self.glossary.save() {
            Ok(()) => true,
            Err(error) => {
                self.report_persist_failure(
                    PersistStore::Glossary,
                    &format!("用語集の保存に失敗しました: {error}"),
                );
                false
            }
        }
    }
}
