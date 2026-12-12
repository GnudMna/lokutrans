//! デスクトップ通知
//!
//! Windows トーストを表示する

use lokutrans::{Error, NotifyError};
use tauri_winrt_notification::{Duration, IconCrop, Toast};

// ======================================================================
// 定数
// ======================================================================

/// スタートメニュー / トースト用の `AppUserModelID`
const APP_ID: &str = "GnudMna.lokutrans";

const ICON_PNG: &[u8] = include_bytes!("../../../../assets/icon.png");

// ======================================================================
// 公開関数
// ======================================================================

/// 未パッケージでもトーストが出るよう、アプリ ID をユーザー登録する
///
/// 単一インスタンスと判定された起動でだけ呼ぶ。ポータブル版は `IconUri` を登録しない
pub fn register() {
    if let Err(error) = register_windows() {
        log::warn!("通知のアプリ登録に失敗しました: {error}");
    }
}

/// 短いトーストを表示する
///
/// # Arguments
/// * `title` - トーストの見出し
/// * `body` - 本文
pub fn show(title: &str, body: &str) {
    emit(title, body, None, ToastLength::Short);
}

/// 短いトーストを、表示を終えるまで待って出す
///
/// 直後にプロセスを終えるときに使う (別スレッドで出すと表示前に終了する)
///
/// # Arguments
/// * `title` - トーストの見出し
/// * `body` - 本文
pub fn show_now(title: &str, body: &str) {
    if let Err(error) = show_impl(title, body, None, ToastLength::Short) {
        log::warn!("通知に失敗しました: {error}");
    }
}

/// 翻訳結果など、本文を読ませるトーストを表示する
///
/// # Arguments
/// * `title` - トーストの見出し
/// * `body` - 本文
pub fn show_result(title: &str, body: &str) {
    emit(
        title,
        body,
        Some("クリップボードにコピーしました"),
        ToastLength::Long,
    );
}

/// クリップボード翻訳の完了をトーストで知らせる
///
/// 訳文を含めないときは方向と文字数だけ出す
///
/// # Arguments
/// * `title` - トーストの見出し
/// * `text` - 翻訳結果
/// * `include_text` - 訳文を本文に含めるか
pub fn show_translation_result(title: &str, text: &str, include_text: bool) {
    if include_text {
        show_result(title, text);
    } else {
        show(title, &translation_toast_body(text, false));
    }
}

// ======================================================================
// 内部関数
// ======================================================================

/// クリップボード翻訳完了トーストの本文を返す
///
/// # Arguments
/// * `text` - 翻訳結果
/// * `include_text` - 訳文を本文に含めるか
///
/// # Returns
/// * `String` - トースト本文
fn translation_toast_body(text: &str, include_text: bool) -> String {
    if include_text {
        truncate(text, 180)
    } else {
        format!("{} 文字をクリップボードへ戻しました", text.chars().count())
    }
}

#[derive(Clone, Copy)]
enum ToastLength {
    Short,
    Long,
}

fn emit(title: &str, body: &str, footer: Option<&str>, length: ToastLength) {
    let title = title.to_owned();
    let body = body.to_owned();
    let footer = footer.map(str::to_owned);
    if let Err(error) = std::thread::Builder::new()
        .name("lokutrans-toast".to_owned())
        .spawn(move || {
            if let Err(error) = show_impl(&title, &body, footer.as_deref(), length) {
                log::warn!("通知に失敗しました: {error}");
            }
        })
    {
        log::warn!("通知スレッドを起動できません: {error}");
    }
}

fn show_impl(
    title: &str,
    body: &str,
    footer: Option<&str>,
    length: ToastLength,
) -> Result<(), Error> {
    let truncated = truncate(body, 180);
    let duration = match length {
        ToastLength::Short => Duration::Short,
        ToastLength::Long => Duration::Long,
    };
    let icon = icon_path();
    let mut toast = Toast::new(APP_ID)
        .title(title)
        .text1(&truncated)
        .duration(duration);
    if icon.exists() {
        toast = toast.icon(&icon, IconCrop::Square, "Lokutrans");
    }
    if let Some(footer) = footer {
        toast = toast.text2(footer);
    }
    toast
        .show()
        .map_err(|error| NotifyError::Show(error.to_string()))?;
    log::info!("トーストを表示しました: {title}");
    Ok(())
}

fn register_windows() -> Result<(), Error> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let icon = icon_path();
    // 内容が同じなら書き換えず、表示中のトーストが読むアイコンと競合させない
    lokutrans::write_atomic_if_changed(&icon, ICON_PNG)?;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(format!(r"SOFTWARE\Classes\AppUserModelId\{APP_ID}"))
        .map_err(|error| NotifyError::Register(error.to_string()))?;
    key.set_value("DisplayName", &"Lokutrans")
        .map_err(|error| NotifyError::Register(error.to_string()))?;
    let icon_uri = icon.to_string_lossy().into_owned();
    if lokutrans::paths::is_portable_mode() {
        // ポータブル版はフォルダを消すだけで片づけたいため、フォルダ内を指す IconUri は残さない
        // トースト本体はアイコンを実行時にパスで渡すので表示には影響しない
        if key
            .get_value::<String, _>("IconUri")
            .is_ok_and(|current| current == icon_uri)
            && let Err(error) = key.delete_value("IconUri")
        {
            log::warn!("IconUri を消せません: {error}");
        }
    } else {
        key.set_value("IconUri", &icon_uri)
            .map_err(|error| NotifyError::Register(error.to_string()))?;
    }
    key.set_value("IconBackgroundColor", &"2A9AAA")
        .map_err(|error| NotifyError::Register(error.to_string()))?;

    let (settings, _) = hkcu
        .create_subkey(format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Notifications\Settings\{APP_ID}"
        ))
        .map_err(|error| NotifyError::Register(error.to_string()))?;
    settings
        .set_value("Enabled", &1u32)
        .map_err(|error| NotifyError::Register(error.to_string()))?;
    settings
        .set_value("ShowInActionCenter", &1u32)
        .map_err(|error| NotifyError::Register(error.to_string()))?;
    Ok(())
}

fn icon_path() -> std::path::PathBuf {
    lokutrans::paths::notify_icon_file()
}

fn truncate(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::{translation_toast_body, truncate};

    /// 制限以内ならそのまま、超えたら末尾を省略すること
    #[test]
    fn truncate_keeps_short_text_and_ellipsis_long_text() {
        assert_eq!(truncate("abc", 3), "abc");
        assert_eq!(truncate("abcd", 3), "ab…");
    }

    /// 訳文を含めるときは本文、含めないときは文字数だけ出すこと
    #[test]
    fn translation_toast_body_hides_text_when_disabled() {
        assert_eq!(translation_toast_body("こんにちは", true), "こんにちは");
        assert_eq!(
            translation_toast_body("こんにちは", false),
            "5 文字をクリップボードへ戻しました"
        );
        assert_eq!(
            translation_toast_body("", false),
            "0 文字をクリップボードへ戻しました"
        );
    }
}
