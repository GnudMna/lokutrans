//! 翻訳ウィンドウの表示と終了

use super::Controller;
use crate::desktop::tray::hides_on_close;

impl Controller {
    /// 翻訳ウィンドウを開いて前面へ出す
    pub(in crate::webui) fn show_window(&mut self) {
        self.host.show();
        self.shell.window_open = true;
    }

    /// 翻訳ウィンドウを隠し、位置とサイズを保存する
    ///
    /// ホットキーのキー入力待ちはグローバルホットキーを止めるため、隠すときにやめる
    pub(super) fn hide_window(&mut self) {
        self.hotkeys.capturing = None;
        self.remember_geometry();
        self.host.hide();
        self.shell.window_open = false;
    }

    /// ウィンドウの閉じる操作を受ける
    ///
    /// トレイがあれば隠すだけにし、無ければ終了する
    pub(in crate::webui) fn close_requested(&mut self) {
        if hides_on_close(self.tray.is_available()) {
            self.hide_window();
        } else {
            self.request_exit();
        }
    }

    /// 位置とサイズを設定へ書く
    ///
    /// 変わっていなければ保存しない
    pub(super) fn remember_geometry(&mut self) {
        let Some(geometry) = self.host.read_geometry() else {
            return;
        };
        if self.config.window == Some(geometry) {
            return;
        }
        self.config.window = Some(geometry);
        self.persist_config();
    }

    /// イベントループの終了時に、保存していない状態を書き切る
    ///
    /// ログオフ・シャットダウンでは tao が `Controller` を破棄せずにプロセスを終えるため、
    /// 開いたままのウィンドウの位置とサイズと、履歴の書き込みスレッドに溜まった分をここで保存する。
    /// 何度呼んでもよい
    pub(in crate::webui) fn finish_session(&mut self) {
        if !self.shell.exiting && self.shell.window_open {
            self.remember_geometry();
        }
        self.history_writer.flush();
    }

    /// 位置とサイズを保存して終了する
    ///
    /// ファイル翻訳の途中なら確認し、続けるを選ばれたら終了しない
    pub(super) fn request_exit(&mut self) {
        if self.shell.exiting || !self.file.confirm_exit() {
            return;
        }
        if self.shell.window_open {
            self.remember_geometry();
        }
        self.shell.exiting = true;
        self.cancel_in_flight();
    }
}
