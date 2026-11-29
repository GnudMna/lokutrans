//! `CTranslate2` 形式の翻訳モデル取得
//!
//! 系統 (`ModelFamily`) と方向ごとに、Hugging Face の git コミット SHA と推論用ファイルの SHA-256 をソースに固定する
//! 固定版と食い違う配置は取り直し、変換スクリプトによる手元配置は上書きしない

mod disk;
mod hub;
mod manifest;
mod spec;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::detect::TranslationDirection;
use crate::error::{Error, ModelError};
use crate::paths;
use disk::{ensure_space, fetch_space_needed};
use hub::{download_snapshot, remaining_download_bytes};
use manifest::{read_manifest, write_manifest};
use spec::{model_bin_size_matches, pinned_sidecars_match, verify_pinned_files};

pub use spec::{
    EN_JA_REPO, HY_MT3_REPO, JA_EN_REPO, ModelFamily, QUICKMT_EN_JA_REPO, QUICKMT_JA_EN_REPO, spec,
};
#[cfg(test)]
pub(crate) use spec::{EN_JA_REVISION, JA_EN_REVISION};
pub(crate) use spec::{ModelSpec, TokenizerSpec, has_required_files};

pub(crate) use hub::HubFileProgress;

use spec::spec as model_spec;

/// ローカル配置の扱い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalModelStatus {
    /// 固定版として使える (マニフェスト一致、またはハッシュ一致で昇格する)
    Pinned { record_manifest: bool },
    /// 変換スクリプトなど、固定版以外の手元配置
    UserProvided,
    /// 不足・破損・古い固定版なので取り直す
    NeedsFetch,
}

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
/// `model.bin` のサイズがピンと違い、必要ファイルがあれば変換スクリプトとみなす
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

fn adopt_installed_model_if_needed(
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
fn copy_model_dir_if_needed(src: &Path, dest: &Path, spec: &ModelSpec) -> io::Result<bool> {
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
        let _ = fs::remove_dir_all(&tmp);
        return Err(error);
    }
    if evaluate_local(&tmp, spec) == LocalModelStatus::NeedsFetch {
        let _ = fs::remove_dir_all(&tmp);
        return Ok(false);
    }

    if let Err(error) = swap_into_place(&tmp, dest) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(error);
    }
    Ok(true)
}

/// 配置先と同じ親ディレクトリに置く一時ディレクトリのパスを返す
fn staging_dir(dest: &Path) -> PathBuf {
    let tmp_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| ".model-tmp".to_owned(), |name| format!(".{name}-tmp"));
    dest.with_file_name(tmp_name)
}

fn download_into(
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

    let remaining = remaining_download_bytes(spec, &snapshot);
    let needed = fetch_space_needed(remaining, spec);
    ensure_space(&models_root(), needed)?;

    let result = download_snapshot(spec, &snapshot, on_progress, cancel)
        .and_then(|()| install_snapshot(&snapshot, dest, spec));
    if result.is_ok() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn install_snapshot(src: &Path, dest: &Path, spec: &ModelSpec) -> Result<(), Error> {
    let tmp = staging_dir(dest);
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }

    copy_dir(src, &tmp)?;
    if !has_required_files(&tmp, spec) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(ModelError::MissingInferenceFiles {
            path: src.to_path_buf(),
        }
        .into());
    }
    if let Err(error) = verify_pinned_files(&tmp, spec) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(error);
    }
    write_manifest(&tmp, spec)?;

    if let Err(error) = swap_into_place(&tmp, dest) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(error.into());
    }
    Ok(())
}

fn copy_dir(src: &Path, dest: &Path) -> io::Result<()> {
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
fn backup_dir(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| ".model-old".to_owned(), |name| format!(".{name}-old"));
    dest.with_file_name(name)
}

/// 差し替えの途中で落ちた配置を戻す
///
/// 宛先が無く旧版の退避だけが残っていれば元へ戻し、宛先があれば退避を消す
fn recover_interrupted_swap(dest: &Path) {
    let old = backup_dir(dest);
    if !old.exists() {
        return;
    }
    if dest.exists() {
        let _ = fs::remove_dir_all(&old);
    } else if let Err(error) = fs::rename(&old, dest) {
        log::warn!("モデルの退避を戻せません: {}: {error}", old.display());
    }
}

