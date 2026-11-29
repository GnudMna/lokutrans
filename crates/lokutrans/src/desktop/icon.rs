//! トレイとウィンドウで共有するアイコン画素
//!
//! 埋め込み RGBA をウィンドウとトレイそれぞれのサイズで返す

const WINDOW_SIZE: u32 = 256;
const TRAY_SIZE: u32 = 32;

const WINDOW_RGBA: &[u8] = include_bytes!("../../../../assets/icon-256.rgba");
const TRAY_RGBA: &[u8] = include_bytes!("../../../../assets/icon-32.rgba");

const _: () = assert!(WINDOW_RGBA.len() == 256 * 256 * 4);
const _: () = assert!(TRAY_RGBA.len() == 32 * 32 * 4);

/// ウィンドウ / タスクバー用の RGBA を返す
///
/// # Returns
/// * `(Vec<u8>, u32, u32)` - 画素列・幅・高さ
#[must_use]
pub fn app_icon_rgba() -> (Vec<u8>, u32, u32) {
    (WINDOW_RGBA.to_vec(), WINDOW_SIZE, WINDOW_SIZE)
}

/// トレイ用の RGBA を返す
///
/// # Returns
/// * `(Vec<u8>, u32, u32)` - 画素列・幅・高さ
#[must_use]
pub fn tray_icon_rgba() -> (Vec<u8>, u32, u32) {
    (TRAY_RGBA.to_vec(), TRAY_SIZE, TRAY_SIZE)
}
