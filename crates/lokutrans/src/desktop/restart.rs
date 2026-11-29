//! UI スレッドの panic 後にプロセスを起動し直す
//!
//! tao / WebView2 の内部状態は panic 後に信用できないため、同じプロセスでは作り直さず新しいプロセスへ引き継ぐ。
//! 起動直後の panic が続くときは再起動をやめ、繰り返し落ちる状態に入らないようにする

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use lokutrans::APP_NAME;

use super::notify;
use super::wakeup::{InstanceLock, acquire_instance_lock};

// ======================================================================
// 定数
// ======================================================================

/// 再起動したプロセスへ、続けて再起動した回数を渡す引数
const RESTART_FLAG: &str = "--restarted-after-panic";

/// 続けて再起動してよい回数
const MAX_RESTARTS: u32 = 3;

/// これより長く動いてから panic したときは、続けて落ちたとみなさず回数を数え直す
const STABLE_UPTIME: Duration = Duration::from_mins(1);

/// 再起動した側が、元のプロセスの終了を待つ時間
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// 元のプロセスの終了を確かめる間隔
const LOCK_POLL: Duration = Duration::from_millis(200);

/// 再起動したときに利用者へ出す文言
const RESTARTED_MESSAGE: &str = "内部エラーが発生したため再起動しました";

/// 再起動をやめたときに利用者へ出す文言
const GAVE_UP_MESSAGE: &str = "内部エラーが続けて発生したため終了しました";

// ======================================================================
// パブリック関数
// ======================================================================

/// コマンドラインから、続けて再起動した回数を返す
///
/// # Returns
/// * `u32` - 再起動で起動されたときの回数。通常の起動は `0`
#[must_use]
pub(crate) fn restart_count() -> u32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_restart_count(&args)
}

/// 多重起動を検出し、最初のインスタンスなら起動中の印を取得する
///
/// 再起動で起動されたときは、元のプロセスが終わって印が外れるまで待つ
///
/// # Arguments
/// * `restart_count` - 続けて再起動した回数
///
/// # Returns
/// * `Result<Option<InstanceLock>>` - 最初のインスタンスなら `Some`、既存インスタンスがあれば `None`
///
/// # Errors
/// ミューテックスを作成できない場合
pub(crate) fn acquire_instance_lock_for(
    restart_count: u32,
) -> windows::core::Result<Option<InstanceLock>> {
    if restart_count == 0 {
        return acquire_instance_lock();
    }
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        let lock = acquire_instance_lock()?;
        if lock.is_some() || Instant::now() >= deadline {
            return Ok(lock);
        }
        thread::sleep(LOCK_POLL);
    }
}

/// 再起動で起動されたことを利用者へ知らせる
///
/// # Arguments
/// * `restart_count` - 続けて再起動した回数。`0` なら何もしない
pub(crate) fn notify_if_restarted(restart_count: u32) {
    if restart_count > 0 {
        log::warn!("panic のあとに再起動しました ({restart_count} 回目)");
        notify::show(APP_NAME, RESTARTED_MESSAGE);
    }
}

/// UI スレッドの panic のあと、新しいプロセスを起動して終了する
///
/// 起動中の印は終了まで持ったままにし、再起動した側は元のプロセスが消えてから動き出す。
/// 起動直後の panic が続いたときは再起動せず、知らせてから終了する
///
/// # Arguments
/// * `restart_count` - このプロセスを起動するまでに続けて再起動した回数
/// * `uptime` - このプロセスが panic するまで動いた時間
pub(crate) fn exit_after_panic(restart_count: u32, uptime: Duration) -> ! {
    match next_restart_count(restart_count, uptime) {
        Some(next) if spawn_restarted(next) => {
            log::warn!("UI スレッドの panic のため再起動します ({next} 回目)");
        }
        Some(_) => notify::show_now(APP_NAME, GAVE_UP_MESSAGE),
        None => {
            log::error!("panic が続けて発生したため再起動をやめて終了します");
            notify::show_now(APP_NAME, GAVE_UP_MESSAGE);
        }
    }
    // 起動中の印 (`InstanceLock`) はドロップせず、プロセスの終了で外す
    std::process::exit(1);
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 引数から、続けて再起動した回数を読む
///
/// # Arguments
/// * `args` - プログラム名を除いたコマンドライン引数
///
/// # Returns
/// * `u32` - 回数。引数が無い、または数値でなければ `0`
fn parse_restart_count(args: &[String]) -> u32 {
    args.iter()
        .position(|arg| arg == RESTART_FLAG)
        .and_then(|index| args.get(index + 1))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// 次に起動するプロセスへ渡す再起動の回数を決める
///
/// # Arguments
/// * `restart_count` - このプロセスを起動するまでに続けて再起動した回数
/// * `uptime` - このプロセスが panic するまで動いた時間
///
/// # Returns
/// * `Option<u32>` - 再起動するなら次の回数。上限を超えたら `None`
fn next_restart_count(restart_count: u32, uptime: Duration) -> Option<u32> {
    let next = if uptime >= STABLE_UPTIME {
        1
    } else {
        restart_count.saturating_add(1)
    };
    (next <= MAX_RESTARTS).then_some(next)
}

/// 自分自身を、再起動の回数を付けて新しいプロセスとして起動する
///
/// # Arguments
/// * `count` - 新しいプロセスへ渡す再起動の回数
///
/// # Returns
/// * `bool` - 起動できたら `true`
fn spawn_restarted(count: u32) -> bool {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            log::error!("再起動する実行ファイルの場所を取得できません: {error}");
            return false;
        }
    };
    match Command::new(exe)
        .arg(RESTART_FLAG)
        .arg(count.to_string())
        .spawn()
    {
        Ok(_) => true,
        Err(error) => {
            log::error!("再起動できませんでした: {error}");
            false
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    /// 再起動の引数から回数を読み、無い・壊れているときは通常の起動とみなすこと
    #[test]
    fn parse_restart_count_reads_flag_value() {
        assert_eq!(parse_restart_count(&args(&[RESTART_FLAG, "2"])), 2);
        // 引数が無ければ通常の起動
        assert_eq!(parse_restart_count(&args(&[])), 0);
        // 値が欠けている・数値でないときも通常の起動
        assert_eq!(parse_restart_count(&args(&[RESTART_FLAG])), 0);
        assert_eq!(parse_restart_count(&args(&[RESTART_FLAG, "x"])), 0);
    }

    /// 起動直後の panic は回数を重ね、上限を超えたら再起動しないこと
    #[test]
    fn next_restart_count_stops_after_repeated_early_panics() {
        let early = Duration::from_secs(1);
        assert_eq!(next_restart_count(0, early), Some(1));
        assert_eq!(
            next_restart_count(MAX_RESTARTS - 1, early),
            Some(MAX_RESTARTS)
        );
        assert_eq!(next_restart_count(MAX_RESTARTS, early), None);
    }

    /// しばらく動いてからの panic は回数を数え直すこと
    #[test]
    fn next_restart_count_resets_after_stable_uptime() {
        assert_eq!(next_restart_count(MAX_RESTARTS, STABLE_UPTIME), Some(1));
    }
}
