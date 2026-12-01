//! 更新アセットのダウンロード・検証・展開
//!
//! インストール先には触れない。ここで失敗・中断しても、動作中のアプリに影響しない

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zip::ZipArchive;

use super::error::UpdateError;
use super::signature::{
    download_signature, embedded_signing_keys, signature_asset_name, verify_file_signature,
};
use super::types::{AvailableUpdate, PreparedPackage};
use super::validate::{validate_asset_name, validate_release_ref};
use super::verify::download_and_verify;
use super::{GITHUB_BASE_URL, RELEASE_OWNER, RELEASE_REPO, UPDATE_WORK_DIR_NAME};

// ======================================================================
// 定数
// ======================================================================

/// 更新作業フォルダの中身を残骸とみなすまでの経過時間
///
/// 更新プログラムの実行中に消さないよう、十分に長くとる
const STALE_WORK_DIR_AGE: Duration = Duration::from_hours(24);

// ======================================================================
// パブリック関数
// ======================================================================

/// 更新アセットをダウンロードし、検証と展開まで済ませる
///
/// 署名・サイズ・SHA-256 のすべての検証に通ったものだけを返す
///
/// # Arguments
/// * `update` - 確認済みの更新アセット情報
/// * `on_progress` - 受信済みバイト数の通知先
///
/// # Returns
/// * `Result<PreparedPackage, UpdateError>` - インストールできる状態の配布物
///
/// # Errors
/// 名前の検証・ダウンロード・検証・展開のいずれかに失敗した場合
pub(crate) fn prepare_update(
    update: &AvailableUpdate,
    on_progress: &mut dyn FnMut(u64),
) -> Result<PreparedPackage, UpdateError> {
    prepare_update_at(
        update,
        GITHUB_BASE_URL,
        embedded_signing_keys(),
        on_progress,
    )
}

/// 指定したベース URL から更新アセットをダウンロードし、検証と展開まで済ませる
///
/// テストからローカル HTTP サーバへ向けて呼び出す
///
/// # Arguments
/// * `update` - 確認済みの更新アセット情報
/// * `base_url` - GitHub のベース URL (末尾スラッシュなし)
/// * `trusted_keys` - 署名検証に使う minisign 公開鍵 (Base64)
/// * `on_progress` - 受信済みバイト数の通知先
///
/// # Returns
/// * `Result<PreparedPackage, UpdateError>` - インストールできる状態の配布物
///
/// # Errors
/// 名前の検証・ダウンロード・検証・展開のいずれかに失敗した場合
pub(crate) fn prepare_update_at(
    update: &AvailableUpdate,
    base_url: &str,
    trusted_keys: &[&str],
    on_progress: &mut dyn FnMut(u64),
) -> Result<PreparedPackage, UpdateError> {
    // `AvailableUpdate` は公開型で外から組み立てられるため、確認時の検証に頼らずここでも確かめる
    validate_update_names(update)?;
    let work_dir = update_work_dir(&update.latest_version)?;

    let archive_path = work_dir.join(&update.asset_name);
    download_verified_asset(update, base_url, &archive_path, trusted_keys, on_progress)?;

    open_verified_asset(update, &archive_path, &work_dir)
}

/// ダウンロードと展開に使った作業フォルダを削除する
///
/// 削除できなければ残し、次回の起動時に古いものとして掃除する
///
/// # Arguments
/// * `version` - 更新先のバージョン
pub(crate) fn remove_work_dir(version: &str) {
    if validate_release_ref(version).is_err() {
        return;
    }
    if let Err(err) = fs::remove_dir_all(work_dir_path(version))
        && err.kind() != io::ErrorKind::NotFound
    {
        log::warn!("更新作業ディレクトリの削除に失敗: {err}");
    }
}

