# ========================================================================
# Script Name : fetch-llama.ps1
# Description : 開発用に固定版の llama.cpp (llama-server.exe と DLL) を取得し、ビルド出力の隣へ置く
# Usage       : ./fetch-llama.ps1
# Requires    : PowerShell 7.0+, Rust / Cargo
#
# cargo run / cargo build で作った lokutrans.exe が Hy-MT3 で翻訳できるよう、
# {Cargo target}/debug/llama と /release/llama に llama-server.exe と DLL をコピーする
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
    . (Join-Path $PSScriptRoot '..\common\llama.ps1')

    $targetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    $package = Get-LlamaPackage -CargoTargetDir $targetDir -Triple (Get-RustHostTriple)

    foreach ($buildProfile in @('debug', 'release')) {
        $dest = Join-Path $targetDir "$buildProfile\llama"
        New-Item -ItemType Directory -Path $dest -Force | Out-Null
        foreach ($name in $LlamaRuntimeFiles) {
            Copy-Item -LiteralPath (Join-Path $package $name) -Destination (Join-Path $dest $name) -Force
        }
        Write-Host "配置しました: $dest"
    }
}
