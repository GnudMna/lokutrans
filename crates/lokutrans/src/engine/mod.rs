//! 翻訳エンジン
//!
//! 言語判定・行構成と文分割・モデル確保・取得 / 推論スレッド・ファイルの読み込み・PDF・テキスト・字幕・HTML・Word ファイルの翻訳と途中経過・ファイルの大きさの確認をまとめる

pub mod detect;
pub mod filesize;
pub mod htmlfile;
pub(crate) mod hyphen;
pub mod layout;
pub(crate) mod literal;
pub mod models;
pub mod output;
pub mod pdf;
pub(crate) mod pipeline;
pub(crate) mod placeholder;
#[cfg(test)]
mod property_tests;
pub mod resume;
pub mod sentence;
pub mod source;
pub mod textfile;
pub mod translator;
pub mod wordfile;
