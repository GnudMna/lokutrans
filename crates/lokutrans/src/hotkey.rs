//! グローバルホットキーの設定表現
//!
//! `config.toml` 向けの表示文字列 (`Ctrl+Alt+T`) と、登録用の `Code` / 修飾キーへ変換する

use std::fmt;
use std::str::FromStr;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 3 つのグローバルホットキー
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyConfig {
    /// クリップボード翻訳
    #[serde(default = "HotkeySpec::translate_default")]
    pub translate: HotkeySpec,
    /// 翻訳ウィンドウを開く
    #[serde(default = "HotkeySpec::open_default")]
    pub open: HotkeySpec,
    /// アプリを終了する
    #[serde(default = "HotkeySpec::quit_default")]
    pub quit: HotkeySpec,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            translate: HotkeySpec::translate_default(),
            open: HotkeySpec::open_default(),
            quit: HotkeySpec::quit_default(),
        }
    }
}

impl HotkeyConfig {
    /// 同じショートカットが複数の操作に割り当てられているか
    ///
    /// # Arguments
    /// * `self` - 判定するホットキー設定
    ///
    /// # Returns
    /// * `Option<(&'static str, &'static str)>` - 衝突している操作名の組
    #[must_use]
    pub fn duplicate_pair(&self) -> Option<(&'static str, &'static str)> {
        if self.translate == self.open {
            Some(("クリップボード翻訳", "翻訳ウィンドウ"))
        } else if self.translate == self.quit {
            Some(("クリップボード翻訳", "終了"))
        } else if self.open == self.quit {
            Some(("翻訳ウィンドウ", "終了"))
        } else {
            None
        }
    }

    /// 登録に使えない割り当てを既定値へ戻す
    ///
    /// 衝突している場合は 3 つとも既定へ戻す
    ///
    /// # Arguments
    /// * `self` - 戻す対象の割り当て
    pub fn sanitize(&mut self) {
        if !self.translate.is_valid_global() {
            self.translate = HotkeySpec::translate_default();
        }
        if !self.open.is_valid_global() {
            self.open = HotkeySpec::open_default();
        }
        if !self.quit.is_valid_global() {
            self.quit = HotkeySpec::quit_default();
        }
        if self.duplicate_pair().is_some() {
            *self = Self::default();
        }
    }
}

/// 1 つのグローバルホットキー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "修飾キーごとの押下の有無をそのまま持つため"
)]
pub struct HotkeySpec {
    /// Ctrl
    pub ctrl: bool,
    /// Alt
    pub alt: bool,
    /// Shift
    pub shift: bool,
    /// Win (`Super`)
    pub win: bool,
    /// 修飾以外のキー
    pub key: HotkeyKey,
}

impl HotkeySpec {
    /// クリップボード翻訳の既定 (`Ctrl+Alt+T`)
    ///
    /// # Returns
    /// * `Self` - `Ctrl+Alt+T`
    #[must_use]
    pub const fn translate_default() -> Self {
        Self::ctrl_alt(HotkeyKey::T)
    }

    /// 翻訳ウィンドウを開く既定 (`Ctrl+Alt+W`)
    ///
    /// # Returns
    /// * `Self` - `Ctrl+Alt+W`
    #[must_use]
    pub const fn open_default() -> Self {
        Self::ctrl_alt(HotkeyKey::W)
    }

    /// 終了の既定 (`Ctrl+Alt+Q`)
    ///
    /// # Returns
    /// * `Self` - `Ctrl+Alt+Q`
    #[must_use]
    pub const fn quit_default() -> Self {
        Self::ctrl_alt(HotkeyKey::Q)
    }

    const fn ctrl_alt(key: HotkeyKey) -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key,
        }
    }

    /// グローバル登録してよい組み合わせか
    ///
    /// 誤爆を避けるため、文字キーは `Ctrl` / `Alt` / `Win` のいずれかが必要
    /// ファンクションキーは修飾なしでも可
    ///
    /// # Arguments
    /// * `self` - 判定するショートカット
    ///
    /// # Returns
    /// * `bool` - 登録してよいなら `true`
    #[must_use]
    pub const fn is_valid_global(self) -> bool {
        if self.key.is_function() {
            return true;
        }
        self.ctrl || self.alt || self.win
    }

    /// `global-hotkey` の `HotKey` へ変換する
    ///
    /// # Arguments
    /// * `self` - 変換するショートカット
    ///
    /// # Returns
    /// * `HotKey` - 登録用のホットキー
    #[must_use]
    pub fn to_hotkey(self) -> HotKey {
        let mut mods = Modifiers::empty();
        if self.ctrl {
            mods |= Modifiers::CONTROL;
        }
        if self.alt {
            mods |= Modifiers::ALT;
        }
        if self.shift {
            mods |= Modifiers::SHIFT;
        }
        if self.win {
            mods |= Modifiers::META;
        }
        HotKey::new(Some(mods), self.key.to_code())
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        parts.push(self.key.as_str());
        f.write_str(&parts.join("+"))
    }
}

