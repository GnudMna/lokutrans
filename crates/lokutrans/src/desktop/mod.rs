//! デスクトップ統合
//!
//! トレイ・グローバルホットキー (割り当て変更を含む)・クリップボード・通知・多重起動・再起動・前面化・履歴の書き込みスレッド・ファイル翻訳・更新を置き、
//! 画面 (`webui`) には依存しない (起床は呼び出し側が渡すコールバックで受ける)

pub(crate) mod clipboard;
pub(crate) mod events;
pub(crate) mod file;
pub(crate) mod foreground;
pub(crate) mod geometry;
pub(crate) mod history_writer;
pub(crate) mod hotkey;
pub(crate) mod hotkey_change;
pub(crate) mod icon;
pub(crate) mod message_box;
pub(crate) mod messages;
pub(crate) mod notify;
pub(crate) mod restart;
pub(crate) mod status;
pub(crate) mod tray;
pub(crate) mod update;
pub(crate) mod wakeup;
