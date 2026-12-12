//! クリップボードの読み書き
//!
//! グローバルホットキーと GUI から共有するテキストの入出力
//! ホットキー翻訳は読み取り時点の本文と世代を照合し、変わっていれば書き戻さない

#![expect(
    unsafe_code,
    reason = "クリップボード世代番号の取得 (Win32)。docs/dev/quality.md の Lint 方針で許可"
)]

use arboard::SetExtWindows;
use lokutrans::{ClipboardError, Error};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

// ======================================================================
// 型
// ======================================================================

/// 読み取り時点のクリップボード状態
///
/// ホットキー翻訳の書き戻し前に、本文と `GetClipboardSequenceNumber` を照合する
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    /// 読み取った本文
    pub text: String,
    /// `GetClipboardSequenceNumber` の値
    sequence: u32,
}

/// 条件付き書き戻しの結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBack {
    /// 読み取り時のままなので書いた
    Written,
    /// 読み取り後に内容が変わっていた
    SkippedChanged,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// クリップボードから文字列を読む
///
/// # Returns
/// * `Result<String, Error>` - クリップボード上の文字列
///
/// # Errors
/// クリップボードが使えない、または文字列でない場合
pub fn read_text() -> Result<String, Error> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| ClipboardError::Open(error.to_string()))?;
    clipboard
        .get_text()
        .map_err(|error| Error::from(ClipboardError::Read(error.to_string())))
}

/// クリップボードへ文字列を書く
///
/// 翻訳結果を Win+V の履歴とクラウド同期へ残さないよう、除外フォーマットを付けて書く
///
/// # Arguments
/// * `text` - 書き込む文字列
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// クリップボードが使えない場合
pub fn write_text(text: &str) -> Result<(), Error> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| ClipboardError::Open(error.to_string()))?;
    clipboard
        .set()
        .exclude_from_history()
        .exclude_from_cloud()
        .text(text)
        .map_err(|error| Error::from(ClipboardError::Write(error.to_string())))
}

/// 本文と世代番号をまとめて読む
///
/// 世代は本文の直後に取る。読み取り中に変わった場合は書き戻し側で弾く
///
/// # Returns
/// * `Result<ClipboardSnapshot, Error>` - 読み取り時点の本文と世代
///
/// # Errors
/// クリップボードが使えない、または文字列でない場合
pub fn read_snapshot() -> Result<ClipboardSnapshot, Error> {
    let text = read_text()?;
    Ok(ClipboardSnapshot {
        text,
        sequence: clipboard_sequence(),
    })
}

/// スナップショットと現在のクリップボードが一致するときだけ書く
///
/// 世代または本文が読み取り時と違う、あるいはテキスト以外になっているときは書かない
///
/// # Arguments
/// * `snapshot` - 依頼時に読んだクリップボード
/// * `text` - 書き込む翻訳結果
///
/// # Returns
/// * `Result<WriteBack, Error>` - 書いたか、変わっていたので見送ったか
///
/// # Errors
/// 一致しているのに書き込みへ失敗した場合
pub fn write_text_if_unchanged(
    snapshot: &ClipboardSnapshot,
    text: &str,
) -> Result<WriteBack, Error> {
    let sequence = clipboard_sequence();
    let current = read_text().ok();
    if !write_back_allowed(snapshot, sequence, current.as_deref()) {
        return Ok(WriteBack::SkippedChanged);
    }
    if clipboard_sequence() != snapshot.sequence {
        return Ok(WriteBack::SkippedChanged);
    }
    write_text(text)?;
    Ok(WriteBack::Written)
}

// ======================================================================
// プライベート関数
// ======================================================================

/// クリップボードの世代番号を返す
///
/// # Returns
/// * `u32` - `GetClipboardSequenceNumber`
fn clipboard_sequence() -> u32 {
    // SAFETY: 引数もポインタもなく、セッション内の世代番号を読むだけ。クリップボードは開かない
    unsafe { GetClipboardSequenceNumber() }
}

/// 書き戻してよいかを世代と本文で判定する
///
/// # Arguments
/// * `snapshot` - 依頼時に読んだクリップボード
/// * `sequence` - いまの世代番号
/// * `current_text` - いまの本文。テキストでなければ `None`
///
/// # Returns
/// * `bool` - 両方一致すれば `true`
fn write_back_allowed(
    snapshot: &ClipboardSnapshot,
    sequence: u32,
    current_text: Option<&str>,
) -> bool {
    sequence == snapshot.sequence && current_text == Some(snapshot.text.as_str())
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::{ClipboardSnapshot, write_back_allowed};

    fn snapshot(text: &str, sequence: u32) -> ClipboardSnapshot {
        ClipboardSnapshot {
            text: text.to_owned(),
            sequence,
        }
    }

    /// 世代と本文が同じなら書き戻してよいこと
    #[test]
    fn write_back_allowed_when_sequence_and_text_match() {
        let snap = snapshot("hello", 7);
        assert!(write_back_allowed(&snap, 7, Some("hello")));
    }

    /// 世代が変わっていれば書き戻さないこと
    #[test]
    fn write_back_denied_when_sequence_changed() {
        let snap = snapshot("hello", 7);
        assert!(!write_back_allowed(&snap, 8, Some("hello")));
    }

    /// 本文が変わっていれば書き戻さないこと
    #[test]
    fn write_back_denied_when_text_changed() {
        let snap = snapshot("hello", 7);
        assert!(!write_back_allowed(&snap, 7, Some("other")));
    }

    /// テキスト以外 (画像など) なら書き戻さないこと
    #[test]
    fn write_back_denied_when_current_is_not_text() {
        let snap = snapshot("hello", 7);
        assert!(!write_back_allowed(&snap, 7, None));
    }
}
