//! `lokutrans` 用のメインクレート
//!
//! 単一インスタンスのトレイ常駐アプリを起動する
//!
//! UI は WebView2 (wry + tao) の `webui` で開く

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("lokutrans は Windows 専用です");

mod desktop;
mod webui;

use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::time::Instant;

use lokutrans::{APP_NAME, AppConfig, logging, paths};

fn main() {
    let log_file = paths::log_file();
    if let Err(error) = run(&log_file) {
        log::error!("{error}");
        desktop::notify::show_now(APP_NAME, &error);
        std::process::exit(1);
    }
}

fn run(log_file: &Path) -> Result<(), String> {
    let restart_count = desktop::restart::restart_count();
    let instance = desktop::restart::acquire_instance_lock_for(restart_count);
    // 2 つ目のプロセスがログをローテーションすると先発の書き込み先がずれるため、
    // ロックを得た側だけが初期化する
    if !matches!(instance, Ok(None)) {
        init_log(log_file);
    }
    let instance = instance.map_err(|error| format!("多重起動の検出に失敗しました: {error}"))?;
    let Some(instance) = instance else {
        if !desktop::wakeup::request_show() {
            desktop::notify::show_now(APP_NAME, "すでに起動しています");
        }
        return Ok(());
    };

    // WebView2 ランタイムが無いと画面を作れないため、警告して終了する
    if let Err(error) = wry::webview_version() {
        log::error!("WebView2 ランタイムが見つかりません: {error}");
        desktop::message_box::warn(
            APP_NAME,
            "WebView2 ランタイムが見つかりません。\n\
             Microsoft Edge WebView2 ランタイムをインストールしてから、もう一度起動してください。",
        );
        return Ok(());
    }

    // 二重起動の 2 つ目では登録しない (先に起動した側が登録済み)
    desktop::notify::register();
    desktop::restart::notify_if_restarted(restart_count);
    lokutrans::cleanup_stale_tmp_files();
    lokutrans::resume::cleanup_stale_checkpoints(&lokutrans::resume::default_dir());
    lokutrans::update::cleanup_stale_update_work_dirs();
    // 中断された更新の新旧混在を残さない (単一インスタンスの確保後に行う)
    if let Some(message) = lokutrans::update::recover_interrupted_portable_update() {
        desktop::notify::show(APP_NAME, &message);
    }
    let loaded = AppConfig::load();
    let started = Instant::now();
    // UI スレッドの panic は tao が捕まえたあと投げ直すため、ここまで抜けてくる
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| webui::run(loaded)));
    let Ok(result) = outcome else {
        // panic の位置は panic フックがログへ残す
        desktop::restart::exit_after_panic(restart_count, started.elapsed());
    };
    result?;

    drop(instance);
    Ok(())
}

fn init_log(log_file: &Path) {
    if let Ok(file) = logging::open_rotating_log(log_file) {
        let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
            .format(|buf, record| {
                writeln!(
                    buf,
                    "{} [{}] {}",
                    buf.timestamp(),
                    record.level(),
                    record.args()
                )
            })
            .target(env_logger::Target::Pipe(Box::new(file)))
            .try_init();
    } else {
        let _ = env_logger::try_init();
    }
    logging::install_panic_hook();
}
