# ========================================================================
# Script Name : check-pre-commit.ps1
# Description : pre-commit フック用の軽量品質チェック(cargo fmt --check)
# Usage       : Git フック経由、または手動で ./check-pre-commit.ps1
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:LOKUTRANS_SKIP_HOOK -eq '1') {
    Write-Host 'note: pre-commit をスキップ (LOKUTRANS_SKIP_HOOK=1)'
    exit 0
}

# Git フックの出力 (パイプ) を UTF-8 にして日本語の化けを防ぐ。手動で実行した場合に備えて終了時に戻す
. (Join-Path $PSScriptRoot '..\common\console-encoding.ps1')
$originalEncoding = Set-Utf8ConsoleEncoding
$exitCode = 0
Push-Location
try {
    # プロジェクトルートへ移動
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')

    Write-Host 'pre-commit: コード整形を検証中...'
    cargo fmt --check
    if ($LASTEXITCODE -ne 0) {
        Write-Host ''
        Write-Host '  修正: cargo fmt または ./scripts/windows/format.ps1'
        Write-Host '  スキップ: git commit --no-verify'
        $exitCode = 1
    }
} finally {
    Pop-Location
    Restore-ConsoleEncoding -Previous $originalEncoding
}
exit $exitCode
