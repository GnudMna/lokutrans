//! 更新プログラム (`lokutrans-updater.exe`)
//!
//! 常駐アプリが `%TEMP%` へコピーして起動する。ダウンロード・インストール・再起動・結果の表示を行う

#![windows_subsystem = "windows"]

use std::process::ExitCode;

fn main() -> ExitCode {
    lokutrans_updater::run_updater()
}
