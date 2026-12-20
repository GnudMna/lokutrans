# ========================================================================
# Script Name : sign-release.ps1
# Description : 作成済みの MSI / ポータブル ZIP への署名のみを実行する (release.ps1 の署名が失敗した場合のやり直し)
# Usage       : ./sign-release.ps1
#               ./sign-release.ps1 -SkipMsi
# Requires    : PowerShell 7.0+, minisign
#
# 前提:
#   - 環境変数 LOKUTRANS_SIGNING_KEY に更新署名用 minisign 秘密鍵のパスを設定すること
#   - Cargo.toml の版の MSI / ポータブル ZIP を作成済みであること (CARGO_TARGET_DIR は作成時と同じ値にする)
# ========================================================================

#requires -Version 7.0

[CmdletBinding()]
param(
    # MSI を署名の必須対象から外し、検証もしない
    [switch]$SkipMsi,

    # ポータブル ZIP を署名の必須対象から外す
    [switch]$SkipPortable
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')

Invoke-ScriptMain {
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')
    . (Join-Path $PSScriptRoot '..\common\update-signing.ps1')
    . (Join-Path $PSScriptRoot '..\common\verify-msi.ps1')

    $secretKey = Assert-UpdateSigningReady -ProjectRoot $ProjectRoot
    $version = Get-WorkspaceVersion -ProjectRoot $ProjectRoot

    # ビルドの検証で失敗した MSI に署名しないようにする
    if (-not $SkipMsi) {
        Invoke-MsiPackageVerification -ProjectRoot $ProjectRoot -Version $version
        Write-Host ''
    }

    Write-Host "更新アセットへ署名します (minisign, 版 $version)..."
    Invoke-UpdateAssetSigning -ProjectRoot $ProjectRoot -Version $version -SecretKeyPath $secretKey `
        -RequireMsi:(-not $SkipMsi) -RequirePortable:(-not $SkipPortable)
    Write-Host '署名が完了しました'
}
