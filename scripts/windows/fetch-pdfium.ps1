# ========================================================================
# Script Name : fetch-pdfium.ps1
# Description : 開発用に固定版の pdfium.dll を取得し、ビルド出力の隣へ置く
# Usage       : ./fetch-pdfium.ps1
# Requires    : PowerShell 7.0+, Rust / Cargo, tar
#
# cargo run / cargo build で作った lokutrans.exe が PDF を翻訳できるよう、
# {Cargo target}/debug と /release に pdfium.dll をコピーする
# 配布物 (MSI / ポータブル ZIP) は build-msi.ps1 / build-portable.ps1 が同梱するため不要
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ダブルクリック実行時の Enter 待ちヘルパーを読み込み
. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')

Invoke-ScriptMain {
    # プロジェクトルートへ移動
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')
    . (Join-Path $PSScriptRoot '..\common\cargo-target.ps1')
    . (Join-Path $PSScriptRoot '..\common\pdfium.ps1')

    $targetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    $package = Get-PdfiumPackage -CargoTargetDir $targetDir -Triple (Get-RustHostTriple)
    $dll = Join-Path $package 'bin\pdfium.dll'

    foreach ($buildProfile in @('debug', 'release')) {
        $dest = Join-Path $targetDir $buildProfile
        New-Item -ItemType Directory -Path $dest -Force | Out-Null
        Copy-Item -LiteralPath $dll -Destination (Join-Path $dest 'pdfium.dll') -Force
        Write-Host "配置しました: $(Join-Path $dest 'pdfium.dll')"
    }
}
