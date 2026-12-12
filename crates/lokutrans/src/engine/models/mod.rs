//! `CTranslate2` 形式の翻訳モデル取得
//!
//! 系統 (`ModelFamily`) と方向ごとに、Hugging Face の git コミット SHA と推論用ファイルの SHA-256 をソースに固定する
//! 固定版と食い違う配置は取り直し、利用者が自前で用意した手元配置は上書きしない
//! 実際の配置・取得・差し替えは `install` に置く

mod disk;
mod hub;
mod install;
mod manifest;
mod spec;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::detect::TranslationDirection;
use crate::error::Error;
use crate::paths;
use install::{adopt_installed_model_if_needed, download_into, recover_interrupted_swap};
use manifest::{read_manifest, write_manifest};
use spec::{model_bin_size_matches, pinned_sidecars_match};
// ======================================================================
// 再エクスポート
// ======================================================================

pub use spec::{
    EN_JA_REPO, HY_MT3_REPO, JA_EN_REPO, ModelFamily, QUICKMT_EN_JA_REPO, QUICKMT_JA_EN_REPO, spec,
};
#[cfg(test)]
pub(crate) use spec::{EN_JA_REVISION, JA_EN_REVISION};
pub(crate) use spec::{ModelSpec, TokenizerSpec, has_required_files};

pub(crate) use hub::HubFileProgress;

use spec::spec as model_spec;

// ======================================================================
// 型
// ======================================================================

/// ローカル配置の扱い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalModelStatus {
    /// 固定版として使える (マニフェスト一致、またはハッシュ一致で昇格する)
    Pinned { record_manifest: bool },
    /// 自前で変換したモデルなど、固定版以外の手元配置
    UserProvided,
    /// 不足・破損・古い固定版なので取り直す
    NeedsFetch,
}

// ======================================================================
// モデルの保存先
// ======================================================================

/// アプリデータ配下のモデル用ルートを返す
///
/// ポータブル時は `{exe}/data/models`、それ以外は `%LOCALAPPDATA%\lokutrans\models`
///
/// # Returns
/// * `PathBuf` - モデルキャッシュのルート
#[must_use]
pub(crate) fn models_root() -> PathBuf {
    paths::models_root()
}

/// モデルのルートから見た、系統と方向ごとの配置先を返す
///
/// `FuguMT` は系統を分ける前からの配置 (`en-ja` / `ja-en`) をそのまま使い、ほかの系統は系統名の下に置く
/// 両方向で同じモデルを使う系統 (Hy-MT3) は方向で分けない
fn model_dir_name(family: ModelFamily, direction: TranslationDirection) -> PathBuf {
    // FuguMT・quickmt は英日・日英だけを訳す。ほかの組は英日の配置を返す (推論ワーカーが訳す前に断る)
    let direction_dir = match direction {
        TranslationDirection::JaEn => "ja-en",
        TranslationDirection::EnJa | TranslationDirection::Other(_) => "en-ja",
    };
    match family {
        ModelFamily::FuguMt => PathBuf::from(direction_dir),
        ModelFamily::QuickMt => Path::new("quickmt").join(direction_dir),
        ModelFamily::HyMt3 => PathBuf::from("hy-mt3"),
    }
}

/// 系統と方向ごとのローカルキャッシュディレクトリを返す
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
///
/// # Returns
/// * `PathBuf` - `FuguMT` なら `models/{en-ja,ja-en}` のパス
#[must_use]
pub fn local_model_dir(family: ModelFamily, direction: TranslationDirection) -> PathBuf {
    models_root().join(model_dir_name(family, direction))
}

/// Hugging Face 上の変換済みモデル ID を返す
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
///
/// # Returns
/// * `&'static str` - Hugging Face リポジトリ ID
#[must_use]
#[cfg(test)]
pub(crate) fn huggingface_repo(
    family: ModelFamily,
    direction: TranslationDirection,
) -> &'static str {
    model_spec(family, direction).repo
}

/// 系統と方向ごとの固定 git コミット SHA を返す
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
///
/// # Returns
/// * `&'static str` - 40 桁のコミット SHA
#[must_use]
pub fn huggingface_revision(family: ModelFamily, direction: TranslationDirection) -> &'static str {
    model_spec(family, direction).revision
}

// ======================================================================
// モデルの取得
// ======================================================================

/// 進捗コールバック付きでモデルディレクトリを確保する
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
/// * `force` - `true` なら手元配置も含めて取り直す
/// * `on_progress` - Hugging Face 取得中のバイト進捗
/// * `cancel` - 取り消し印。立てると部分ファイルを残して中断する
///
/// # Returns
/// * `Result<PathBuf, Error>` - 読み込み可能なモデルディレクトリ
///
/// # Errors
/// ローカルに使えず、ダウンロードにも失敗した場合。取り消し時は `FetchCancelled`
pub(crate) fn ensure_model_with_progress(
    family: ModelFamily,
    direction: TranslationDirection,
    force: bool,
    on_progress: &mut dyn FnMut(HubFileProgress),
    cancel: &AtomicBool,
) -> Result<PathBuf, Error> {
    ensure_model_inner(family, direction, force, on_progress, cancel)
}

