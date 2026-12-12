//! 設定ファイルの読み書き
//!
//! モデルの系統・常駐・翻訳方向・起動 / 通知 / 履歴記録 / ログイン時起動 / 表示 / ホットキー / PDF の保存先を TOML として保存・読み込む

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::detect::DirectionMode;
use crate::error::Error;
use crate::hotkey::HotkeyConfig;
use crate::models::ModelFamily;
use crate::num::u32_to_f32;
use crate::paths;

/// 翻訳ウィンドウの既定の内側幅
pub const DEFAULT_WINDOW_WIDTH: u32 = 960;
/// 翻訳ウィンドウの既定の内側高さ
pub const DEFAULT_WINDOW_HEIGHT: u32 = 620;
/// 翻訳ウィンドウの最小内側幅
pub const MIN_WINDOW_WIDTH: u32 = 700;
/// 翻訳ウィンドウの最小内側高さ
pub const MIN_WINDOW_HEIGHT: u32 = 460;
/// beam 幅の下限 (1 は貪欲探索)
pub const MIN_BEAM_SIZE: usize = 1;
/// beam 幅の上限。これ以上は CPU 対話では遅さに見合う精度が出ない
pub const MAX_BEAM_SIZE: usize = 8;
/// beam 幅の既定。既定の 2 より広く、CPU 対話では 5〜6 より軽い
pub const DEFAULT_BEAM_SIZE: usize = 4;
/// Word 文書の部品 1 つを展開してよい上限の下限 (MiB)
pub const MIN_MAX_DOCX_PART_MIB: u64 = 1;
/// Word 文書の部品 1 つを展開してよい上限の上限 (MiB)
pub const MAX_MAX_DOCX_PART_MIB: u64 = 1024;
/// Word 文書の部品 1 つを展開してよい上限の既定 (MiB)
pub const DEFAULT_MAX_DOCX_PART_MIB: u64 = 64;
/// Word 文書の部品 1 つを展開してよい上限の既定 (バイト)
pub const DEFAULT_MAX_PART_BYTES: u64 = DEFAULT_MAX_DOCX_PART_MIB * BYTES_PER_MIB;
/// 1 MiB のバイト数
const BYTES_PER_MIB: u64 = 1024 * 1024;
/// 保存する内側サイズの上限 (異常値を捨てる)
const MAX_WINDOW_SIZE: u32 = 8_000;
/// 保存する外側位置の絶対値上限
const MAX_WINDOW_POS_ABS: i32 = 100_000;

/// 設定ファイルの読み込み結果
///
/// 本ファイルが壊れているときは退避してから既定値を使う
/// 退避にも失敗したときは `persistable` を落とす
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoad {
    /// 使う設定
    pub config: AppConfig,
    /// `save` して本ファイルを書き換えてよいか
    pub persistable: bool,
    /// 壊れて退避したときなどのユーザー向け説明
    pub warning: Option<String>,
}

/// 翻訳ウィンドウの外側位置 (物理ピクセル) と内側サイズ (論理ポイント)
///
/// 位置はモニタの拡大率で換算し直すとずれるため、仮想デスクトップの物理座標のまま持つ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    /// 外側左 (物理ピクセル)
    pub x: i32,
    /// 外側上 (物理ピクセル)
    pub y: i32,
    /// 内側幅
    pub width: u32,
    /// 内側高さ
    pub height: u32,
}

/// ウィンドウの配色
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    /// 暗い背景
    #[default]
    Dark,
    /// 明るい背景
    Light,
}

impl ColorScheme {
    /// 配色の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 配色
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "ダーク",
            Self::Light => "ライト",
        }
    }
}

/// 本文の文字サイズ
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum FontScale {
    /// 既定より一段小さい
    Small,
    /// 既定
    #[default]
    Medium,
    /// 既定より一段大きい
    Large,
}

impl FontScale {
    /// 文字サイズの表示名を返す
    ///
    /// # Arguments
    /// * `self` - 文字サイズ
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "小",
            Self::Medium => "中",
            Self::Large => "大",
        }
    }

    /// 既定サイズに対する倍率を返す
    ///
    /// # Arguments
    /// * `self` - 文字サイズ
    ///
    /// # Returns
    /// * `f32` - `1.0` が既定
    #[must_use]
    pub const fn multiplier(self) -> f32 {
        match self {
            Self::Small => 0.9,
            Self::Medium => 1.0,
            Self::Large => 1.15,
        }
    }
}

