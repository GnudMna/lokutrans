//! モデルの配置と取得の実処理
//!
//! インストール済みの配置の取り込み・Hugging Face からの取得・検証後の差し替え・中断した差し替えの復旧を行う

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::disk::{ensure_space, fetch_space_needed};
use super::hub::{HubFileProgress, download_snapshot, remaining_download_bytes};
use super::manifest::write_manifest;
use super::spec::verify_pinned_files;
use super::{
    LocalModelStatus, ModelFamily, ModelSpec, evaluate_local, has_required_files, model_dir_name,
    model_spec, models_root,
};
use crate::detect::TranslationDirection;
use crate::error::{Error, ModelError};
use crate::paths;

// ======================================================================
// 既存モデルの取り込み
// ======================================================================

pub(super) fn adopt_installed_model_if_needed(
    family: ModelFamily,
    direction: TranslationDirection,
    dest: &Path,
) {
    if !paths::is_portable_mode() {
        return;
    }
    let src = paths::installed_models_root().join(model_dir_name(family, direction));
    match copy_model_dir_if_needed(&src, dest, &model_spec(family, direction)) {
        Ok(true) => {
            log::info!(
                "モデルをポータブルの data へコピーしました: {} -> {}",
                src.display(),
                dest.display()
            );
        }
        Ok(false) => {}
        Err(error) => {
            log::warn!("モデルのポータブル移行に失敗しました: {error}");
        }
    }
}

/// 宛先に使えるモデルが無く、元が使えるならディレクトリをコピーする
///
/// 一時ディレクトリへコピーして検証してから差し替える
/// コピー中に落ちても半端な `model.bin` が宛先に残らず、手元配置と誤判定されない
///
/// # Arguments
/// * `src` - コピー元のモデルディレクトリ
/// * `dest` - コピー先
/// * `spec` - 宛先が固定版かどうかを見るためのピン
///
/// # Returns
/// * `io::Result<bool>` - コピーしたら `true`
///
/// # Errors
/// ディレクトリコピーまたは差し替えに失敗した場合
pub(super) fn copy_model_dir_if_needed(
    src: &Path,
    dest: &Path,
    spec: &ModelSpec,
) -> io::Result<bool> {
    let dest_needs_fetch = evaluate_local(dest, spec) == LocalModelStatus::NeedsFetch;
    if !dest_needs_fetch {
        return Ok(false);
    }
    let src_usable = evaluate_local(src, spec) != LocalModelStatus::NeedsFetch;
    if !src_usable || src == dest {
        return Ok(false);
    }

    let tmp = staging_dir(dest);
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    if let Err(error) = copy_dir(src, &tmp) {
        crate::persist::remove_dir_best_effort(&tmp);
        return Err(error);
    }
    if evaluate_local(&tmp, spec) == LocalModelStatus::NeedsFetch {
        crate::persist::remove_dir_best_effort(&tmp);
        return Ok(false);
    }

    if let Err(error) = swap_into_place(&tmp, dest) {
        crate::persist::remove_dir_best_effort(&tmp);
        return Err(error);
    }
    Ok(true)
}

// ======================================================================
// ダウンロードと差し替え
// ======================================================================

/// 配置先と同じ親ディレクトリに置く一時ディレクトリのパスを返す
pub(super) fn staging_dir(dest: &Path) -> PathBuf {
    let tmp_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| ".model-tmp".to_owned(), |name| format!(".{name}-tmp"));
    dest.with_file_name(tmp_name)
}

