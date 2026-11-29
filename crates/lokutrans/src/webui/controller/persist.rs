//! 設定・履歴の保存と、失敗の通知
//!
//! 壊れたファイルを読み込んだストアは、退避した内容を上書きしないよう書かない。
//! 履歴は書き込みスレッドへ依頼し、そこで起きた失敗は後で `report_history_write_failures` が拾う

use lokutrans::{APP_NAME, HistoryChange, TranslationDirection};

use super::{Controller, PersistStore};
use crate::desktop::notify;
use crate::desktop::status::StatusTone;

impl Controller {
    /// 設定を保存する。失敗はステータスと通知へ出す
    ///
    /// # Returns
    /// * `bool` - 保存できたときだけ `true`
    pub(super) fn persist_config(&mut self) -> bool {
        if !self.persist.config {
            log::warn!("設定ファイルが壊れているため保存しません");
            return false;
        }
        match self.config.save() {
            Ok(()) => true,
            Err(error) => {
                self.report_persist_failure(
                    PersistStore::Config,
                    &format!("設定の保存に失敗しました: {error}"),
                );
                false
            }
        }
    }

    /// 翻訳を履歴へ足し、書き込みスレッドへ追記を依頼する
    ///
    /// # Arguments
    /// * `source` - 原文
    /// * `output` - 訳文
    /// * `direction` - 訳した方向
    pub(super) fn record_history(
        &mut self,
        source: &str,
        output: &str,
        direction: TranslationDirection,
    ) {
        if !self.config.record_history || !self.history.record(source, output, direction) {
            return;
        }
        if !self.persist.history {
            log::warn!("履歴ファイルが壊れているため保存しません");
            return;
        }
        let Some(entry) = self.history.entries.first().cloned() else {
            return;
        };
        if let Err(error) = self
            .history_writer
            .submit(HistoryChange::Append(vec![entry]))
        {
            self.report_persist_failure(
                PersistStore::History,
                &format!("履歴の保存に失敗しました: {error}"),
            );
        }
    }

    /// 履歴の書き込みスレッドで起きた保存失敗を報告する
    pub(super) fn report_history_write_failures(&mut self) {
        while let Some(error) = self.history_writer.take_failure() {
            self.report_persist_failure(
                PersistStore::History,
                &format!("履歴の保存に失敗しました: {error}"),
            );
        }
    }

    /// 保存の失敗をステータスと通知へ出し、そのストアを扱う画面 (設定・用語集・履歴) にも出す
    ///
    /// # Arguments
    /// * `store` - 失敗したストア
    /// * `message` - 利用者向けの説明
    pub(super) fn report_persist_failure(&mut self, store: PersistStore, message: &str) {
        log::warn!("{message}");
        match store {
            PersistStore::Config => self.settings_message = Some(message.to_owned()),
            PersistStore::Glossary => self.glossary_message = Some(message.to_owned()),
            PersistStore::History => self.history_message = Some(message.to_owned()),
        }
        self.set_status(message, StatusTone::Error);
        self.notify_if_hidden(APP_NAME, message);
    }

    pub(super) fn notify_if_hidden(&self, title: &str, body: &str) {
        if !self.shell.window_open && self.config.notify_hidden {
            notify::show(title, body);
        }
    }
}
