//! 設定画面からのホットキーの割り当て変更
//!
//! 1 枠の割り当てを検証して設定を組み立て、登録し直す。登録できなかった枠は元の割り当てへ戻す

use lokutrans::hotkey::{HotkeyConfig, HotkeySpec};

use super::hotkey::{HotkeySession, HotkeySlot, register_slots, reregister, settle_hotkeys};

// ======================================================================
// 型
// ======================================================================

/// 割り当てを受け付けなかった理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HotkeyRejection {
    /// 設定画面へ出す説明
    pub message: String,
    /// ステータス行へ出す要約
    pub status: &'static str,
}

/// 登録し直した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HotkeyChange {
    /// 実際に使う割り当て。登録できなかった枠は元に戻してある
    pub config: HotkeyConfig,
    /// 一部を登録できなかったときの説明 (設定画面と通知へ出す)
    pub failure: Option<String>,
}

// ======================================================================
// 関数
// ======================================================================

/// 1 枠の割り当てを変えた設定を返す
///
/// 登録できない組み合わせと、他の枠との重複は受け付けない
///
/// # Arguments
/// * `current` - 変更前の設定
/// * `slot` - 変える枠
/// * `spec` - 新しいショートカット
///
/// # Returns
/// * `Result<HotkeyConfig, HotkeyRejection>` - 変更後の設定。拒否時は理由
pub(crate) fn hotkeys_with_assignment(
    current: HotkeyConfig,
    slot: HotkeySlot,
    spec: HotkeySpec,
) -> Result<HotkeyConfig, HotkeyRejection> {
    if !spec.is_valid_global() {
        return Err(HotkeyRejection {
            message:
                "文字キーには Ctrl または Alt (または Win) を付けてください。F1〜F12 は単独でも登録できます"
                    .to_owned(),
            status: "ホットキーを変更できませんでした",
        });
    }

    let mut next = current;
    slot.set(&mut next, spec);
    if let Some((left, right)) = next.duplicate_pair() {
        return Err(HotkeyRejection {
            message: format!("{left} と {right} が同じキーです"),
            status: "ホットキーが重複しています",
        });
    }
    Ok(next)
}

/// 割り当てを登録し直し、セッションの登録状態を差し替える
///
/// 登録できなかった枠は `previous` の割り当てへ戻して登録し直す
///
/// # Arguments
/// * `session` - 登録済みのホットキー
/// * `previous` - 変更前の割り当て
/// * `requested` - 新しい割り当て
///
/// # Returns
/// * `Option<HotkeyChange>` - 登録し直した結果。ホットキーを初期化できていなければ `None`
pub(crate) fn apply_hotkey_config(
    session: &mut HotkeySession,
    previous: HotkeyConfig,
    requested: HotkeyConfig,
) -> Option<HotkeyChange> {
    let manager = session.manager.as_ref()?;
    let outcome = reregister(manager, session.registered, &requested);
    let settled = settle_hotkeys(requested, previous, &outcome.failed);
    let mut registered = outcome.registered;
    let mut errors = outcome.errors;
    if !outcome.failed.is_empty() {
        let retry = register_slots(manager, registered, &settled, &outcome.failed);
        registered = retry.registered;
        errors.extend(retry.errors);
    }
    session.registered = registered;
    session.ids = registered.ids();
    let failure = (!outcome.failed.is_empty() || !errors.is_empty())
        .then(|| hotkey_failure_message(!outcome.failed.is_empty(), &errors));
    Some(HotkeyChange {
        config: settled,
        failure,
    })
}

/// ホットキーの一部を登録できなかったときの説明を返す
///
/// # Arguments
/// * `reverted` - 登録できず元に戻した枠があるか
/// * `errors` - 個別の失敗理由
///
/// # Returns
/// * `String` - 設定画面と通知へ出す文言
fn hotkey_failure_message(reverted: bool, errors: &[String]) -> String {
    let joined = errors.join("\n");
    if reverted {
        format!("登録できなかった割り当ては元に戻しました\n{joined}")
    } else {
        joined
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(raw: &str) -> HotkeySpec {
        raw.parse().expect("spec")
    }

    /// 空いている組み合わせはその枠だけを書き換えること
    #[test]
    fn assignment_updates_only_the_requested_slot() {
        let current = HotkeyConfig::default();
        let next = hotkeys_with_assignment(current, HotkeySlot::Open, spec("Ctrl+Shift+O"))
            .expect("accepted");
        assert_eq!(next.open, spec("Ctrl+Shift+O"));
        assert_eq!(next.translate, current.translate);
        assert_eq!(next.quit, current.quit);

        // ファンクションキーは単独でも受け付ける
        let next =
            hotkeys_with_assignment(current, HotkeySlot::Quit, spec("F12")).expect("function key");
        assert_eq!(next.quit, spec("F12"));
    }

    /// 修飾の無い文字キーは登録前に拒否すること
    #[test]
    fn assignment_rejects_bare_letter() {
        let rejection =
            hotkeys_with_assignment(HotkeyConfig::default(), HotkeySlot::Translate, spec("T"))
                .expect_err("bare letter");
        assert_eq!(rejection.status, "ホットキーを変更できませんでした");
        assert!(
            rejection.message.contains("Ctrl または Alt"),
            "{}",
            rejection.message
        );
    }

    /// 他の枠と同じキーは重複している操作名を挙げて拒否すること
    #[test]
    fn assignment_rejects_duplicate_with_names() {
        let current = HotkeyConfig::default();
        let rejection = hotkeys_with_assignment(current, HotkeySlot::Quit, current.translate)
            .expect_err("duplicate");
        assert_eq!(
            rejection,
            HotkeyRejection {
                message: "クリップボード翻訳 と 終了 が同じキーです".to_owned(),
                status: "ホットキーが重複しています",
            }
        );

        // 同じ枠へ同じキーを入れ直すのは重複ではない
        assert_eq!(
            hotkeys_with_assignment(current, HotkeySlot::Translate, current.translate),
            Ok(current)
        );
    }

    /// 元に戻した枠があるときだけ前置きを付けること
    #[test]
    fn failure_message_mentions_revert_only_when_reverted() {
        let errors = vec![
            "Ctrl+Alt+T: 使用中".to_owned(),
            "Ctrl+Alt+Q: 使用中".to_owned(),
        ];
        assert_eq!(
            hotkey_failure_message(false, &errors),
            "Ctrl+Alt+T: 使用中\nCtrl+Alt+Q: 使用中"
        );
        assert_eq!(
            hotkey_failure_message(true, &errors),
            "登録できなかった割り当ては元に戻しました\nCtrl+Alt+T: 使用中\nCtrl+Alt+Q: 使用中"
        );
    }
}
