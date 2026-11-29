//! サイズ上限つきのログファイル
//!
//! 現行ファイルが上限を超えたら `lokutrans.log.1` へ退避し、古い世代は捨てる
//! トレイ常駐で無制限に肥大化しないようにする
//! リリース版は標準エラーを持たないため、panic の発生位置もこのログへ残す
//! 翻訳文を含み得る panic メッセージや推論器のエラー文字列は書かない

use std::backtrace::{Backtrace, BacktraceStatus};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

// ======================================================================
// 定数
// ======================================================================

/// 現行ログの最大サイズ
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;
/// 残す退避世代数 (`lokutrans.log.1` から)
pub const LOG_BACKUP_COUNT: u8 = 2;

// ======================================================================
// パブリック型
// ======================================================================

/// サイズ上限で世代ローテーションするログファイル
pub struct RotatingLog {
    /// 現行ファイルのパス
    path: PathBuf,
    /// 追記中のファイル。退避の直前は閉じる
    file: Option<File>,
    /// 現行ファイルのバイト数
    written: u64,
    /// 現行ファイルの最大サイズ
    max_bytes: u64,
    /// 残す退避世代数
    backup_count: u8,
    /// 退避に失敗した後、この大きさに達するまで再試行しない
    retry_at: u64,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 既定の上限と世代数でローテーション付きログを開く
///
/// 親ディレクトリが無ければ作る
/// 既存ファイルがすでに上限以上なら、開く前に退避する
///
/// # Arguments
/// * `path` - 現行ログのパス
///
/// # Returns
/// * `io::Result<RotatingLog>` - 追記可能なログ
///
/// # Errors
/// ディレクトリ作成、退避、またはファイルオープンに失敗した場合
pub fn open_rotating_log(path: &Path) -> io::Result<RotatingLog> {
    open_rotating_log_with(path, MAX_LOG_BYTES, LOG_BACKUP_COUNT)
}

/// 上限と世代数を指定してローテーション付きログを開く
///
/// テストから小さい上限を渡す
///
/// # Arguments
/// * `path` - 現行ログのパス
/// * `max_bytes` - 現行ファイルの最大サイズ
/// * `backup_count` - 残す退避世代数
///
/// # Returns
/// * `io::Result<RotatingLog>` - 追記可能なログ
///
/// # Errors
/// ディレクトリ作成、退避、またはファイルオープンに失敗した場合
pub fn open_rotating_log_with(
    path: &Path,
    max_bytes: u64,
    backup_count: u8,
) -> io::Result<RotatingLog> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let max_bytes = max_bytes.max(1);
    if file_len(path) >= max_bytes {
        rotate_backups(path, backup_count)?;
    }

    let file = open_append(path)?;
    let written = file.metadata()?.len();
    Ok(RotatingLog {
        path: path.to_path_buf(),
        file: Some(file),
        written,
        max_bytes,
        backup_count,
        retry_at: 0,
    })
}

/// panic の発生位置をログへ記録するフックを入れる
///
/// ロガーの初期化後に呼ぶ。既存のフック (標準エラーへの出力) も続けて呼ぶ
/// 文字列スライスの panic などは対象の文字列をメッセージに含めるため、ログへは本文を書かない
/// バックトレースは `RUST_BACKTRACE` が有効なときだけ付ける
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let location = info.location().map_or_default(ToString::to_string);
        let backtrace = Backtrace::capture();
        log::error!(
            "{}",
            panic_report(thread.name().unwrap_or("<unnamed>"), &location, &backtrace,)
        );
        log::logger().flush();
        previous(info);
    }));
}

// ======================================================================
// プライベート関数
// ======================================================================

