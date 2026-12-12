//! 最新リリースの情報から更新の有無を判定する

use semver::Version;

use super::super::error::UpdateError;
use super::super::types::{AvailableUpdate, LatestRelease, UpdateCheckOutcome, UpdatePackageKind};
use super::super::validate::{validate_asset_name, validate_release_ref};
use super::super::verify::{parse_asset_digest, validate_declared_download_size};
use super::asset::{asset_matches_kind, select_asset};
use super::version::{parse_semver, strip_version_prefix};

// ======================================================================
// 公開関数
// ======================================================================

/// 最新リリースの情報から更新結果を判定する
///
/// # Arguments
/// * `current_raw` - 現在のアプリバージョン文字列
/// * `current` - 解釈済みの現在バージョン
/// * `response` - 最新リリースの情報
/// * `kind` - MSI / ポータブル
/// * `arch` - CPU アーキテクチャ文字列 (例: `x86_64`)
///
/// # Returns
/// * `UpdateCheckOutcome` - 最新 / 利用可能 / エラー
pub(crate) fn evaluate_update(
    current_raw: &str,
    current: &Version,
    response: &LatestRelease,
    kind: UpdatePackageKind,
    arch: &str,
) -> UpdateCheckOutcome {
    let latest_raw = strip_version_prefix(&response.tag_name);
    let Ok(latest) = parse_semver(latest_raw) else {
        return UpdateError::LatestVersionInvalid {
            tag: response.tag_name.clone(),
        }
        .into();
    };
    // タグは URL とバージョン別の作業フォルダ名に使うため、署名検証の前に形を確かめる
    if let Err(err) = validate_release_ref(&response.tag_name) {
        return err.into();
    }

    // SemVer 順では 1.4.0-rc.1 > 1.3.0 になるため、正式版の利用者にはプレリリースを案内しない
    // タグの識別子と API の `prerelease` フラグのどちらかがプレリリースを示せば対象とする
    let is_prerelease = response.prerelease || !latest.pre.is_empty();
    let is_prerelease_for_stable = is_prerelease && current.pre.is_empty();
    if latest <= *current || is_prerelease_for_stable {
        return UpdateCheckOutcome::UpToDate {
            current_version: current_raw.to_string(),
            latest_version: latest_raw.to_string(),
        };
    }

    let Some(asset) = select_asset(&response.assets, kind, arch) else {
        let kind_label = UpdateError::package_kind_label(kind).to_string();
        let has_kind = response
            .assets
            .iter()
            .any(|asset| asset_matches_kind(asset, kind));
        let err = if has_kind {
            UpdateError::AssetArchMissing {
                arch: arch.to_string(),
                kind_label,
                tag: response.tag_name.clone(),
            }
        } else {
            UpdateError::AssetMissing {
                kind_label,
                tag: response.tag_name.clone(),
            }
        };
        return err.into();
    };

    if let Err(err) = validate_asset_name(&asset.name) {
        return err.into();
    }

    let Some(raw_digest) = asset.digest.as_deref() else {
        return UpdateError::DigestMissing {
            asset: asset.name.clone(),
        }
        .into();
    };
    let sha256 = match parse_asset_digest(raw_digest) {
        Ok(digest) => digest,
        Err(err) => return err.into(),
    };
    if let Err(err) = validate_declared_download_size(asset.size) {
        return err.into();
    }

    UpdateCheckOutcome::Available(AvailableUpdate {
        current_version: current_raw.to_string(),
        latest_version: latest_raw.to_string(),
        tag: response.tag_name.clone(),
        asset_name: asset.name.clone(),
        size: asset.size,
        sha256,
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use semver::Version;

    use super::super::super::types::{
        LatestRelease, ReleaseAsset, UpdateCheckOutcome, UpdatePackageKind,
    };
    use super::super::super::verify::MAX_UPDATE_DOWNLOAD_BYTES;
    use super::evaluate_update;

    fn asset(name: &str, size: u64) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            size,
            digest: Some(format!("sha256:{}", "a".repeat(64))),
        }
    }

    fn asset_without_digest(name: &str, size: u64) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            size,
            digest: None,
        }
    }

    /// 同一バージョンは最新と判定すること
    #[test]
    fn evaluate_update_marks_equal_version_up_to_date() {
        let current = Version::parse("1.1.1").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 100)],
        };

        let outcome = evaluate_update(
            "1.1.1",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::UpToDate { .. }));
    }

    /// 新しい版があればアセット付きで Available になるようにすること
    #[test]
    fn evaluate_update_returns_available_when_newer() {
        let current = Version::parse("1.1.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![
                asset("lokutrans-1.1.1-x86_64.msi", 42),
                asset("lokutrans-1.1.1-x86_64-pc-windows-msvc-portable.zip", 99),
            ],
        };

        let outcome = evaluate_update(
            "1.1.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Available(update) => {
                assert_eq!(update.latest_version, "1.1.1");
                assert_eq!(update.tag, "v1.1.1");
                assert_eq!(update.asset_name, "lokutrans-1.1.1-x86_64.msi");
                assert_eq!(update.size, 42);
                assert_eq!(update.sha256, "a".repeat(64));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// 宣言サイズ 0 のアセットは Available にしないようにすること
    #[test]
    fn evaluate_update_errors_when_size_is_zero() {
        let current = Version::parse("1.1.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 0)],
        };

        let outcome = evaluate_update(
            "1.1.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains("サイズ") || message.contains('0'));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// 絶対上限を超える宣言サイズは Available にしないようにすること
    #[test]
    fn evaluate_update_errors_when_size_exceeds_absolute_max() {
        let current = Version::parse("1.1.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset(
                "lokutrans-1.1.1-x86_64.msi",
                MAX_UPDATE_DOWNLOAD_BYTES + 1,
            )],
        };

        let outcome = evaluate_update(
            "1.1.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains("上限"));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// digest が無いアセットは Available にしないようにすること
    #[test]
    fn evaluate_update_errors_when_digest_missing() {
        let current = Version::parse("1.1.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset_without_digest("lokutrans-1.1.1-x86_64.msi", 42)],
        };

        let outcome = evaluate_update(
            "1.1.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains("digest"));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// 対象アセットが無い場合はエラーになるようにすること
    #[test]
    fn evaluate_update_errors_when_package_missing() {
        let current = Version::parse("1.0.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 1)],
        };

        let outcome = evaluate_update(
            "1.0.0",
            &current,
            &response,
            UpdatePackageKind::PortableZip,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains("ポータブル ZIP"));
                assert!(!message.contains("CPU"));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// 種別はあるがアーキテクチャ不一致の場合は CPU 向けエラーになるようにすること
    #[test]
    fn evaluate_update_errors_when_arch_mismatches() {
        let current = Version::parse("1.0.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-aarch64.msi", 1)],
        };

        let outcome = evaluate_update(
            "1.0.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains("CPU"));
                assert!(message.contains("x86_64"));
                assert!(message.contains("MSI"));
            }
            other => panic!("想定外: {other:?}"),
        }
    }

    /// パス区切りを含むアセット名は Available にしないようにすること
    #[test]
    fn evaluate_update_errors_when_asset_name_is_unsafe() {
        let current = Version::parse("1.1.0").expect("semver");
        for name in [
            "..\\evil-x86_64.msi",
            "../evil-x86_64.msi",
            "C:\\evil-x86_64.msi",
            "evil?x=1#-x86_64.msi",
        ] {
            let response = LatestRelease {
                tag_name: "v1.1.1".to_string(),
                prerelease: false,
                assets: vec![asset(name, 42)],
            };

            let outcome = evaluate_update(
                "1.1.0",
                &current,
                &response,
                UpdatePackageKind::Msi,
                "x86_64",
            );
            match outcome {
                UpdateCheckOutcome::Error { message } => {
                    assert!(message.contains("名前が不正"), "{name} / {message}");
                }
                other => panic!("想定外: {other:?}"),
            }
        }
    }

    /// URL やパスを壊すタグは Available にしないようにすること
    #[test]
    fn evaluate_update_errors_when_tag_is_unsafe() {
        let current = Version::parse("1.1.0").expect("semver");
        // 前後の空白は `SemVer` 解釈だけでは通ってしまう
        for tag in [" v1.1.1", "v1.1.1\n"] {
            let response = LatestRelease {
                tag_name: tag.to_string(),
                prerelease: false,
                assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 42)],
            };

            let outcome = evaluate_update(
                "1.1.0",
                &current,
                &response,
                UpdatePackageKind::Msi,
                "x86_64",
            );
            assert!(
                matches!(outcome, UpdateCheckOutcome::Error { .. }),
                "{tag:?}"
            );
        }
    }

    /// リモートが古い場合も最新と判定すること
    #[test]
    fn evaluate_update_marks_older_remote_up_to_date() {
        let current = Version::parse("1.2.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.1.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 1)],
        };

        let outcome = evaluate_update(
            "1.2.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::UpToDate { .. }));
    }

    /// 正式版の利用者にはプレリリースを更新として案内しないこと
    #[test]
    fn evaluate_update_ignores_prerelease_for_stable_user() {
        let current = Version::parse("1.3.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.4.0-rc.1".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.4.0-rc.1-x86_64.msi", 42)],
        };

        let outcome = evaluate_update(
            "1.3.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::UpToDate { .. }));
    }

    /// `prerelease` フラグが立つ版は識別子が無くても正式版の利用者へ案内しないこと
    #[test]
    fn evaluate_update_ignores_prerelease_flag_for_stable_user() {
        let current = Version::parse("1.3.0").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.4.0".to_string(),
            prerelease: true,
            assets: vec![asset("lokutrans-1.4.0-x86_64.msi", 42)],
        };

        let outcome = evaluate_update(
            "1.3.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::UpToDate { .. }));
    }

    /// プレリリース版の利用者にはより新しいプレリリースを案内すること
    #[test]
    fn evaluate_update_offers_newer_prerelease_to_prerelease_user() {
        let current = Version::parse("1.4.0-rc.1").expect("semver");
        let response = LatestRelease {
            tag_name: "v1.4.0-rc.2".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.4.0-rc.2-x86_64.msi", 42)],
        };

        let outcome = evaluate_update(
            "1.4.0-rc.1",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::Available(_)));
    }

    /// 不正なタグはエラーになるようにすること
    #[test]
    fn evaluate_update_errors_on_invalid_tag() {
        let current = Version::parse("1.1.0").expect("semver");
        let response = LatestRelease {
            tag_name: "not-a-version".to_string(),
            prerelease: false,
            assets: vec![asset("lokutrans-1.1.1-x86_64.msi", 1)],
        };

        let outcome = evaluate_update(
            "1.1.0",
            &current,
            &response,
            UpdatePackageKind::Msi,
            "x86_64",
        );
        assert!(matches!(outcome, UpdateCheckOutcome::Error { .. }));
    }
}