/// 翻訳したファイルの保存先の決め方
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum FileOutputMode {
    /// 元のファイルと同じフォルダへ `名前.ja.pdf` `名前.ja.md` などの名前で保存する
    #[default]
    BesideInput,
    /// あらかじめ選んだフォルダ (`AppConfig::file_output_dir`) へ既定の名前で保存する (同名があれば番号を付ける)
    ///
    /// 設定ファイルでは以前からの名前 `ask` のまま読み書きする
    Ask,
}

impl FileOutputMode {
    /// 保存先の決め方の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 保存先の決め方
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::BesideInput => "元のファイルと同じフォルダ",
            Self::Ask => "指定したフォルダ",
        }
    }
}

/// 翻訳したファイルの出力形式
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum FileLayout {
    /// 訳文だけ (PDF は訳したページだけ)
    #[default]
    Translated,
    /// 原文と訳文を並べる (PDF は原文のページを左、訳したページを右に並べる。テキスト・Markdown・Word は段落ごとに、字幕はキューの中に、原文と訳文を交互に置く)
    SideBySide,
    /// 訳文だけのファイルと、並べたファイルの両方
    Both,
}

impl FileLayout {
    /// 出力形式の表示名を返す
    ///
    /// # Arguments
    /// * `self` - 出力形式
    ///
    /// # Returns
    /// * `&'static str` - UI 向けの表示名
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Translated => "訳文のみ",
            Self::SideBySide => "原文と訳文を並べる",
            Self::Both => "両方を保存する",
        }
    }

    /// 訳文だけのファイルを書き出すか
    ///
    /// # Arguments
    /// * `self` - 出力形式
    ///
    /// # Returns
    /// * `bool` - 書き出すなら `true`
    #[must_use]
    pub const fn writes_translated(self) -> bool {
        matches!(self, Self::Translated | Self::Both)
    }

    /// 原文と訳文を並べたファイルを書き出すか
    ///
    /// # Arguments
    /// * `self` - 出力形式
    ///
    /// # Returns
    /// * `bool` - 書き出すなら `true`
    #[must_use]
    pub const fn writes_side_by_side(self) -> bool {
        matches!(self, Self::SideBySide | Self::Both)
    }
}

/// 永続化するアプリ設定
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "設定のオン・オフの項目をそのまま TOML のキーにするため"
)]
pub struct AppConfig {
    /// 翻訳に使うモデルの系統 (英日・日英で共通)
    #[serde(default)]
    pub model: ModelFamily,
    /// 読み込んだ方向のモデルをメモリに残すか
    #[serde(default = "default_resident")]
    pub resident: bool,
    /// 翻訳方向
    #[serde(default)]
    pub direction: DirectionMode,
    /// 翻訳の beam 幅 (`MIN_BEAM_SIZE` 〜 `MAX_BEAM_SIZE`)。広いほど訳が安定し、遅くなる
    #[serde(default = "default_beam_size")]
    pub beam_size: usize,
    /// 起動時はトレイに格納するか (初回のモデル取得中はウィンドウを出す)
    #[serde(default = "default_true")]
    pub start_hidden: bool,
    /// 翻訳ウィンドウが閉じているときのトーストを出すか
    #[serde(default = "default_true")]
    pub notify_hidden: bool,
    /// トーストに翻訳文を含めるか (通知センターに平文で残るため既定は OFF)
    #[serde(default)]
    pub notify_translation_text: bool,
    /// 成功した翻訳を履歴ファイルへ残すか
    #[serde(default)]
    pub record_history: bool,
    /// 起動時に更新を確認するか
    #[serde(default)]
    pub check_updates_on_start: bool,
    /// Windows ログイン時に起動するか (`Run` キーへ反映する)
    #[serde(default)]
    pub start_on_login: bool,
    /// ウィンドウの配色
    #[serde(default)]
    pub color_scheme: ColorScheme,
    /// 本文の文字サイズ
    #[serde(default)]
    pub font_scale: FontScale,
    /// グローバルホットキー
    #[serde(default)]
    pub hotkeys: HotkeyConfig,
    /// 翻訳したファイルの保存先の決め方
    #[serde(default)]
    pub file_output: FileOutputMode,
    /// `FileOutputMode::Ask` で保存するフォルダ (未選択なら `None`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_output_dir: Option<PathBuf>,
    /// 翻訳したファイルの出力形式
    #[serde(default)]
    pub file_layout: FileLayout,
    /// Word 文書の部品 1 つを展開してよい上限 (MiB。`MIN_MAX_DOCX_PART_MIB` 〜 `MAX_MAX_DOCX_PART_MIB`)
    ///
    /// 展開すると巨大になる細工された文書でメモリを使い切らないための歯止め。超える部品を含む文書は訳さない
    #[serde(default = "default_max_docx_part_mib")]
    pub max_docx_part_mib: u64,
    /// 前回の翻訳ウィンドウ位置とサイズ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowGeometry>,
}