impl FromStr for HotkeySpec {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let tokens: Vec<&str> = raw
            .split('+')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return Err("ホットキーが空です".to_owned());
        }

        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut win = false;
        let mut key = None;

        for token in tokens {
            match token.to_ascii_uppercase().as_str() {
                "CTRL" | "CONTROL" => ctrl = true,
                "ALT" | "OPTION" => alt = true,
                "SHIFT" => shift = true,
                "WIN" | "WINDOWS" | "SUPER" | "META" | "CMD" | "COMMAND" => win = true,
                _ => {
                    if key.is_some() {
                        return Err(format!("ホットキーの形式が不正です: {raw}"));
                    }
                    key = Some(HotkeyKey::from_token(token)?);
                }
            }
        }

        let key = key.ok_or_else(|| format!("キーが指定されていません: {raw}"))?;
        Ok(Self {
            ctrl,
            alt,
            shift,
            win,
            key,
        })
    }
}

impl Serialize for HotkeySpec {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for HotkeySpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

/// 修飾以外のキー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyKey {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Space,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Minus,
    Equal,
    Comma,
    Period,
    Slash,
    Semicolon,
    Quote,
    BracketLeft,
    BracketRight,
    Backslash,
    Backquote,
}

impl HotkeyKey {
    const fn is_function(self) -> bool {
        matches!(
            self,
            Self::F1
                | Self::F2
                | Self::F3
                | Self::F4
                | Self::F5
                | Self::F6
                | Self::F7
                | Self::F8
                | Self::F9
                | Self::F10
                | Self::F11
                | Self::F12
        )
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::F => "F",
            Self::G => "G",
            Self::H => "H",
            Self::I => "I",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::M => "M",
            Self::N => "N",
            Self::O => "O",
            Self::P => "P",
            Self::Q => "Q",
            Self::R => "R",
            Self::S => "S",
            Self::T => "T",
            Self::U => "U",
            Self::V => "V",
            Self::W => "W",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Digit0 => "0",
            Self::Digit1 => "1",
            Self::Digit2 => "2",
            Self::Digit3 => "3",
            Self::Digit4 => "4",
            Self::Digit5 => "5",
            Self::Digit6 => "6",
            Self::Digit7 => "7",
            Self::Digit8 => "8",
            Self::Digit9 => "9",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::Space => "Space",
            Self::Tab => "Tab",
            Self::Enter => "Enter",
            Self::Escape => "Esc",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Insert => "Insert",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::ArrowUp => "Up",
            Self::ArrowDown => "Down",
            Self::ArrowLeft => "Left",
            Self::ArrowRight => "Right",
            Self::Minus => "-",
            Self::Equal => "=",
            Self::Comma => ",",
            Self::Period => ".",
            Self::Slash => "/",
            Self::Semicolon => ";",
            Self::Quote => "'",
            Self::BracketLeft => "[",
            Self::BracketRight => "]",
            Self::Backslash => "\\",
            Self::Backquote => "`",
        }
    }

    fn from_token(token: &str) -> Result<Self, String> {
        let upper = token.to_ascii_uppercase();
        let stripped = upper.strip_prefix("KEY").unwrap_or(&upper);
        let key = match stripped {
            "A" => Self::A,
            "B" => Self::B,
            "C" => Self::C,
            "D" => Self::D,
            "E" => Self::E,
            "F" => Self::F,
            "G" => Self::G,
            "H" => Self::H,
            "I" => Self::I,
            "J" => Self::J,
            "K" => Self::K,
            "L" => Self::L,
            "M" => Self::M,
            "N" => Self::N,
            "O" => Self::O,
            "P" => Self::P,
            "Q" => Self::Q,
            "R" => Self::R,
            "S" => Self::S,
            "T" => Self::T,
            "U" => Self::U,
            "V" => Self::V,
            "W" => Self::W,
            "X" => Self::X,
            "Y" => Self::Y,
            "Z" => Self::Z,
            "0" | "DIGIT0" | "NUM0" => Self::Digit0,
            "1" | "DIGIT1" | "NUM1" => Self::Digit1,
            "2" | "DIGIT2" | "NUM2" => Self::Digit2,
            "3" | "DIGIT3" | "NUM3" => Self::Digit3,
            "4" | "DIGIT4" | "NUM4" => Self::Digit4,
            "5" | "DIGIT5" | "NUM5" => Self::Digit5,
            "6" | "DIGIT6" | "NUM6" => Self::Digit6,
            "7" | "DIGIT7" | "NUM7" => Self::Digit7,
            "8" | "DIGIT8" | "NUM8" => Self::Digit8,
            "9" | "DIGIT9" | "NUM9" => Self::Digit9,
            "F1" => Self::F1,
            "F2" => Self::F2,
            "F3" => Self::F3,
            "F4" => Self::F4,
            "F5" => Self::F5,
            "F6" => Self::F6,
            "F7" => Self::F7,
            "F8" => Self::F8,
            "F9" => Self::F9,
            "F10" => Self::F10,
            "F11" => Self::F11,
            "F12" => Self::F12,
            "SPACE" => Self::Space,
            "TAB" => Self::Tab,
            "ENTER" | "RETURN" => Self::Enter,
            "ESC" | "ESCAPE" => Self::Escape,
            "BACKSPACE" => Self::Backspace,
            "DELETE" | "DEL" => Self::Delete,
            "INSERT" | "INS" => Self::Insert,
            "HOME" => Self::Home,
            "END" => Self::End,
            "PAGEUP" | "PGUP" => Self::PageUp,
            "PAGEDOWN" | "PGDN" => Self::PageDown,
            "UP" | "ARROWUP" => Self::ArrowUp,
            "DOWN" | "ARROWDOWN" => Self::ArrowDown,
            "LEFT" | "ARROWLEFT" => Self::ArrowLeft,
            "RIGHT" | "ARROWRIGHT" => Self::ArrowRight,
            "-" | "MINUS" => Self::Minus,
            "=" | "EQUAL" | "EQUALS" => Self::Equal,
            "," | "COMMA" => Self::Comma,
            "." | "PERIOD" => Self::Period,
            "/" | "SLASH" => Self::Slash,
            ";" | "SEMICOLON" => Self::Semicolon,
            "'" | "QUOTE" => Self::Quote,
            "[" | "BRACKETLEFT" => Self::BracketLeft,
            "]" | "BRACKETRIGHT" => Self::BracketRight,
            "\\" | "BACKSLASH" => Self::Backslash,
            "`" | "BACKQUOTE" | "BACKTICK" => Self::Backquote,
            _ => return Err(format!("未対応のキーです: {token}")),
        };
        Ok(key)
    }

    const fn to_code(self) -> Code {
        match self {
            Self::A => Code::KeyA,
            Self::B => Code::KeyB,
            Self::C => Code::KeyC,
            Self::D => Code::KeyD,
            Self::E => Code::KeyE,
            Self::F => Code::KeyF,
            Self::G => Code::KeyG,
            Self::H => Code::KeyH,
            Self::I => Code::KeyI,
            Self::J => Code::KeyJ,
            Self::K => Code::KeyK,
            Self::L => Code::KeyL,
            Self::M => Code::KeyM,
            Self::N => Code::KeyN,
            Self::O => Code::KeyO,
            Self::P => Code::KeyP,
            Self::Q => Code::KeyQ,
            Self::R => Code::KeyR,
            Self::S => Code::KeyS,
            Self::T => Code::KeyT,
            Self::U => Code::KeyU,
            Self::V => Code::KeyV,
            Self::W => Code::KeyW,
            Self::X => Code::KeyX,
            Self::Y => Code::KeyY,
            Self::Z => Code::KeyZ,
            Self::Digit0 => Code::Digit0,
            Self::Digit1 => Code::Digit1,
            Self::Digit2 => Code::Digit2,
            Self::Digit3 => Code::Digit3,
            Self::Digit4 => Code::Digit4,
            Self::Digit5 => Code::Digit5,
            Self::Digit6 => Code::Digit6,
            Self::Digit7 => Code::Digit7,
            Self::Digit8 => Code::Digit8,
            Self::Digit9 => Code::Digit9,
            Self::F1 => Code::F1,
            Self::F2 => Code::F2,
            Self::F3 => Code::F3,
            Self::F4 => Code::F4,
            Self::F5 => Code::F5,
            Self::F6 => Code::F6,
            Self::F7 => Code::F7,
            Self::F8 => Code::F8,
            Self::F9 => Code::F9,
            Self::F10 => Code::F10,
            Self::F11 => Code::F11,
            Self::F12 => Code::F12,
            Self::Space => Code::Space,
            Self::Tab => Code::Tab,
            Self::Enter => Code::Enter,
            Self::Escape => Code::Escape,
            Self::Backspace => Code::Backspace,
            Self::Delete => Code::Delete,
            Self::Insert => Code::Insert,
            Self::Home => Code::Home,
            Self::End => Code::End,
            Self::PageUp => Code::PageUp,
            Self::PageDown => Code::PageDown,
            Self::ArrowUp => Code::ArrowUp,
            Self::ArrowDown => Code::ArrowDown,
            Self::ArrowLeft => Code::ArrowLeft,
            Self::ArrowRight => Code::ArrowRight,
            Self::Minus => Code::Minus,
            Self::Equal => Code::Equal,
            Self::Comma => Code::Comma,
            Self::Period => Code::Period,
            Self::Slash => Code::Slash,
            Self::Semicolon => Code::Semicolon,
            Self::Quote => Code::Quote,
            Self::BracketLeft => Code::BracketLeft,
            Self::BracketRight => Code::BracketRight,
            Self::Backslash => Code::Backslash,
            Self::Backquote => Code::Backquote,
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests;