/// 検証済みの `tmp` を `dest` へ差し替える
///
/// 旧版は削除せず先に退避してから `tmp` を移し、成功後に退避を消す
/// 途中で失敗しても旧版へ戻すので、モデルの無い時間が生じない
fn swap_into_place(tmp: &Path, dest: &Path) -> io::Result<()> {
    recover_interrupted_swap(dest);
    let old = backup_dir(dest);
    let had_dest = dest.exists();
    if had_dest {
        fs::rename(dest, &old)?;
    }
    if let Err(error) = fs::rename(tmp, dest) {
        if had_dest {
            let _ = fs::rename(&old, dest);
        }
        return Err(error);
    }
    if had_dest {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use manifest::MANIFEST_FILE;
    use spec::{CONFIG_JSON_FILE, MODEL_BIN_FILE, PinnedFile, SOURCE_SPM_FILE, TARGET_SPM_FILE};

    const FAKE_SPEC: ModelSpec = ModelSpec {
        repo: "owner/name",
        revision: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        model_bin: PinnedFile {
            name: MODEL_BIN_FILE,
            sha256: "9a129038d9a00aed0cf6a7ea059ca50a813449061ab87848cf1a13eafdf33b2c",
            size: 7,
        },
        sidecars: &FAKE_SIDECARS,
        tokenizer: TokenizerSpec::Auto,
    };

    const FAKE_SIDECARS: [PinnedFile; 4] = [
        PinnedFile {
            name: CONFIG_JSON_FILE,
            sha256: "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
            size: 2,
        },
        PinnedFile {
            name: SOURCE_SPM_FILE,
            sha256: "043a718774c572bd8a25adbeb1bfcd5c0256ae11cecf9f9c3f925d0e52beaf89",
            size: 1,
        },
        PinnedFile {
            name: TARGET_SPM_FILE,
            sha256: "e3b98a4da31a127d4bde6e43033f66ba274cab0eb7eb1c70ec41402bf6273dd8",
            size: 1,
        },
        PinnedFile {
            name: spec::SHARED_VOCABULARY_FILE,
            sha256: "273e2549599ddf859b4c24385dfb4dcc23e8e66994c2c176b90c602f77a795c0",
            size: 5,
        },
    ];

    fn write_required(dir: &Path, weights: &[u8]) {
        fs::create_dir_all(dir).expect("mkdir");
        fs::write(dir.join(MODEL_BIN_FILE), weights).expect("model");
        fs::write(dir.join(CONFIG_JSON_FILE), b"{}").expect("config");
        fs::write(dir.join(SOURCE_SPM_FILE), b"s").expect("src spm");
        fs::write(dir.join(TARGET_SPM_FILE), b"t").expect("tgt spm");
        fs::write(dir.join(spec::SHARED_VOCABULARY_FILE), b"vocab").expect("vocab");
    }

    /// `FuguMT` の配置先が `models/{en-ja,ja-en}` であること
    #[test]
    fn local_dirs_use_documented_names() {
        let en_ja = local_model_dir(ModelFamily::FuguMt, TranslationDirection::EnJa);
        let ja_en = local_model_dir(ModelFamily::FuguMt, TranslationDirection::JaEn);
        assert_eq!(
            en_ja.file_name().and_then(|name| name.to_str()),
            Some("en-ja")
        );
        assert_eq!(
            ja_en.file_name().and_then(|name| name.to_str()),
            Some("ja-en")
        );
        assert_eq!(en_ja.parent(), ja_en.parent());
        assert_eq!(
            en_ja
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str()),
            Some("models")
        );
        assert_eq!(
            huggingface_repo(ModelFamily::FuguMt, TranslationDirection::EnJa),
            EN_JA_REPO
        );
        assert_eq!(
            huggingface_revision(ModelFamily::FuguMt, TranslationDirection::EnJa),
            EN_JA_REVISION
        );
        assert_eq!(
            huggingface_revision(ModelFamily::FuguMt, TranslationDirection::JaEn),
            JA_EN_REVISION
        );
    }

    /// `quickmt` の配置先が `models/quickmt/{en-ja,ja-en}` で、`FuguMT` と重ならないこと
    #[test]
    fn quickmt_dirs_nest_under_family_name() {
        for direction in [TranslationDirection::EnJa, TranslationDirection::JaEn] {
            let fugumt = local_model_dir(ModelFamily::FuguMt, direction);
            let quickmt = local_model_dir(ModelFamily::QuickMt, direction);
            assert_eq!(quickmt.file_name(), fugumt.file_name());
            assert_eq!(
                quickmt.parent(),
                Some(models_root().join("quickmt").as_path())
            );
            assert!(!fugumt.starts_with(models_root().join("quickmt")));
        }
        assert_eq!(
            huggingface_repo(ModelFamily::QuickMt, TranslationDirection::JaEn),
            QUICKMT_JA_EN_REPO
        );
    }

    /// スナップショットを配置しマニフェスト付きの固定版にすること
    #[test]
    fn install_snapshot_writes_manifest_for_pinned_files() {
        let root_guard = TempDir::new("install-snapshot");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        write_required(&src, b"weights");

        install_snapshot(&src, &dest, &FAKE_SPEC).expect("install");

        assert!(has_required_files(&dest, &FAKE_SPEC));
        assert_eq!(
            evaluate_local(&dest, &FAKE_SPEC),
            LocalModelStatus::Pinned {
                record_manifest: false
            }
        );
        assert!(!dest.with_file_name(".en-ja-tmp").exists());
    }

    /// 差し替えが旧版を置き換え、退避を残さないこと
    #[test]
    fn swap_into_place_replaces_and_removes_backup() {
        let root_guard = TempDir::new("swap-replace");
        let root = root_guard.path();
        let (tmp, dest) = (root.join("tmp"), root.join("dest"));
        fs::create_dir_all(&tmp).expect("mkdir");
        fs::create_dir_all(&dest).expect("mkdir");
        fs::write(tmp.join("f"), "new").expect("write");
        fs::write(dest.join("f"), "old").expect("write");

        swap_into_place(&tmp, &dest).expect("swap");

        assert_eq!(fs::read_to_string(dest.join("f")).expect("read"), "new");
        assert!(!tmp.exists());
        assert!(!backup_dir(&dest).exists());
    }

    /// 差し替えの途中で落ちて宛先が無い場合は退避から戻すこと
    #[test]
    fn recover_interrupted_swap_restores_backup() {
        let root_guard = TempDir::new("swap-recover");
        let dest = root_guard.path().join("dest");
        let old = backup_dir(&dest);
        fs::create_dir_all(&old).expect("mkdir");
        fs::write(old.join("f"), "old").expect("write");

        recover_interrupted_swap(&dest);

        assert_eq!(fs::read_to_string(dest.join("f")).expect("read"), "old");
        assert!(!old.exists());
    }

    /// シンボリックリンクを含む入力はコピーせず拒否すること
    #[test]
    fn copy_dir_rejects_symlink() {
        let root_guard = TempDir::new("copy-dir-symlink");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        fs::create_dir_all(&src).expect("mkdir");
        // 自身を指すジャンクション (たどるとループする。作成に管理者権限が要らない)
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(src.join("loop"))
            .arg(&src)
            .output()
            .expect("mklink");
        assert!(status.status.success(), "mklink が失敗した");

        let error = copy_dir(&src, &root.join("dest")).expect_err("reject");

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    /// 読み取り専用属性のファイルもコピーできること
    ///
    /// コピー先は通常の属性になる
    #[test]
    fn copy_dir_copies_read_only_file() {
        let root_guard = TempDir::new("copy-dir-read-only");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        fs::create_dir_all(&src).expect("mkdir");
        let file = src.join("model.bin");
        fs::write(&file, "data").expect("write");
        let mut permissions = fs::metadata(&file).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).expect("set readonly");
        let dest = root.join("dest");

        let result = copy_dir(&src, &dest);

        // TempDir の後始末が失敗しないよう属性を戻す
        result.expect("copy");
        let writable = fs::metadata(dest.join("model.bin"))
            .expect("metadata")
            .permissions();
        fs::set_permissions(&file, writable).expect("clear readonly");
        assert_eq!(
            fs::read_to_string(dest.join("model.bin")).expect("read"),
            "data"
        );
        assert!(
            !fs::metadata(dest.join("model.bin"))
                .expect("metadata")
                .permissions()
                .readonly()
        );
    }

    /// `model.bin` が無いスナップショットは配置しないこと
    #[test]
    fn install_snapshot_rejects_missing_model_bin() {
        let root_guard = TempDir::new("install-snapshot-invalid");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("write config");

        let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
        assert!(!dest.exists());
        assert!(error.to_string().contains("model.bin") || error.to_string().contains("不足"));
    }

    /// `SentencePiece` が無いスナップショットは配置しないこと
    #[test]
    fn install_snapshot_rejects_missing_tokenizer() {
        let root_guard = TempDir::new("install-no-tok");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        fs::create_dir_all(&src).expect("mkdir");
        fs::write(src.join(MODEL_BIN_FILE), b"weights").expect("model");
        fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");

        let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
        assert!(!dest.exists());
        assert!(error.to_string().contains("不足"));
    }

    /// 共有語彙が無いスナップショットは配置しないこと
    #[test]
    fn install_snapshot_rejects_missing_shared_vocabulary() {
        let root_guard = TempDir::new("install-no-vocab");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        fs::create_dir_all(&src).expect("mkdir");
        fs::write(src.join(MODEL_BIN_FILE), b"weights").expect("model");
        fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");
        fs::write(src.join(SOURCE_SPM_FILE), b"s").expect("src spm");
        fs::write(src.join(TARGET_SPM_FILE), b"t").expect("tgt spm");

        let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("should fail");
        assert!(!dest.exists());
        assert!(
            error.to_string().contains("shared_vocabulary") || error.to_string().contains("サイズ")
        );
    }

    /// SHA-256 が違う重みは配置しないこと
    #[test]
    fn install_snapshot_rejects_hash_mismatch() {
        let root_guard = TempDir::new("install-hash");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        write_required(&src, b"weightX");

        let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("hash");
        assert!(!dest.exists());
        assert!(error.to_string().contains("SHA-256"));
    }

    /// トークナイザの SHA-256 が違うスナップショットは配置しないこと
    #[test]
    fn install_snapshot_rejects_sidecar_hash_mismatch() {
        let root_guard = TempDir::new("install-sidecar-hash");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("en-ja");
        write_required(&src, b"weights");
        fs::write(src.join(SOURCE_SPM_FILE), b"x").expect("tamper spm");

        let error = install_snapshot(&src, &dest, &FAKE_SPEC).expect_err("sidecar");
        assert!(!dest.exists());
        assert!(error.to_string().contains("SHA-256") || error.to_string().contains("サイズ"));
    }

    /// マニフェスト一致でも sidecar が壊れていれば取り直し対象になること
    #[test]
    fn evaluate_local_fetches_when_sidecar_tampered() {
        let dir_guard = TempDir::new("eval-sidecar");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"weights");
        write_manifest(&dir, &FAKE_SPEC).expect("manifest");
        fs::write(dir.join(CONFIG_JSON_FILE), b"{x").expect("tamper config");
        assert_eq!(
            evaluate_local(&dir, &FAKE_SPEC),
            LocalModelStatus::NeedsFetch
        );
    }

    /// 有効なモデルを空の宛先へコピーすること
    #[test]
    fn copy_model_dir_if_needed_copies_valid_source() {
        let root_guard = TempDir::new("copy-model-ok");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src-en-ja");
        let dest = root.join("data").join("models").join("en-ja");
        write_required(&src, b"weights");
        write_manifest(&src, &FAKE_SPEC).expect("manifest");

        assert!(copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
        assert!(has_required_files(&dest, &FAKE_SPEC));
        assert_eq!(fs::read(dest.join(CONFIG_JSON_FILE)).expect("read"), b"{}");
        assert!(!staging_dir(&dest).exists());
    }

    /// 前回の中断で残った一時ディレクトリを捨ててコピーし直すこと
    ///
    /// 半端なファイルは一時ディレクトリにしか残らないため、宛先は手元配置と誤判定されない
    #[test]
    fn copy_model_dir_if_needed_discards_stale_staging() {
        let root_guard = TempDir::new("copy-model-stale");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("dest");
        write_required(&src, b"weights");
        write_manifest(&src, &FAKE_SPEC).expect("manifest");
        let staging = staging_dir(&dest);
        fs::create_dir_all(&staging).expect("staging");
        fs::write(staging.join(MODEL_BIN_FILE), b"half").expect("half model");

        assert!(copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
        assert_eq!(
            evaluate_local(&dest, &FAKE_SPEC),
            LocalModelStatus::Pinned {
                record_manifest: false
            }
        );
        assert!(!staging.exists());
    }

    /// 宛先が既に固定版ならコピーしないこと
    #[test]
    fn copy_model_dir_if_needed_skips_ready_dest() {
        let root_guard = TempDir::new("copy-model-skip");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("dest");
        write_required(&src, b"weights");
        write_manifest(&src, &FAKE_SPEC).expect("src manifest");
        write_required(&dest, b"weights");
        write_manifest(&dest, &FAKE_SPEC).expect("dest manifest");
        fs::write(dest.join("keep.txt"), b"old").expect("dest keep");

        assert!(!copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
        assert_eq!(fs::read(dest.join("keep.txt")).expect("read"), b"old");
    }

    /// 必要ファイルが無い元はコピーしないこと
    #[test]
    fn copy_model_dir_if_needed_skips_invalid_source() {
        let root_guard = TempDir::new("copy-model-invalid");
        let root = root_guard.path().to_path_buf();
        let src = root.join("src");
        let dest = root.join("dest");
        fs::create_dir_all(&src).expect("src");
        fs::write(src.join(CONFIG_JSON_FILE), b"{}").expect("config");

        assert!(!copy_model_dir_if_needed(&src, &dest, &FAKE_SPEC).expect("copy"));
        assert!(!dest.exists());
    }

    /// マニフェスト無しでハッシュ一致なら固定版へ昇格すること
    #[test]
    fn evaluate_local_promotes_matching_unmarked_cache() {
        let dir_guard = TempDir::new("eval-promote");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"weights");
        assert_eq!(
            evaluate_local(&dir, &FAKE_SPEC),
            LocalModelStatus::Pinned {
                record_manifest: true
            }
        );
    }

    /// 重みは一致しても sidecar が違うと取り直し対象になること
    #[test]
    fn evaluate_local_fetches_unmarked_when_sidecar_differs() {
        let dir_guard = TempDir::new("eval-unmarked-sidecar");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"weights");
        fs::write(dir.join(TARGET_SPM_FILE), b"x").expect("tamper tgt");
        assert_eq!(
            evaluate_local(&dir, &FAKE_SPEC),
            LocalModelStatus::NeedsFetch
        );
    }

    /// サイズが違う手元配置は取り直し対象にしないこと
    #[test]
    fn evaluate_local_keeps_user_converted_weights() {
        let dir_guard = TempDir::new("eval-user");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"converted-int8-weights");
        assert_eq!(
            evaluate_local(&dir, &FAKE_SPEC),
            LocalModelStatus::UserProvided
        );
    }

    /// 古い revision のマニフェストは取り直し対象になること
    #[test]
    fn evaluate_local_fetches_stale_manifest() {
        let dir_guard = TempDir::new("eval-stale");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"weights");
        write_manifest(&dir, &FAKE_SPEC).expect("manifest");
        let stale = ModelSpec {
            revision: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            ..FAKE_SPEC
        };
        assert_eq!(evaluate_local(&dir, &stale), LocalModelStatus::NeedsFetch);
    }

    /// 壊れたマニフェストは取り直し対象になること
    #[test]
    fn evaluate_local_fetches_corrupt_manifest() {
        let dir_guard = TempDir::new("eval-corrupt");
        let dir = dir_guard.path().to_path_buf();
        write_required(&dir, b"weights");
        fs::write(dir.join(MANIFEST_FILE), b"not = toml {").expect("bad manifest");
        assert_eq!(
            evaluate_local(&dir, &FAKE_SPEC),
            LocalModelStatus::NeedsFetch
        );
    }

    /// 必要ファイル判定がトークナイザを要求すること
    #[test]
    fn has_required_files_requires_tokenizer() {
        let dir_guard = TempDir::new("alias-valid");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        assert!(!has_required_files(&dir, &FAKE_SPEC));
        write_required(&dir, b"weights");
        assert!(has_required_files(&dir, &FAKE_SPEC));
    }
}