const fn default_resident() -> bool {
    true
}

const fn default_true() -> bool {
    true
}

const fn default_max_docx_part_mib() -> u64 {
    DEFAULT_MAX_DOCX_PART_MIB
}

const fn default_beam_size() -> usize {
    DEFAULT_BEAM_SIZE
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            model: ModelFamily::FuguMt,
            resident: true,
            direction: DirectionMode::Auto,
            beam_size: DEFAULT_BEAM_SIZE,
            start_hidden: true,
            notify_hidden: true,
            notify_translation_text: false,
            record_history: false,
            check_updates_on_start: false,
            start_on_login: false,
            color_scheme: ColorScheme::Dark,
            font_scale: FontScale::Medium,
            hotkeys: HotkeyConfig::default(),
            file_output: FileOutputMode::BesideInput,
            file_output_dir: None,
            file_layout: FileLayout::Translated,
            max_docx_part_mib: DEFAULT_MAX_DOCX_PART_MIB,
            window: None,
        }
    }
}

impl WindowGeometry {
    /// 位置未指定の既定サイズを返す
    ///
    /// # Returns
    /// * `Self` - 原点と既定の内側サイズ
    #[must_use]
    pub const fn standard() -> Self {
        Self {
            x: 0,
            y: 0,
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
        }
    }

    /// 既定の内側サイズを返す
    ///
    /// # Returns
    /// * `[f32; 2]` - 幅と高さ
    #[must_use]
    pub const fn default_inner_size() -> [f32; 2] {
        [
            u32_to_f32(DEFAULT_WINDOW_WIDTH),
            u32_to_f32(DEFAULT_WINDOW_HEIGHT),
        ]
    }

    /// 最小の内側サイズを返す
    ///
    /// # Returns
    /// * `[f32; 2]` - 幅と高さ
    #[must_use]
    pub const fn min_inner_size() -> [f32; 2] {
        [u32_to_f32(MIN_WINDOW_WIDTH), u32_to_f32(MIN_WINDOW_HEIGHT)]
    }

    /// 異常な値を捨て、使える幾何だけを返す
    ///
    /// # Arguments
    /// * `self` - 保存または読み取りした幾何
    ///
    /// # Returns
    /// * `Option<Self>` - 範囲内ならそのまま
    #[must_use]
    pub const fn sanitized(self) -> Option<Self> {
        if self.width < MIN_WINDOW_WIDTH || self.height < MIN_WINDOW_HEIGHT {
            return None;
        }
        if self.width > MAX_WINDOW_SIZE || self.height > MAX_WINDOW_SIZE {
            return None;
        }
        if self.x.unsigned_abs() > MAX_WINDOW_POS_ABS.cast_unsigned()
            || self.y.unsigned_abs() > MAX_WINDOW_POS_ABS.cast_unsigned()
        {
            return None;
        }
        Some(self)
    }

    /// 内側サイズを `f32` で返す
    ///
    /// # Arguments
    /// * `self` - 幾何
    ///
    /// # Returns
    /// * `[f32; 2]` - 幅と高さ
    #[must_use]
    pub const fn inner_size(self) -> [f32; 2] {
        [u32_to_f32(self.width), u32_to_f32(self.height)]
    }

    /// 外側左上を物理ピクセルで返す
    ///
    /// # Arguments
    /// * `self` - 幾何
    ///
    /// # Returns
    /// * `[i32; 2]` - `x` と `y`
    #[must_use]
    pub const fn position(self) -> [i32; 2] {
        [self.x, self.y]
    }
}

/// 設定ファイルの既定パスを返す
///
/// 通常インストールは `%APPDATA%\lokutrans\config.toml`
/// ポータブル時は実行ファイル隣の `data\config.toml`
///
/// # Returns
/// * `PathBuf` - 設定ファイルのパス
#[must_use]
pub fn default_path() -> PathBuf {
    paths::config_file()
}