pub(super) fn download_into(
    spec: &ModelSpec,
    dest: &Path,
    on_progress: &mut dyn FnMut(HubFileProgress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let staging = models_root()
        .join(".hf-cache")
        .join(spec.repo.replace('/', "--"));
    let snapshot = staging.join("snapshot");
    fs::create_dir_all(&snapshot)?;

    remove_leftover_staging(dest);

    let remaining = remaining_download_bytes(spec, &snapshot);
    let needed = fetch_space_needed(remaining);
    ensure_space(&models_root(), needed)?;

    let result = download_snapshot(spec, &snapshot, on_progress, cancel)
        .and_then(|()| install_snapshot(&snapshot, dest, spec));
    if result.is_ok() {
        crate::persist::remove_dir_best_effort(&staging);
    }
    result
}

/// 中断で残った配置用の一時ディレクトリを消す
///
/// コピーで配置していた版の残りが容量を占めるため、空きを測る前に呼ぶ
pub(super) fn remove_leftover_staging(dest: &Path) {
    let leftover = staging_dir(dest);
    if leftover.exists() {
        crate::persist::remove_dir_best_effort(&leftover);
    }
}

/// 取得したスナップショットを検証し、改名で配置する
///
/// 重みをコピーしないので、空き容量は取得する分だけで足りる
/// 失敗した場合はスナップショットを残し、次回は取り直さずに配置し直せる
pub(super) fn install_snapshot(src: &Path, dest: &Path, spec: &ModelSpec) -> Result<(), Error> {
    if !has_required_files(src, spec) {
        return Err(ModelError::MissingInferenceFiles {
            path: src.to_path_buf(),
        }
        .into());
    }
    verify_pinned_files(src, spec)?;
    sync_pinned_files(src, spec)?;
    write_manifest(src, spec)?;
    move_into_place(src, dest, fetch_space_needed(spec.pinned_total_size()))
}

/// 固定ファイルの中身をディスクへ書き切る
///
/// 電源断の後に中身が欠けたまま、後で書くマニフェストだけが残らないよう永続化する
fn sync_pinned_files(dir: &Path, spec: &ModelSpec) -> io::Result<()> {
    for file in spec.pinned_files() {
        // Windows の `sync_all` は書き込み権限のあるハンドルが要る
        fs::OpenOptions::new()
            .write(true)
            .open(dir.join(file.name))?
            .sync_all()?;
    }
    Ok(())
}

/// `src` を改名して `dest` へ差し替える
///
/// ジャンクションなどで別のボリュームになり改名できない場合だけ、コピーしてから差し替える
fn move_into_place(src: &Path, dest: &Path, copy_space_needed: u64) -> Result<(), Error> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    match swap_into_place(src, dest) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            copy_into_place(src, dest, copy_space_needed)
        }
        result => Ok(result?),
    }
}

/// `src` を配置先の一時ディレクトリへコピーしてから `dest` へ差し替える
///
/// # Arguments
/// * `src` - コピー元 (残す)
/// * `dest` - 配置先
/// * `needed` - 配置先のボリュームに必要な空きバイト
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 配置先の空きが足りない、またはコピーか差し替えに失敗した場合
pub(super) fn copy_into_place(src: &Path, dest: &Path, needed: u64) -> Result<(), Error> {
    if let Some(parent) = dest.parent() {
        ensure_space(parent, needed)?;
    }
    let tmp = staging_dir(dest);
    let result = copy_dir(src, &tmp).and_then(|()| swap_into_place(&tmp, dest));
    if result.is_err() {
        crate::persist::remove_dir_best_effort(&tmp);
    }
    Ok(result?)
}

pub(super) fn copy_dir(src: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        // `Path::is_dir` はリンクをたどるため `DirEntry::file_type` で判定し、リンクは拒否する
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("シンボリックリンクはコピーできません: {}", from.display()),
            ));
        }
        if file_type.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            // `fs::copy` は読み取り専用属性も写し、直後の書き込みオープンが失敗するため自前でコピーする
            let mut reader = fs::File::open(&from)?;
            let mut writer = fs::File::create(&to)?;
            io::copy(&mut reader, &mut writer)?;
            // 電源断の後に中身が欠けたまま、後で書くマニフェストだけが残らないよう永続化する
            writer.sync_all()?;
        }
    }
    Ok(())
}

/// 差し替え中に退避する旧版ディレクトリのパスを返す
pub(super) fn backup_dir(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| ".model-old".to_owned(), |name| format!(".{name}-old"));
    dest.with_file_name(name)
}

/// 差し替えの途中で落ちた配置を戻す
///
/// 宛先が無く旧版の退避だけが残っていれば元へ戻し、宛先があれば退避を消す
pub(super) fn recover_interrupted_swap(dest: &Path) {
    let old = backup_dir(dest);
    if !old.exists() {
        return;
    }
    if dest.exists() {
        crate::persist::remove_dir_best_effort(&old);
    } else if let Err(error) = crate::persist::rename_dir(&old, dest) {
        log::warn!("モデルの退避を戻せません: {}: {error}", old.display());
    }
}

/// 検証済みの `tmp` を `dest` へ差し替える
///
/// 旧版は削除せず先に退避してから `tmp` を移し、成功後に退避を消す
/// 途中で失敗しても旧版へ戻すので、モデルの無い時間が生じない
pub(super) fn swap_into_place(tmp: &Path, dest: &Path) -> io::Result<()> {
    recover_interrupted_swap(dest);
    let old = backup_dir(dest);
    let had_dest = dest.exists();
    if had_dest {
        crate::persist::rename_dir(dest, &old)?;
    }
    if let Err(error) = crate::persist::rename_dir(tmp, dest) {
        if had_dest && let Err(rollback) = crate::persist::rename_dir(&old, dest) {
            log::warn!(
                "モデルの差し替え失敗後に旧版を戻せません: {}: {rollback}",
                old.display()
            );
        }
        return Err(error);
    }
    if had_dest {
        crate::persist::remove_dir_best_effort(&old);
    }
    Ok(())
}
