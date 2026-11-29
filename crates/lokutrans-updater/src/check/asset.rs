//! リリースアセットの種別・アーキテクチャ選択

use std::path::Path;

use super::super::types::{ReleaseAsset, UpdatePackageKind};

/// 配布物種別とアーキテクチャに合うアセットを選ぶ
///
/// 種別のみ一致してアーキテクチャが一致しない場合は `None` を返す
/// (先頭候補へのフォールバックはしない)
///
/// # Arguments
/// * `assets` - リリースアセット一覧
/// * `kind` - MSI / ポータブル
/// * `arch` - CPU アーキテクチャ文字列 (例: `x86_64`)
///
/// # Returns
/// * `Option<&ReleaseAsset>` - 種別とアーキテクチャの両方が一致するアセット
pub(crate) fn select_asset<'a>(
    assets: &'a [ReleaseAsset],
    kind: UpdatePackageKind,
    arch: &str,
) -> Option<&'a ReleaseAsset> {
    assets
        .iter()
        .find(|asset| asset_matches_kind(asset, kind) && asset.name.contains(arch))
}

/// アセット名が配布物種別に一致するか判定する
///
/// # Arguments
/// * `asset` - リリースアセット
/// * `kind` - MSI / ポータブル
///
/// # Returns
/// * `bool` - 種別が一致すれば `true`
pub(super) fn asset_matches_kind(asset: &ReleaseAsset, kind: UpdatePackageKind) -> bool {
    match kind {
        UpdatePackageKind::Msi => Path::new(&asset.name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("msi")),
        UpdatePackageKind::PortableZip => {
            asset.name.to_ascii_lowercase().ends_with("-portable.zip")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::types::{ReleaseAsset, UpdatePackageKind};
    use super::select_asset;

    fn asset(name: &str, size: u64) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            size,
            digest: Some(format!("sha256:{}", "a".repeat(64))),
        }
    }

    /// ポータブル向けに `-portable.zip` を選ぶようにすること
    #[test]
    fn select_asset_prefers_portable_zip() {
        let assets = [
            asset("lokutrans-1.1.1-x86_64.msi", 1),
            asset("lokutrans-1.1.1-x86_64-pc-windows-msvc-portable.zip", 2),
        ];
        let selected = select_asset(&assets, UpdatePackageKind::PortableZip, "x86_64")
            .expect("portable asset");
        assert!(selected.name.ends_with("-portable.zip"));
    }

    /// 一覧に署名ファイルが混ざっていても本体のアセットを選ぶようにすること
    #[test]
    fn select_asset_ignores_signature_files() {
        let assets = [
            asset(
                "lokutrans-1.1.1-x86_64-pc-windows-msvc-portable.zip.minisig",
                1,
            ),
            asset("lokutrans-1.1.1-x86_64-pc-windows-msvc-portable.zip", 2),
            asset("lokutrans-1.1.1-x86_64.msi.minisig", 3),
            asset("lokutrans-1.1.1-x86_64.msi", 4),
        ];

        let zip = select_asset(&assets, UpdatePackageKind::PortableZip, "x86_64").expect("zip");
        assert_eq!(zip.size, 2);
        let msi = select_asset(&assets, UpdatePackageKind::Msi, "x86_64").expect("msi");
        assert_eq!(msi.size, 4);
    }

    /// アーキテクチャが一致するアセットを選ぶようにすること
    #[test]
    fn select_asset_requires_matching_arch() {
        let assets = [
            asset("lokutrans-1.1.1-aarch64.msi", 1),
            asset("lokutrans-1.1.1-x86_64.msi", 2),
        ];
        let selected = select_asset(&assets, UpdatePackageKind::Msi, "x86_64").expect("msi");
        assert_eq!(selected.name, "lokutrans-1.1.1-x86_64.msi");
    }

    /// ARM64 向けに `aarch64` を含むアセットを選ぶようにすること
    #[test]
    fn select_asset_selects_aarch64_when_requested() {
        let assets = [
            asset("lokutrans-1.2.2-x86_64-pc-windows-msvc.msi", 1),
            asset("lokutrans-1.2.2-aarch64-pc-windows-msvc.msi", 2),
            asset("lokutrans-1.2.2-aarch64-pc-windows-msvc-portable.zip", 3),
        ];
        let msi = select_asset(&assets, UpdatePackageKind::Msi, "aarch64").expect("arm64 msi");
        assert_eq!(msi.name, "lokutrans-1.2.2-aarch64-pc-windows-msvc.msi");
        let zip =
            select_asset(&assets, UpdatePackageKind::PortableZip, "aarch64").expect("arm64 zip");
        assert!(zip.name.contains("aarch64"));
        assert!(zip.name.ends_with("-portable.zip"));
    }

    /// アーキテクチャ不一致時は先頭候補へフォールバックしないようにすること
    #[test]
    fn select_asset_returns_none_when_arch_mismatches() {
        let assets = [asset("lokutrans-1.1.1-aarch64.msi", 1)];
        assert!(select_asset(&assets, UpdatePackageKind::Msi, "x86_64").is_none());
    }

    /// `.MSI` など大文字拡張子も選ぶようにすること
    #[test]
    fn select_asset_accepts_uppercase_msi_extension() {
        let assets = [asset("lokutrans-1.1.1-x86_64.MSI", 3)];
        let selected = select_asset(&assets, UpdatePackageKind::Msi, "x86_64").expect("msi");
        assert_eq!(selected.name, "lokutrans-1.1.1-x86_64.MSI");
    }
}