impl AppConfig {
    /// 既定パスから設定を読む
    ///
    /// ファイルが無い場合は既定値を返す
    /// 壊れているときは `config.toml.bak` へ退避し、退避できれば既定値を本ファイルへ書く
    /// ポータブルで `data/config.toml` が無く、インストール版の設定があるときはコピーしてから読む
    ///
    /// # Returns
    /// * `ConfigLoad` - 使う設定と、以後保存してよいか
    #[must_use]
    pub fn load() -> ConfigLoad {
        let path = default_path();
        crate::persist::adopt_installed_file(&paths::installed_config_file(), &path, "設定");
        Self::load_recovering(&path)
    }

    /// 指定パスから設定を読み、壊れていれば退避する
    ///
    /// # Arguments
    /// * `path` - 読み込み元の TOML パス
    ///
    /// # Returns
    /// * `ConfigLoad` - 使う設定と、以後保存してよいか
    #[must_use]
    pub fn load_recovering(path: &Path) -> ConfigLoad {
        let loaded = crate::persist::load_recovering(path, Self::load_from, |path, error| {
            crate::persist::recover_corrupt(
                path,
                error,
                crate::persist::TomlKind::CONFIG,
                Some(Self::save_to),
            )
        });
        ConfigLoad {
            config: loaded.value,
            persistable: loaded.persistable,
            warning: loaded.warning,
        }
    }

    /// 起動時の内側サイズを返す
    ///
    /// # Arguments
    /// * `self` - 読み込んだ設定
    ///
    /// # Returns
    /// * `[f32; 2]` - 保存済みならそのサイズ。無ければ既定
    #[must_use]
    pub fn viewport_inner_size(&self) -> [f32; 2] {
        self.window.and_then(WindowGeometry::sanitized).map_or(
            WindowGeometry::default_inner_size(),
            WindowGeometry::inner_size,
        )
    }

    /// Word 文書の部品 1 つを展開してよい上限をバイトで返す
    ///
    /// # Arguments
    /// * `self` - 読み込んだ設定
    ///
    /// # Returns
    /// * `u64` - 上限 (バイト)。範囲外の値は収める
    #[must_use]
    pub fn max_docx_part_bytes(&self) -> u64 {
        self.max_docx_part_mib
            .clamp(MIN_MAX_DOCX_PART_MIB, MAX_MAX_DOCX_PART_MIB)
            * BYTES_PER_MIB
    }

    /// 起動時の外側左上を返す
    ///
    /// # Arguments
    /// * `self` - 読み込んだ設定
    ///
    /// # Returns
    /// * `Option<[i32; 2]>` - 保存済みで使える位置 (物理ピクセル)
    #[must_use]
    pub fn viewport_position(&self) -> Option<[i32; 2]> {
        self.window
            .and_then(WindowGeometry::sanitized)
            .map(WindowGeometry::position)
    }

    /// 指定パスから設定を読む
    ///
    /// 型に合わない項目 (解釈できないホットキーや未知の列挙値など) は、その項目だけ既定へ戻す
    /// ホットキーが登録できない値なら既定へ戻し、beam 幅は範囲内へ収める
    ///
    /// # Arguments
    /// * `path` - 読み込み元の TOML パス
    ///
    /// # Returns
    /// * `Result<Self, Error>` - 読み込んだ設定。ファイルが無ければ既定値
    ///
    /// # Errors
    /// ファイルが TOML として壊れている場合
    pub fn load_from(path: &Path) -> Result<Self, Error> {
        crate::persist::read_toml_lenient::<Self>(path, |config| {
            config.hotkeys.sanitize();
            config.beam_size = config.beam_size.clamp(MIN_BEAM_SIZE, MAX_BEAM_SIZE);
            config.max_docx_part_mib = config
                .max_docx_part_mib
                .clamp(MIN_MAX_DOCX_PART_MIB, MAX_MAX_DOCX_PART_MIB);
            config.window = config.window.and_then(WindowGeometry::sanitized);
        })
    }

    /// 既定パスへ設定を保存する
    ///
    /// # Arguments
    /// * `self` - 保存する設定
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// ディレクトリ作成、書き込み、または差し替えに失敗した場合
    pub fn save(&self) -> Result<(), Error> {
        self.save_to(&default_path())
    }

    /// 指定パスへ設定を保存する
    ///
    /// 一時ファイルへ書いて同期してから差し替える。本ファイルは先に消さない
    ///
    /// # Arguments
    /// * `self` - 保存する設定
    /// * `path` - 書き込み先の TOML パス
    ///
    /// # Returns
    /// * `Result<(), Error>` - 成功時は `()`
    ///
    /// # Errors
    /// ディレクトリ作成、書き込み、または差し替えに失敗した場合
    pub fn save_to(&self, path: &Path) -> Result<(), Error> {
        crate::persist::write_toml(self, path)
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