/// 作業フォルダ・ファイルパス・URL に使う名前をまとめて検証する
///
/// # Errors
/// バージョン・タグ・アセット名のいずれかが単一のパス要素として安全でない場合
fn validate_update_names(update: &AvailableUpdate) -> Result<(), UpdateError> {
    validate_release_ref(&update.latest_version)?;
    validate_release_ref(&update.tag)?;
    validate_asset_name(&update.asset_name)
}

/// アセットと署名をダウンロードし、サイズ・SHA-256・署名を検証する
///
/// 署名は小さいため先に取得し、欠落時はアセット本体をダウンロードしない
/// 署名検証に失敗した場合は保存済みアセットを削除する
///
/// # Errors
/// 公開鍵が無い、署名・アセットの取得失敗、またはサイズ・SHA-256・署名の検証失敗
fn download_verified_asset(
    update: &AvailableUpdate,
    base_url: &str,
    archive_path: &Path,
    trusted_keys: &[&str],
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), UpdateError> {
    if trusted_keys.is_empty() {
        log::warn!("更新署名の公開鍵がビルドに埋め込まれていない");
        return Err(UpdateError::SignatureKeyMissing);
    }

    let signature_url = asset_download_url(
        base_url,
        &update.tag,
        &signature_asset_name(&update.asset_name),
    );
    let signature = download_signature(&signature_url)?;

    let download_url = asset_download_url(base_url, &update.tag, &update.asset_name);
    download_and_verify(
        &download_url,
        archive_path,
        update.size,
        &update.sha256,
        on_progress,
    )?;

    let verified = verify_file_signature(
        archive_path,
        &signature,
        &update.latest_version,
        &update.asset_name,
        trusted_keys,
    );
    if verified.is_err() {
        crate::paths::remove_file_best_effort(archive_path);
    }
    verified
}

/// 検証済みアセットを種類に応じてインストールできる状態にする
///
/// MSI はそのまま使い、ポータブル ZIP は展開する
///
/// # Errors
/// 未対応の形式、または ZIP の展開に失敗した場合
fn open_verified_asset(
    update: &AvailableUpdate,
    archive_path: &Path,
    work_dir: &Path,
) -> Result<PreparedPackage, UpdateError> {
    if Path::new(&update.asset_name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("msi"))
    {
        return Ok(PreparedPackage::Msi {
            path: archive_path.to_path_buf(),
        });
    }

    if update
        .asset_name
        .to_ascii_lowercase()
        .ends_with("-portable.zip")
    {
        let source_dir = extract_portable_zip(archive_path, work_dir)?;
        return Ok(PreparedPackage::Portable { source_dir });
    }

    Err(UpdateError::UnsupportedAsset {
        name: update.asset_name.clone(),
    })
}

/// アセットダウンロード URL を組み立てる
///
/// # Arguments
/// * `base_url` - GitHub のベース URL (末尾スラッシュなし)
/// * `tag` - リリースタグ
/// * `asset_name` - アセット名
///
/// # Returns
/// * `String` - ダウンロード URL
pub(crate) fn asset_download_url(base_url: &str, tag: &str, asset_name: &str) -> String {
    format!("{base_url}/{RELEASE_OWNER}/{RELEASE_REPO}/releases/download/{tag}/{asset_name}")
}

/// 更新先のバージョンに対応する作業ディレクトリのパスを返す
fn work_dir_path(version: &str) -> PathBuf {
    std::env::temp_dir()
        .join(UPDATE_WORK_DIR_NAME)
        .join(version)
}

/// 更新作業用ディレクトリを用意する
///
/// # Errors
/// 一時ディレクトリの作成に失敗した場合
fn update_work_dir(version: &str) -> Result<PathBuf, UpdateError> {
    let base = work_dir_path(version);
    fs::create_dir_all(&base).map_err(|err| {
        log::warn!("更新作業ディレクトリの作成に失敗: {err}");
        UpdateError::WorkDirCreate
    })?;
    Ok(base)
}

