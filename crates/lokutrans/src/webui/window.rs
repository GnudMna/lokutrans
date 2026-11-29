//! 翻訳ウィンドウ (tao) と、その中の WebView2 (wry)
//!
//! 位置は物理ピクセル、サイズは論理ポイントの `WindowGeometry` で保存し、どのモニタからも外れていれば中央へ戻す。
//! 履歴・用語集・設定はこのウィンドウの中の画面として開く

use lokutrans::{APP_NAME, AppConfig, ColorScheme, WindowGeometry};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Icon, Theme, Window, WindowBuilder};
use wry::{
    DragDropEvent, NewWindowResponse, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

use super::assets::{self, MAIN_URL, SCHEME};
use super::ipc;
use super::{FileDrop, UserEvent};
use crate::desktop::foreground;
use crate::desktop::geometry::from_parts;
use crate::desktop::icon;

// ======================================================================
// 定数
// ======================================================================

/// モニタの内側に残っていれば戻さない幅 (論理ポイント)
const MIN_VISIBLE: f64 = 80.0;

/// 読み込み前に見える背景色 (`ui/src/style.css` の `--bg` と揃える)
const DARK_BACKGROUND: (u8, u8, u8, u8) = (32, 32, 32, 255);
const LIGHT_BACKGROUND: (u8, u8, u8, u8) = (243, 243, 243, 255);

// ======================================================================
// 型
// ======================================================================

/// ウィンドウと、その中の WebView
///
/// どちらもメインスレッドから動かさない。ドロップでウィンドウを閉じる
pub(super) struct WebWindow {
    /// 画面。ウィンドウより先にドロップする
    webview: WebView,
    window: Window,
}

impl WebWindow {
    /// ウィンドウを開いて前面へ出す
    ///
    /// tao の `set_focus` は前面化のために Alt の押下と解放を `SendInput` で偽装し、
    /// ホットキーで呼ぶと続けて押した修飾キー付きのホットキーが効かなくなるため使わない
    ///
    /// # Arguments
    /// * `self` - ウィンドウ
    pub(super) fn show(&self) {
        self.window.set_visible(true);
        self.window.set_minimized(false);
        if let Some(hwnd) = foreground::hwnd_value(&self.window) {
            foreground::bring_to_foreground(hwnd);
        }
    }

    /// ウィンドウを隠す
    ///
    /// # Arguments
    /// * `self` - ウィンドウ
    pub(super) fn hide(&self) {
        self.window.set_visible(false);
    }

    /// 位置を物理ピクセル、サイズを論理ポイントで読む
    ///
    /// 最小化中は位置が画面外の値になるため読まない
    ///
    /// # Arguments
    /// * `self` - ウィンドウ
    ///
    /// # Returns
    /// * `Option<WindowGeometry>` - 読めて範囲内なら位置とサイズ
    pub(super) fn read_geometry(&self) -> Option<WindowGeometry> {
        if self.window.is_minimized() {
            return None;
        }
        let scale = self.window.scale_factor();
        let position = self.window.outer_position().ok()?;
        let size = self.window.inner_size().to_logical::<f32>(scale);
        from_parts(position.x, position.y, size.width, size.height)
    }

    /// 配色を切り替える (タイトルバー・読み込み前の背景・スクロールバー)
    ///
    /// ページの中の配色は、送る状態の `theme` で画面が切り替える
    ///
    /// # Arguments
    /// * `self` - ウィンドウ
    /// * `color_scheme` - 新しい配色
    pub(super) fn set_color_scheme(&self, color_scheme: ColorScheme) {
        let (theme, background) = webview_theme(color_scheme);
        self.window.set_theme(Some(window_theme(color_scheme)));
        if let Err(error) = self.webview.set_theme(theme) {
            log::warn!("WebView の配色を変えられません: {error}");
        }
        if let Err(error) = self.webview.set_background_color(background) {
            log::warn!("WebView の背景色を変えられません: {error}");
        }
    }

    /// 画面へ状態を渡す
    ///
    /// 読み込み前なら届かないが、画面は読み込み後に `ready` を送って取り直す
    ///
    /// # Arguments
    /// * `self` - ウィンドウ
    /// * `state_json` - ページが受け取る状態の JSON
    pub(super) fn send_state(&self, state_json: &str) {
        let script = format!("window.lokutrans?.receive({state_json});");
        if let Err(error) = self.webview.evaluate_script(&script) {
            log::warn!("画面へ状態を送れません: {error}");
        }
    }
}

// ======================================================================
// 関数
// ======================================================================

/// 隠した状態の翻訳ウィンドウと WebView を作る
///
/// 画面からの操作はイベントループへ `UserEvent::Ui` として積む
///
/// # Arguments
/// * `target` - ウィンドウを作るイベントループ
/// * `context` - WebView2 のデータフォルダ。WebView より長く生かす
/// * `config` - 位置・サイズ・配色を読む設定
/// * `proxy` - 画面からの操作を積む先
///
/// # Returns
/// * `Result<WebWindow, String>` - 作ったウィンドウと WebView
///
/// # Errors
/// ウィンドウを作れない、または `WebView2` を初期化できない場合
pub(super) fn create_main(
    target: &EventLoopWindowTarget<UserEvent>,
    context: &mut WebContext,
    config: &AppConfig,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<WebWindow, String> {
    let [width, height] = config.viewport_inner_size();
    let [min_width, min_height] = WindowGeometry::min_inner_size();
    let mut builder = window_builder(APP_NAME.to_owned(), config.color_scheme)
        .with_inner_size(LogicalSize::new(width, height))
        .with_min_inner_size(LogicalSize::new(min_width, min_height));
    if let Some([x, y]) = config.viewport_position() {
        builder = builder.with_position(PhysicalPosition::new(x, y));
    }
    let window = builder
        .build(target)
        .map_err(|error| format!("翻訳ウィンドウを作れませんでした: {error}"))?;
    keep_on_screen(&window);
    let webview = build_webview(&window, context, config.color_scheme, proxy)?;
    Ok(WebWindow { webview, window })
}

/// 隠した状態のウィンドウの共通設定を返す
///
/// # Arguments
/// * `title` - タイトル
/// * `color_scheme` - タイトルバーの配色
///
/// # Returns
/// * `WindowBuilder` - サイズと位置を足す前の設定
fn window_builder(title: String, color_scheme: ColorScheme) -> WindowBuilder {
    let theme = window_theme(color_scheme);
    let (rgba, icon_width, icon_height) = icon::app_icon_rgba();
    let icon = Icon::from_rgba(rgba, icon_width, icon_height)
        .map_err(|error| log::warn!("ウィンドウアイコンを作れません: {error}"))
        .ok();
    WindowBuilder::new()
        .with_title(title)
        .with_visible(false)
        .with_focused(false)
        .with_theme(Some(theme))
        .with_window_icon(icon)
}

/// ウィンドウの中に WebView を作り、ページを開く
///
/// # Arguments
/// * `window` - 中に置くウィンドウ
/// * `context` - WebView2 のデータフォルダ
/// * `color_scheme` - 読み込み前の背景とスクロールバーの配色
/// * `proxy` - 画面からの操作を積む先
///
/// # Returns
/// * `Result<WebView, String>` - 作った WebView
///
/// # Errors
/// `WebView2` を初期化できない場合
fn build_webview(
    window: &Window,
    context: &mut WebContext,
    color_scheme: ColorScheme,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<WebView, String> {
    let (theme, background) = webview_theme(color_scheme);
    let drop_proxy = proxy.clone();
    WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol(SCHEME.to_owned(), |_, request| assets::respond(&request))
        .with_url(MAIN_URL)
        // 埋め込んだ画面の外 (落としたファイルやリンク先) へは移らず、新しいウィンドウも開かない。
        // 外部のページは画面から IPC で頼み、決まった URL だけをブラウザで開く
        .with_navigation_handler(|url| assets::is_embedded_url(&url))
        .with_new_window_req_handler(|url, _| {
            log::warn!("新しいウィンドウを開く要求を断りました: {url}");
            NewWindowResponse::Deny
        })
        .with_ipc_handler(move |request| {
            if let Some(message) = ipc::parse(&request) {
                let _ = proxy.send_event(UserEvent::Ui(message));
            }
        })
        .with_background_color(background)
        .with_theme(theme)
        // 再読み込み (F5) や印刷 (Ctrl+P) などのブラウザの操作を無効にする。編集の操作は残る
        .with_browser_accelerator_keys(false)
        // 右クリックの既定メニューは貼り付けのある編集欄だけで使い、それ以外は画面側 (`ui/src/context-menu.ts`) で自前のメニューに替える
        // 開発者ツール (F12) は debug ビルドでのみ開く
        .with_devtools(cfg!(debug_assertions))
        // 落としたファイルはページで開かず、ファイル翻訳の一覧へ加える
        .with_drag_drop_handler(move |event| {
            let drop = match event {
                DragDropEvent::Enter { .. } => FileDrop::Hover(true),
                DragDropEvent::Leave => FileDrop::Hover(false),
                DragDropEvent::Drop { paths, .. } => FileDrop::Dropped(paths),
                _ => return true,
            };
            let _ = drop_proxy.send_event(UserEvent::Drop(drop));
            true
        })
        .build(window)
        .map_err(|error| format!("WebView2 を初期化できませんでした: {error}"))
}

/// タイトルバーの配色を返す
///
/// # Arguments
/// * `color_scheme` - 配色
///
/// # Returns
/// * `Theme` - tao の配色
const fn window_theme(color_scheme: ColorScheme) -> Theme {
    match color_scheme {
        ColorScheme::Dark => Theme::Dark,
        ColorScheme::Light => Theme::Light,
    }
}

/// WebView の配色と読み込み前の背景色を返す
///
/// # Arguments
/// * `color_scheme` - 配色
///
/// # Returns
/// * `(wry::Theme, (u8, u8, u8, u8))` - WebView の配色と背景色
const fn webview_theme(color_scheme: ColorScheme) -> (wry::Theme, (u8, u8, u8, u8)) {
    match color_scheme {
        ColorScheme::Dark => (wry::Theme::Dark, DARK_BACKGROUND),
        ColorScheme::Light => (wry::Theme::Light, LIGHT_BACKGROUND),
    }
}

/// どのモニタからも外れていれば、主モニタの中央へ戻す
///
/// モニタ構成が変わって保存位置が見えなくなった場合に備える
///
/// # Arguments
/// * `window` - 確かめるウィンドウ
fn keep_on_screen(window: &Window) {
    let Ok(position) = window.outer_position() else {
        return;
    };
    let size = window.outer_size();
    let margin = MIN_VISIBLE * window.scale_factor();
    let visible = window
        .available_monitors()
        .any(|monitor| overlaps(position, size, monitor.position(), monitor.size(), margin));
    if visible {
        return;
    }
    let Some(monitor) = window
        .primary_monitor()
        .or_else(|| window.current_monitor())
    else {
        return;
    };
    window.set_outer_position(centered(monitor.position(), monitor.size(), size));
}

/// ウィンドウがモニタと `margin` 以上重なるか
///
/// # Arguments
/// * `position` - ウィンドウの左上 (物理ピクセル)
/// * `size` - ウィンドウの大きさ (物理ピクセル)
/// * `area_position` - モニタの左上 (物理ピクセル)
/// * `area_size` - モニタの大きさ (物理ピクセル)
/// * `margin` - 重なりとみなす最小の幅と高さ
///
/// # Returns
/// * `bool` - 縦横とも `margin` 以上重なれば `true`
fn overlaps(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    area_position: PhysicalPosition<i32>,
    area_size: PhysicalSize<u32>,
    margin: f64,
) -> bool {
    let overlap = |start: i32, length: u32, area_start: i32, area_length: u32| {
        let (start, area_start) = (f64::from(start), f64::from(area_start));
        (start + f64::from(length)).min(area_start + f64::from(area_length)) - start.max(area_start)
    };
    overlap(position.x, size.width, area_position.x, area_size.width) >= margin
        && overlap(position.y, size.height, area_position.y, area_size.height) >= margin
}

/// モニタの中央へ置く左上の位置を返す
///
/// # Arguments
/// * `area_position` - モニタの左上 (物理ピクセル)
/// * `area_size` - モニタの大きさ (物理ピクセル)
/// * `size` - ウィンドウの大きさ (物理ピクセル)
///
/// # Returns
/// * `PhysicalPosition<i32>` - ウィンドウの左上。モニタより大きければモニタの左上
fn centered(
    area_position: PhysicalPosition<i32>,
    area_size: PhysicalSize<u32>,
    size: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    let offset =
        |area: u32, length: u32| i32::try_from(area.saturating_sub(length) / 2).unwrap_or(0);
    PhysicalPosition::new(
        area_position
            .x
            .saturating_add(offset(area_size.width, size.width)),
        area_position
            .y
            .saturating_add(offset(area_size.height, size.height)),
    )
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// モニタと十分に重なるときだけ見えているとみなすこと
    #[test]
    fn overlaps_requires_margin_inside_area() {
        let area = PhysicalPosition::new(0, 0);
        let area_size = PhysicalSize::new(1920, 1080);
        let size = PhysicalSize::new(800, 600);
        let at = |x, y| PhysicalPosition::new(x, y);
        // モニタの内側
        assert!(overlaps(at(100, 100), size, area, area_size, 80.0));
        // 右端から少しだけはみ出す
        assert!(overlaps(at(1800, 100), size, area, area_size, 80.0));
        // 重なりが margin より狭い
        assert!(!overlaps(at(1860, 100), size, area, area_size, 80.0));
        // 外したモニタがあった位置
        assert!(!overlaps(at(-2000, 100), size, area, area_size, 80.0));
    }

    /// モニタの中央へ置き、はみ出すときは左上へ寄せること
    #[test]
    fn centered_places_window_in_middle() {
        let area = PhysicalPosition::new(1920, 0);
        let area_size = PhysicalSize::new(1920, 1080);
        assert_eq!(
            centered(area, area_size, PhysicalSize::new(800, 600)),
            PhysicalPosition::new(1920 + 560, 240)
        );
        assert_eq!(
            centered(area, area_size, PhysicalSize::new(4000, 3000)),
            area
        );
    }
}
