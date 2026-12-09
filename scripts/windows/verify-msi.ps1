# ========================================================================
# Script Name : verify-msi.ps1
# Description : ビルド済み MSI のメタデータと同梱ファイルを検証する
# Usage       : ./verify-msi.ps1
#               ./verify-msi.ps1 -MsiPath target\wix\lokutrans-1.0.1-x86_64.msi
#               ./verify-msi.ps1 -SkipExtract
# Requires    : PowerShell 7.0+, Windows (Windows Installer COM)
#
# 検証内容:
#   - crates/lokutrans/Cargo.toml の upgrade-guid と wix/main.wxs の UpgradeCode の一致
#   - ProductName / ProductVersion / Manufacturer / 言語 / UpgradeCode / perUser / Platform (x64) / Feature
#   - File テーブルと、管理インストール (msiexec /a) で展開した実ファイル:
#     bin\ の実行ファイルと DLL (lokutrans.exe・lokutrans-updater.exe・pdfium.dll・vcomp140.dll・llama\)、
#     LICENSE・THIRD_PARTY_NOTICES・docs\ (利用者向けドキュメントの各ページ)
#   - 実行ファイルの大きさと PE のマシン種別 (x64)、THIRD_PARTY_NOTICES の見出しと生成物との一致
#   展開の検証は -SkipExtract で省ける (インストールはしない)
# ========================================================================

#requires -Version 7.0

[CmdletBinding()]
param(
    # 検証する MSI (省略時は {target}/wix からワークスペースの版に一致する MSI を探す)
    [string]$MsiPath,

    # 期待する ProductVersion (省略時は Cargo.toml の版)
    [string]$Version,

    # 管理インストールによる展開の検証を省く
    [switch]$SkipExtract
)

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ダブルクリック実行時の Enter 待ちヘルパーを読み込み
. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')

Invoke-ScriptMain {
    # プロジェクトルートへ移動
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')
    . (Join-Path $PSScriptRoot '..\common\verify-msi.ps1')

    Invoke-MsiPackageVerification `
        -ProjectRoot $ProjectRoot `
        -MsiPath $MsiPath `
        -Version $Version `
        -SkipExtract:$SkipExtract
}