/// `%TEMP%` の更新作業フォルダに残った古いダウンロード・展開先を消す
///
/// 失敗・中断した更新のダウンロードや、更新プログラムの複製が残り続けるのを防ぐ。
/// 最終更新から 24 時間以上経ったバージョン別フォルダだけが対象で、失敗は無視する
pub fn cleanup_stale_update_work_dirs() {
    let root = std::env::temp_dir().join(UPDATE_WORK_DIR_NAME);
    sweep_stale_work_dirs(&root, STALE_WORK_DIR_AGE);
}

/// 作業フォルダ直下の古いエントリを消す
///
/// シンボリックリンクは辿らず触らない。使用中で消せないものは残す
///
/// # Arguments
/// * `root` - 更新作業フォルダ
/// * `max_age` - 残骸とみなす経過時間
fn sweep_stale_work_dirs(root: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let (Ok(file_type), Ok(meta)) = (entry.file_type(), entry.metadata()) else {
            continue;
        };
        let stale = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= max_age);
        if !stale {
            continue;
        }
        let path = entry.path();
        let removed = if file_type.is_dir() {
            fs::remove_dir_all(&path)
        } else if file_type.is_file() {
            fs::remove_file(&path)
        } else {
            continue;
        };
        if let Err(err) = removed {
            log::warn!(
                "古い更新作業フォルダの削除に失敗: {}: {err}",
                path.display()
            );
        }
    }
}

/// ポータブル ZIP を展開し、配布物のルートを返す
///
/// # Errors
/// 展開先の準備または ZIP の展開に失敗した場合
fn extract_portable_zip(zip_path: &Path, work_dir: &Path) -> Result<PathBuf, UpdateError> {
    let extract_dir = work_dir.join("extracted");
    if extract_dir.exists()
        && let Err(err) = fs::remove_dir_all(&extract_dir)
    {
        log::warn!("旧展開ディレクトリの削除に失敗: {err}");
        return Err(UpdateError::ExtractDirPrepare);
    }
    fs::create_dir_all(&extract_dir).map_err(|err| {
        log::warn!("展開ディレクトリの作成に失敗: {err}");
        UpdateError::ExtractDirCreate
    })?;

    extract_zip_archive(zip_path, &extract_dir)?;

    Ok(find_portable_root(&extract_dir).unwrap_or(extract_dir))
}

/// ZIP を安全に展開する (Zip Slip 対策付き)
///
/// # Errors
/// ZIP のオープン・解釈・展開のいずれかに失敗した場合
fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<(), UpdateError> {
    let file = File::open(zip_path).map_err(|err| {
        log::warn!("ZIP オープン失敗: {err}");
        UpdateError::ZipOpen
    })?;
    let mut archive = ZipArchive::new(file).map_err(|err| {
        log::warn!("ZIP 解釈失敗: {err}");
        UpdateError::ZipInvalid
    })?;

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|err| {
            log::warn!("ZIP エントリ取得失敗: {err}");
            UpdateError::ZipExtract
        })?;
        let Some(enclosed) = entry.enclosed_name() else {
            log::warn!(
                "不正な ZIP エントリ名をスキップ: {}",
                String::from_utf8_lossy(entry.name_raw())
            );
            continue;
        };
        let out_path = dest_dir.join(enclosed);

        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|err| {
                log::warn!("ZIP ディレクトリ作成失敗: {err}");
                UpdateError::ZipExtract
            })?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                log::warn!("ZIP 親ディレクトリ作成失敗: {err}");
                UpdateError::ZipExtract
            })?;
        }

        let mut out_file = File::create(&out_path).map_err(|err| {
            log::warn!("ZIP 出力ファイル作成失敗: {err}");
            UpdateError::ZipExtract
        })?;
        io::copy(&mut entry, &mut out_file).map_err(|err| {
            log::warn!("ZIP 展開書き込み失敗: {err}");
            UpdateError::ZipExtract
        })?;
    }

    Ok(())
}

