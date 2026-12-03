//! 履歴 1 件の画面向け表示
//!
//! 照合用のキー・経過表示・一覧向けのプレビューを作る

use std::hash::{DefaultHasher, Hash, Hasher};

use super::HistoryEntry;

// ======================================================================
// パブリック関数
// ======================================================================

impl HistoryEntry {
    /// 画面と照合するための識別キーを返す
    ///
    /// 同じ秒に記録された別の履歴を区別できるよう、時刻に原文・訳文のハッシュを足す。
    /// 同じプロセスの中でだけ比べる (永続化しない)
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - `{時刻}-{ハッシュ}` の形のキー
    #[must_use]
    pub fn key(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.input.hash(&mut hasher);
        self.output.hash(&mut hasher);
        format!("{}-{:016x}", self.unix_secs, hasher.finish())
    }

    /// 一覧向けの経過表示を返す
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    /// * `now_unix` - 現在の UNIX 秒
    ///
    /// # Returns
    /// * `String` - `たった今` / `N分前` など
    #[must_use]
    pub fn age_label(&self, now_unix: u64) -> String {
        format_age(now_unix.saturating_sub(self.unix_secs))
    }

    /// 一覧向けに原文を短くする
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - 1 行のプレビュー
    #[must_use]
    pub fn input_preview(&self) -> String {
        preview_line(&self.input, 48)
    }

    /// 一覧向けに訳文を短くする
    ///
    /// # Arguments
    /// * `self` - 履歴 1 件
    ///
    /// # Returns
    /// * `String` - 1 行のプレビュー
    #[must_use]
    pub fn output_preview(&self) -> String {
        preview_line(&self.output, 48)
    }
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 経過秒を `たった今` / `N分前` / `N時間前` / `N日前` にする
pub(crate) fn format_age(elapsed: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    if elapsed < MINUTE {
        "たった今".to_owned()
    } else if elapsed < HOUR {
        format!("{}分前", elapsed / MINUTE)
    } else if elapsed < DAY {
        format!("{}時間前", elapsed / HOUR)
    } else {
        format!("{}日前", elapsed / DAY)
    }
}

fn preview_line(text: &str, max_chars: usize) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    let flat = flat.trim();
    let count = flat.chars().count();
    if count <= max_chars {
        return flat.to_owned();
    }
    let mut out: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