/// Hugging Face からの取得が必要か
///
/// ポータブルでインストール版からコピーできる場合は `false`
/// 中断された差し替えの退避が残っていれば、判定前に元へ戻す
///
/// # Arguments
/// * `family` - モデルの系統
/// * `direction` - 英日または日英
///
/// # Returns
/// * `bool` - ネット取得が必要なら `true`
#[must_use]
pub fn needs_hub_fetch(family: ModelFamily, direction: TranslationDirection) -> bool {
    let spec = model_spec(family, direction);
    let local = local_model_dir(family, direction);
    // 中断された差し替えを先に戻し、退避から復旧できるものを取得扱いにしない
    recover_interrupted_swap(&local);
    if evaluate_local(&local, &spec) != LocalModelStatus::NeedsFetch {
        return false;
    }
    if !paths::is_portable_mode() {
        return true;
    }
    let src = paths::installed_models_root().join(model_dir_name(family, direction));
    evaluate_local(&src, &spec) == LocalModelStatus::NeedsFetch
}

// ======================================================================
// 内部関数
// ======================================================================

fn ensure_model_inner(
    family: ModelFamily,
    direction: TranslationDirection,
    force: bool,
    on_progress: &mut dyn FnMut(HubFileProgress),
    cancel: &AtomicBool,
) -> Result<PathBuf, Error> {
    let spec = model_spec(family, direction);
    let local = local_model_dir(family, direction);
    recover_interrupted_swap(&local);

    if !force {
        if let Some(path) = finish_if_ready(&local, &spec)? {
            return Ok(path);
        }
        adopt_installed_model_if_needed(family, direction, &local);
        if let Some(path) = finish_if_ready(&local, &spec)? {
            return Ok(path);
        }
    }

    log::info!(
        "Hugging Face からモデルを取得します: {}@{} -> {}",
        spec.repo,
        spec.revision,
        local.display()
    );
    match download_into(&spec, &local, on_progress, cancel) {
        Ok(()) => Ok(local),
        Err(error) if error.is_cancelled() || error.is_disk_blocked() => Err(error),
        Err(error) => {
            log::error!(
                "{}@{} の取得に失敗しました: {error}",
                spec.repo,
                spec.revision
            );
            Err(error)
        }
    }
}

fn finish_if_ready(local: &Path, spec: &ModelSpec) -> Result<Option<PathBuf>, Error> {
    match evaluate_local(local, spec) {
        LocalModelStatus::Pinned { record_manifest } => {
            if record_manifest {
                write_manifest(local, spec)?;
                log::info!(
                    "既存の {} を固定版として記録しました: {}",
                    spec.model_bin.name,
                    local.display()
                );
            }
            log::info!("ローカルモデルを使います: {}", local.display());
            Ok(Some(local.to_path_buf()))
        }
        LocalModelStatus::UserProvided => {
            log::info!(
                "手元配置のモデルを使います (固定版の自動更新対象外): {}",
                local.display()
            );
            Ok(Some(local.to_path_buf()))
        }
        LocalModelStatus::NeedsFetch => Ok(None),
    }
}

fn evaluate_local(dir: &Path, spec: &ModelSpec) -> LocalModelStatus {
    if !has_required_files(dir, spec) {
        return LocalModelStatus::NeedsFetch;
    }

    match read_manifest(dir) {
        Ok(Some(manifest))
            if manifest.matches_spec(spec)
                && model_bin_size_matches(dir, spec)
                && pinned_sidecars_match(dir, spec) =>
        {
            LocalModelStatus::Pinned {
                record_manifest: false,
            }
        }
        Ok(Some(_)) => LocalModelStatus::NeedsFetch,
        Ok(None) => unmarked_local_status(dir, spec),
        Err(error) => {
            log::warn!("モデルマニフェストを読めません: {}: {error}", dir.display());
            LocalModelStatus::NeedsFetch
        }
    }
}

/// マニフェストが無い配置を、固定版の昇格か手元配置かに分ける
///
/// `model.bin` のサイズがピンと違い、必要ファイルがあれば手元配置とみなす
/// サイズが一致するときだけ SHA-256 を見て、一致すれば固定版へ昇格する
fn unmarked_local_status(dir: &Path, spec: &ModelSpec) -> LocalModelStatus {
    if !model_bin_size_matches(dir, spec) {
        return LocalModelStatus::UserProvided;
    }
    match spec::model_bin_sha256_matches(dir, spec) {
        Ok(true) if pinned_sidecars_match(dir, spec) => LocalModelStatus::Pinned {
            record_manifest: true,
        },
        Ok(true) => LocalModelStatus::NeedsFetch,
        Ok(false) => LocalModelStatus::UserProvided,
        Err(error) => {
            log::warn!(
                "{} の SHA-256 を確認できません: {}: {error}",
                spec.model_bin.name,
                dir.display()
            );
            LocalModelStatus::NeedsFetch
        }
    }
}

#[cfg(test)]
mod tests;