/// 展開先直下の単一フォルダがあればそれを返す
fn find_portable_root(extract_dir: &Path) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    let mut files = 0usize;
    let entries = fs::read_dir(extract_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            dirs.push(path);
        } else {
            files += 1;
        }
    }
    if files == 0 && dirs.len() == 1 {
        Some(dirs.remove(0))
    } else {
        None
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::test_support::TempDir;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    /// 指定したエントリを無圧縮で詰めた ZIP を書く
    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).expect("zip create");
        let mut writer = ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, body) in entries {
            writer.start_file(*name, options).expect("start file");
            writer.write_all(body).expect("write");
        }
        writer.finish().expect("finish zip");
    }

    fn sample_update(asset_name: &str) -> AvailableUpdate {
        AvailableUpdate {
            current_version: "1.2.0".to_string(),
            latest_version: "1.2.1".to_string(),
            tag: "v1.2.1".to_string(),
            asset_name: asset_name.to_string(),
            size: 1,
            sha256: "a".repeat(64),
        }
    }

    /// ダウンロード URL が GitHub Releases のパスに従うようにすること
    #[test]
    fn asset_download_url_matches_github_releases() {
        let url = asset_download_url(GITHUB_BASE_URL, "v1.1.1", "lokutrans-1.1.1-x86_64.msi");
        assert_eq!(
            url,
            "https://github.com/GnudMna/lokutrans/releases/download/v1.1.1/lokutrans-1.1.1-x86_64.msi"
        );
    }

    /// ZIP を展開してファイル内容を復元できるようにすること
    #[test]
    fn extract_zip_archive_writes_nested_files() {
        let root = TempDir::new("update-extract");
        let zip_path = root.join("sample.zip");
        let dest = root.join("out");
        write_zip(&zip_path, &[("pkg/PORTABLE.txt", b"portable-ok")]);

        extract_zip_archive(&zip_path, &dest).expect("extract");
        let content = fs::read_to_string(dest.join("pkg").join("PORTABLE.txt")).expect("read");
        assert_eq!(content, "portable-ok");
    }

    /// Zip Slip なエントリを展開先外へ書かないようにすること
    #[test]
    fn extract_zip_archive_skips_zip_slip_entries() {
        let root = TempDir::new("update-slip");
        let zip_path = root.join("slip.zip");
        let dest = root.join("out");
        fs::create_dir_all(&dest).expect("dest");
        write_zip(
            &zip_path,
            &[("../evil.txt", b"evil"), ("safe.txt", b"safe")],
        );

        extract_zip_archive(&zip_path, &dest).expect("extract");
        assert!(dest.join("safe.txt").is_file());
        assert!(!root.join("evil.txt").exists());
    }

    /// ディレクトリエントリを空フォルダとして展開すること
    #[test]
    fn extract_zip_archive_creates_directory_entries() {
        let root = TempDir::new("update-extract-dir");
        let zip_path = root.join("dirs.zip");
        let dest = root.join("out");
        {
            let file = File::create(&zip_path).expect("zip create");
            let mut writer = ZipWriter::new(file);
            writer
                .add_directory("pkg/empty/", SimpleFileOptions::default())
                .expect("add dir");
            writer.finish().expect("finish zip");
        }

        extract_zip_archive(&zip_path, &dest).expect("extract");
        assert!(dest.join("pkg").join("empty").is_dir());
    }

    /// 無い ZIP は `ZipOpen`、ZIP でないファイルは `ZipInvalid` になること
    #[test]
    fn extract_zip_archive_reports_open_and_format_errors() {
        let root = TempDir::new("update-extract-errors");
        let dest = root.join("out");

        // ファイルが無い
        let missing = extract_zip_archive(&root.join("missing.zip"), &dest);
        assert_eq!(missing, Err(UpdateError::ZipOpen));

        // ZIP の形式でない
        let garbage = root.join("garbage.zip");
        fs::write(&garbage, b"this is not a zip").expect("write garbage");
        assert_eq!(
            extract_zip_archive(&garbage, &dest),
            Err(UpdateError::ZipInvalid)
        );
    }

    /// 展開直下の単一フォルダをポータブルルートとして返すようにすること
    #[test]
    fn find_portable_root_returns_single_child_dir() {
        let root = TempDir::new("update-root");
        let nested = root.join("lokutrans-1.1.1-portable");
        fs::create_dir_all(&nested).expect("nested");
        fs::write(nested.join("lokutrans.exe"), b"x").expect("exe");

        let found = find_portable_root(root.path()).expect("portable root");
        assert_eq!(found, nested);
    }

    /// 直下にファイルがある場合はルートを返さないようにすること
    #[test]
    fn find_portable_root_none_when_files_present() {
        let root = TempDir::new("update-root-files");
        fs::write(root.join("lokutrans.exe"), b"x").expect("exe");

        assert!(find_portable_root(root.path()).is_none());
    }

    /// 直下にフォルダが複数あるか空ならルートを返さないこと
    #[test]
    fn find_portable_root_none_for_empty_or_multiple_dirs() {
        let root = TempDir::new("update-root-multi");
        assert!(find_portable_root(root.path()).is_none());

        fs::create_dir_all(root.join("a")).expect("a");
        fs::create_dir_all(root.join("b")).expect("b");
        assert!(find_portable_root(root.path()).is_none());

        // 存在しないフォルダも `None`
        assert!(find_portable_root(&root.join("missing")).is_none());
    }

    /// MSI は展開せず、ダウンロードしたファイルをそのまま返すこと
    #[test]
    fn open_verified_msi_returns_archive_path() {
        let path = PathBuf::from("unused.msi");
        let work = PathBuf::from("unused-work");

        // 拡張子の大小文字は問わない
        for name in ["lokutrans-1.2.1-x86_64.msi", "lokutrans-1.2.1-x86_64.MSI"] {
            let package = open_verified_asset(&sample_update(name), &path, &work);
            assert_eq!(
                package,
                Ok(PreparedPackage::Msi { path: path.clone() }),
                "{name}"
            );
        }
    }

    /// パス区切りや `..` を含むアセット名・タグ・バージョンはダウンロード前に拒否すること
    #[test]
    fn prepare_update_rejects_unsafe_names_before_any_download() {
        let mut cases = vec![
            sample_update("..\\evil-x86_64.msi"),
            sample_update("../evil-x86_64.msi"),
            sample_update("C:\\evil-x86_64.msi"),
            sample_update("evil-x86_64.msi?x=1"),
        ];
        let mut bad_tag = sample_update("lokutrans-1.2.1-x86_64.msi");
        bad_tag.tag = "v1.2.1/../../x".to_owned();
        cases.push(bad_tag);
        let mut bad_version = sample_update("lokutrans-1.2.1-x86_64.msi");
        bad_version.latest_version = "..\\..\\x".to_owned();
        cases.push(bad_version);

        for update in cases {
            // 到達不能なポートを指す。検証が先に働けば通信は起きない
            let result = prepare_update_at(&update, "http://127.0.0.1:1", &["unused"], &mut |_| {});
            let message = result.expect_err("unsafe name").to_string();
            assert!(
                message.contains("不正") || message.contains("解釈できません"),
                "{update:?} / {message}"
            );
        }
    }

    /// 非 MSI・非ポータブル ZIP は未対応アセットとして失敗すること
    #[test]
    fn open_verified_asset_rejects_unsupported_name() {
        let update = sample_update("lokutrans-1.2.1.zip");
        let dummy = PathBuf::from("unused.zip");
        let work = PathBuf::from("unused-work");

        assert_eq!(
            open_verified_asset(&update, &dummy, &work),
            Err(UpdateError::UnsupportedAsset {
                name: "lokutrans-1.2.1.zip".to_owned(),
            })
        );
    }

    /// ポータブル ZIP を展開し、配布物のルートを返すこと
    #[test]
    fn open_verified_portable_extracts_payload() {
        let root = TempDir::new("update-apply-portable");
        let zip_path = root.join("lokutrans-1.2.1-portable.zip");
        write_zip(&zip_path, &[("lokutrans/PORTABLE.txt", b"portable")]);

        let update = sample_update("lokutrans-1.2.1-portable.zip");
        let package = open_verified_asset(&update, &zip_path, root.path());
        // 単一フォルダの ZIP はその中身を差し替え元とする
        let expected = root.join("extracted").join("lokutrans");
        assert_eq!(
            package,
            Ok(PreparedPackage::Portable {
                source_dir: expected.clone()
            })
        );
        assert_eq!(
            fs::read_to_string(expected.join("PORTABLE.txt")).expect("read"),
            "portable"
        );
    }

    /// 前回の展開結果を消してから展開し直すこと
    #[test]
    fn open_verified_portable_replaces_stale_extract_dir() {
        let root = TempDir::new("update-apply-stale");
        let stale = root.join("extracted").join("old");
        fs::create_dir_all(&stale).expect("stale");
        fs::write(stale.join("old.txt"), b"old").expect("old file");
        let zip_path = root.join("lokutrans-1.2.1-portable.zip");
        write_zip(&zip_path, &[("new.txt", b"new")]);

        let update = sample_update("lokutrans-1.2.1-portable.zip");
        let package = open_verified_asset(&update, &zip_path, root.path());
        // 直下にファイルがあるので展開先そのものを返す
        assert_eq!(
            package,
            Ok(PreparedPackage::Portable {
                source_dir: root.join("extracted")
            })
        );
        assert!(!stale.exists());
        assert!(root.join("extracted").join("new.txt").is_file());
    }

    /// 壊れたポータブル ZIP はエラーにすること
    #[test]
    fn open_verified_portable_reports_invalid_zip() {
        let root = TempDir::new("update-apply-invalid");
        let zip_path = root.join("lokutrans-1.2.1-portable.zip");
        fs::write(&zip_path, b"broken").expect("write");

        let update = sample_update("lokutrans-1.2.1-portable.zip");
        assert_eq!(
            open_verified_asset(&update, &zip_path, root.path()),
            Err(UpdateError::ZipInvalid)
        );
    }

    /// 古い更新作業フォルダとファイルを消し、新しいものは残すこと
    #[test]
    fn sweep_work_dirs_removes_only_stale_entries() {
        let root = TempDir::new("update-sweep");
        let version = root.join("9.9.9");
        fs::create_dir_all(version.join("extracted")).expect("dirs");
        fs::write(version.join("lokutrans-9.9.9.msi"), b"x").expect("msi");
        fs::write(root.join("stray.zip"), b"x").expect("stray");

        // 新しいものは期限内なので残る
        sweep_stale_work_dirs(root.path(), Duration::from_hours(24));
        assert!(version.join("lokutrans-9.9.9.msi").is_file());
        assert!(root.join("stray.zip").is_file());

        // 期限を過ぎたものは中身ごと消える
        sweep_stale_work_dirs(root.path(), Duration::ZERO);
        assert!(!version.exists());
        assert!(!root.join("stray.zip").exists());
        assert!(root.path().is_dir());
    }

    /// 更新作業フォルダが無くても何もしないこと
    #[test]
    fn sweep_work_dirs_ignores_missing_root() {
        let root = TempDir::new("update-sweep-missing");
        sweep_stale_work_dirs(&root.join("absent"), Duration::ZERO);
        assert!(root.path().is_dir());
    }

    /// 更新先のバージョンの作業フォルダを中身ごと消すこと
    #[test]
    fn remove_work_dir_deletes_version_dir() {
        let version = format!("0.0.0-remove-{}", std::process::id());
        let dir = work_dir_path(&version);
        fs::create_dir_all(dir.join("extracted")).expect("dir");

        remove_work_dir(&version);
        assert!(!dir.exists());
        // 無いものを消しても失敗しない
        remove_work_dir(&version);
    }
}
