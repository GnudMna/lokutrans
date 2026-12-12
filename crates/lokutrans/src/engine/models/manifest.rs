//! 取得したモデルの固定版をディレクトリへ記録する

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::spec::ModelSpec;
use crate::error::{Error, ModelError};
use crate::persist;

/// アプリが書き込むマニフェストのファイル名
pub const MANIFEST_FILE: &str = "lokutrans-manifest.toml";

/// ローカル配置がどの Hugging Face 版かを示す
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    /// Hugging Face リポジトリ ID
    pub repo: String,
    /// 取得した git コミット SHA
    pub revision: String,
    /// `model.bin` の SHA-256 (小文字16進)
    pub model_bin_sha256: String,
}

impl ModelManifest {
    /// 固定版 `spec` からマニフェストを作る
    ///
    /// # Arguments
    /// * `spec` - アプリが採用する固定版
    ///
    /// # Returns
    /// * `Self` - `spec` と同じ repo / revision / ハッシュ
    #[must_use]
    pub fn from_spec(spec: &ModelSpec) -> Self {
        Self {
            repo: spec.repo.to_owned(),
            revision: spec.revision.to_owned(),
            model_bin_sha256: spec.model_bin.sha256.to_owned(),
        }
    }

    /// 固定版と repo・revision・ハッシュが一致するか
    ///
    /// # Arguments
    /// * `self` - ディスク上のマニフェスト
    /// * `spec` - アプリが採用する固定版
    ///
    /// # Returns
    /// * `bool` - すべて一致すれば `true`
    #[must_use]
    pub fn matches_spec(&self, spec: &ModelSpec) -> bool {
        self.repo == spec.repo
            && self.revision == spec.revision
            && self.model_bin_sha256 == spec.model_bin.sha256
    }
}

/// ディレクトリからマニフェストを読む
///
/// ファイルが無ければ `Ok(None)`
///
/// # Arguments
/// * `dir` - モデルディレクトリ
///
/// # Returns
/// * `Result<Option<ModelManifest>, Error>` - 無いときは `None`
///
/// # Errors
/// ファイルはあるが TOML が不正な場合
pub fn read_manifest(dir: &Path) -> Result<Option<ModelManifest>, Error> {
    let path = dir.join(MANIFEST_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path)?;
    let parsed = toml::from_str(&raw).map_err(|error| ModelError::ManifestParse {
        path: path.clone(),
        detail: error.to_string(),
    })?;
    Ok(Some(parsed))
}

/// 固定版をマニフェストへ書き出す
///
/// # Arguments
/// * `dir` - モデルディレクトリ
/// * `spec` - 書き込む固定版
///
/// # Returns
/// * `Result<(), Error>` - 成功時は `()`
///
/// # Errors
/// 重み (`model.bin` など) が無い場合、または書き込みに失敗した場合
pub fn write_manifest(dir: &Path, spec: &ModelSpec) -> Result<(), Error> {
    if !dir.join(spec.model_bin.name).is_file() {
        return Err(ModelError::ManifestMissingModel {
            path: dir.to_path_buf(),
        }
        .into());
    }
    let raw = toml::to_string_pretty(&ModelManifest::from_spec(spec))
        .map_err(|error| ModelError::ManifestSerialize(error.to_string()))?;
    // 書き込み中の異常終了でマニフェストが壊れ、正常なモデルを再取得しないよう原子的に差し替える
    persist::write_atomic(&dir.join(MANIFEST_FILE), raw.as_bytes())?;
    Ok(())
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::TranslationDirection;
    use crate::models::spec::{MODEL_BIN_FILE, ModelFamily, spec};
    use crate::test_support::TempDir;

    /// 保存したマニフェストを読み戻せること
    #[test]
    fn manifest_roundtrip_matches_spec() {
        let dir_guard = TempDir::new("manifest-roundtrip");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        let pinned = spec(ModelFamily::FuguMt, TranslationDirection::EnJa);
        write_manifest(&dir, &pinned).expect("write");
        let loaded = read_manifest(&dir).expect("read").expect("present");
        assert!(loaded.matches_spec(&pinned));
    }

    /// 既存のマニフェストを上書きしても一時ファイルが残らないこと
    #[test]
    fn rewriting_manifest_leaves_no_tmp_file() {
        let dir_guard = TempDir::new("manifest-rewrite");
        let dir = dir_guard.path().to_path_buf();
        fs::write(dir.join(MODEL_BIN_FILE), b"x").expect("model");
        fs::write(dir.join(MANIFEST_FILE), "broken").expect("stale manifest");
        let pinned = spec(ModelFamily::FuguMt, TranslationDirection::EnJa);
        write_manifest(&dir, &pinned).expect("write");
        // 壊れた旧内容が置き換わり、ディレクトリには本体とマニフェストだけが残る
        let loaded = read_manifest(&dir).expect("read").expect("present");
        assert!(loaded.matches_spec(&pinned));
        let names: Vec<_> = fs::read_dir(&dir)
            .expect("read_dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names.len(), 2, "unexpected files: {names:?}");
    }

    /// マニフェストが無ければ `None` になること
    #[test]
    fn missing_manifest_returns_none() {
        let dir_guard = TempDir::new("manifest-missing");
        let dir = dir_guard.path().to_path_buf();
        assert!(read_manifest(&dir).expect("read").is_none());
    }

    /// repo が違うマニフェストは固定版と一致しないこと
    #[test]
    fn matches_spec_rejects_other_repo() {
        let pinned = spec(ModelFamily::FuguMt, TranslationDirection::EnJa);
        let other = ModelManifest {
            repo: "other/repo".to_owned(),
            revision: pinned.revision.to_owned(),
            model_bin_sha256: pinned.model_bin.sha256.to_owned(),
        };
        assert!(!other.matches_spec(&pinned));
    }
}