/// panic をログ 1 件分の文字列にまとめる
///
/// panic メッセージは翻訳対象の文字列を含み得るため載せない
///
/// # Arguments
/// * `thread` - panic したスレッド名
/// * `location` - 発生位置 (`file:line:col`)。不明なら空
/// * `backtrace` - 取得したバックトレース。無効なら付けない
///
/// # Returns
/// * `String` - ログへ書く本文
fn panic_report(thread: &str, location: &str, backtrace: &Backtrace) -> String {
    let location = if location.is_empty() {
        "位置不明"
    } else {
        location
    };
    let report = format!("スレッド '{thread}' で panic しました ({location})");
    if backtrace.status() == BacktraceStatus::Captured {
        format!("{report}\n{backtrace}")
    } else {
        report
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// `path` の世代番号付き退避パスを返す
///
/// # Arguments
/// * `path` - 現行ログ
/// * `generation` - 1 以上の世代
///
/// # Returns
/// * `PathBuf` - `{name}.{generation}`
fn backup_path(path: &Path, generation: u8) -> PathBuf {
    let mut name = path
        .file_name()
        .map_or_else(|| "lokutrans.log".into(), std::ffi::OsStr::to_os_string);
    name.push(format!(".{generation}"));
    path.with_file_name(name)
}

/// 現行ファイルを `.1` へずらし、最古の世代を捨てる
///
/// # Arguments
/// * `path` - 現行ログ
/// * `backup_count` - 残す世代数。0 なら現行を削除するだけ
///
/// # Errors
/// 削除またはリネームに失敗した場合
fn rotate_backups(path: &Path, backup_count: u8) -> io::Result<()> {
    if backup_count == 0 {
        if path.exists() {
            fs::remove_file(path)?;
        }
        return Ok(());
    }

    let oldest = backup_path(path, backup_count);
    if oldest.exists() {
        fs::remove_file(&oldest)?;
    }

    for generation in (1..backup_count).rev() {
        let from = backup_path(path, generation);
        if !from.exists() {
            continue;
        }
        let to = backup_path(path, generation + 1);
        if to.exists() {
            fs::remove_file(&to)?;
        }
        fs::rename(&from, &to)?;
    }

    if path.exists() {
        let first = backup_path(path, 1);
        if first.exists() {
            fs::remove_file(&first)?;
        }
        fs::rename(path, first)?;
    }
    Ok(())
}

impl RotatingLog {
    /// 追記先を返し、閉じていれば開き直す
    ///
    /// # Arguments
    /// * `self` - ローテーション中のログ
    ///
    /// # Returns
    /// * `io::Result<&mut File>` - 現行ファイル
    ///
    /// # Errors
    /// ファイルを開けない場合
    fn current_file(&mut self) -> io::Result<&mut File> {
        if self.file.is_none() {
            let file = open_append(&self.path)?;
            self.written = file.metadata()?.len();
            self.file = Some(file);
        }
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("ログファイルを開けません"))
    }

    /// 現行ファイルを退避し、空のファイルを開き直す
    ///
    /// # Arguments
    /// * `self` - ローテーション中のログ
    ///
    /// # Errors
    /// 退避または再オープンに失敗した場合
    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
            drop(file);
        }
        rotate_backups(&self.path, self.backup_count)?;
        let file = open_append(&self.path)?;
        self.written = file.metadata()?.len();
        self.file = Some(file);
        Ok(())
    }
}

impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !buf.is_empty()
            && self.written > 0
            && self.written >= self.retry_at
            && self
                .written
                .saturating_add(u64::try_from(buf.len()).unwrap_or(u64::MAX))
                > self.max_bytes
        {
            // 退避に失敗しても現行ファイルへの追記は続ける
            // 毎回の再試行を避けるため、さらに 1 ファイル分書くまで待つ
            match self.rotate() {
                Ok(()) => self.retry_at = 0,
                Err(_) => self.retry_at = self.written.saturating_add(self.max_bytes),
            }
        }
        let n = self.current_file()?.write(buf)?;
        self.written = self
            .written
            .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn log_path(root: &Path) -> PathBuf {
        root.join("lokutrans.log")
    }

    /// 上限を超えた追記で現行を `.1` へ退避すること
    #[test]
    fn write_past_limit_rotates_to_backup() {
        let root_guard = TempDir::new("log-rotate");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        let mut log = open_rotating_log_with(&path, 8, 2).expect("open");
        log.write_all(b"abcdef").expect("first");
        log.write_all(b"ghijkl").expect("second");
        log.flush().expect("flush");
        drop(log);

        let current = fs::read(&path).expect("current");
        assert_eq!(current, b"ghijkl");
        assert_eq!(fs::read(backup_path(&path, 1)).expect("backup"), b"abcdef");
        assert!(!backup_path(&path, 2).exists());
    }

    /// 退避に失敗しても現行ファイルへ追記し続けること
    ///
    /// 退避先がディレクトリで消せない状況を作る
    #[test]
    fn keeps_appending_when_rotation_fails() {
        let root_guard = TempDir::new("log-rotate-fail");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        fs::create_dir(backup_path(&path, 1)).expect("blocker");
        let mut log = open_rotating_log_with(&path, 4, 1).expect("open");
        log.write_all(b"aaaa").expect("a");
        // 上限超過で退避に失敗しても書き込みは成功する
        log.write_all(b"bbbb").expect("b");
        log.write_all(b"cccc").expect("c");
        log.flush().expect("flush");
        drop(log);

        assert_eq!(fs::read(&path).expect("current"), b"aaaabbbbcccc");
    }

    /// 世代数を超えた退避ファイルは捨てること
    #[test]
    fn rotates_drop_oldest_backup() {
        let root_guard = TempDir::new("log-generations");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        let mut log = open_rotating_log_with(&path, 4, 2).expect("open");
        log.write_all(b"aaaa").expect("a");
        log.write_all(b"bbbb").expect("b");
        log.write_all(b"cccc").expect("c");
        log.flush().expect("flush");
        drop(log);

        assert_eq!(fs::read(&path).expect("current"), b"cccc");
        assert_eq!(fs::read(backup_path(&path, 1)).expect(".1"), b"bbbb");
        assert_eq!(fs::read(backup_path(&path, 2)).expect(".2"), b"aaaa");
        assert!(!backup_path(&path, 3).exists());
    }

    /// 開く時点で上限以上なら先に退避すること
    #[test]
    fn open_rotates_existing_oversized_file() {
        let root_guard = TempDir::new("log-open-rotate");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(&path, b"already-too-big").expect("seed");

        let log = open_rotating_log_with(&path, 8, 1).expect("open");
        drop(log);

        assert_eq!(file_len(&path), 0);
        assert_eq!(
            fs::read(backup_path(&path, 1)).expect("backup"),
            b"already-too-big"
        );
    }

    /// 1 回の書き込みが上限を超えても無限ローテーションしないこと
    #[test]
    fn oversized_single_write_does_not_loop() {
        let root_guard = TempDir::new("log-huge-line");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        let mut log = open_rotating_log_with(&path, 4, 1).expect("open");
        log.write_all(b"0123456789").expect("huge");
        log.flush().expect("flush");
        drop(log);

        assert_eq!(fs::read(&path).expect("current"), b"0123456789");
        assert!(!backup_path(&path, 1).exists());
    }

    /// 退避世代が 0 なら現行を消して作り直すこと
    #[test]
    fn zero_backups_deletes_current() {
        let root_guard = TempDir::new("log-no-backup");
        let root = root_guard.path().to_path_buf();
        let path = log_path(&root);
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(&path, b"old").expect("seed");
        rotate_backups(&path, 0).expect("rotate");
        assert!(!path.exists());
    }

    /// panic の記録にスレッド名と位置を含め、メッセージは含めないこと
    #[test]
    fn panic_report_includes_thread_and_location_without_message() {
        let report = panic_report("infer", "src/glossary.rs:10:5", &Backtrace::disabled());
        assert_eq!(
            report,
            "スレッド 'infer' で panic しました (src/glossary.rs:10:5)"
        );

        // 位置が取れないときは位置不明と書く
        let report = panic_report("main", "", &Backtrace::disabled());
        assert!(report.contains("(位置不明)"), "{report}");
    }

    /// 既定上限と世代数が文書どおりであること
    #[test]
    fn defaults_are_one_mib_and_two_backups() {
        assert_eq!(MAX_LOG_BYTES, 1024 * 1024);
        assert_eq!(LOG_BACKUP_COUNT, 2);
    }
}
