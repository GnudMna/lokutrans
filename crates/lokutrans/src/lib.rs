//! `lokutrans` 用のライブラリクレート
//!
//! 設定・ログ・ホットキー・自動起動・言語判定・モデル取得・翻訳エンジン・PDF とテキストファイルの翻訳・アプリ更新の公開 API を提供する

// doctest は Clippy の対象外で警告も表示されないため、警告をエラーにして検出する
#![doc(test(attr(deny(warnings))))]

#[cfg(not(windows))]
compile_error!("lokutrans は Windows 専用です");

pub mod autostart;
mod config;
pub mod documents;
mod engine;
mod error;
mod glossary;
mod history;
pub mod hotkey;
pub mod logging;
pub mod num;
pub mod paths;
mod persist;
#[cfg(test)]
mod test_support;
/// アプリ更新の確認と、更新プログラムの起動 (`crates/lokutrans-updater`)
pub use lokutrans_updater as update;

use engine::{detect, layout, translator};
pub use engine::{
    filesize, htmlfile, models, output, pdf, resume, sentence, source, textfile, wordfile,
};

/// アプリの表示名
pub const APP_NAME: &str = "Lokutrans";

pub use config::{
    AppConfig, ColorScheme, ConfigLoad, DEFAULT_BEAM_SIZE, DEFAULT_MAX_DOCX_PART_MIB, FileLayout,
    FileOutputMode, FontScale, MAX_BEAM_SIZE, MAX_MAX_DOCX_PART_MIB, MIN_BEAM_SIZE,
    MIN_MAX_DOCX_PART_MIB, WindowGeometry,
};
pub use detect::{
    DetectionConfidence, DirectionMode, Language, LanguagePair, TranslationDirection,
    analyze_language, detect_language, guess_source_language, resolve_direction,
    resolve_direction_in, resolve_language, resolve_language_in, resolve_lines_into,
};
pub use error::{
    ClipboardError, Error, HotkeyError, NotifyError, TextFileError, TranslateError, TrayError,
};
pub use glossary::{Glossary, GlossaryEntry, GlossaryScope, MAX_GLOSSARY_ENTRIES};
pub use history::{
    History, HistoryChange, HistoryEntry, HistoryLog, MAX_HISTORY_ENTRIES, current_unix_secs,
};
pub use hotkey::HotkeyConfig;
pub use layout::TextLayout;
pub use persist::{cleanup_stale_tmp_files, write_atomic_if_changed};
pub use sentence::split_sentences;
pub use translator::{
    EngineEvent, EngineStatusTone, TranslationJob, TranslationOutput, TranslatorService,
    count_long_sentences,
};
