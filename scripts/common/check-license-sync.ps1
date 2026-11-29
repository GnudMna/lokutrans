# ========================================================================
# Script Name : check-license-sync.ps1
# Description : deny.toml の allow と about.toml の accepted の一致検証(ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'check-license-sync.ps1')
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# TOML ファイルのトップレベル配列から文字列要素を取り出す
function Get-TomlStringArray {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [string]$Key
    )

    # コメントを除いてから配列本体 (行頭のキーから行頭の `]` まで) を切り出す
    $text = (Get-Content -LiteralPath $Path) -replace '#.*$', '' | Out-String
    $match = [regex]::Match($text, "(?ms)^$([regex]::Escape($Key))\s*=\s*\[(.*?)^\]")
    if (-not $match.Success) {
        throw "エラー: $Path に配列 $Key が見つかりません"
    }

    return @([regex]::Matches($match.Groups[1].Value, '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value })
}

$denyLicenses = Get-TomlStringArray -Path 'deny.toml' -Key 'allow'
$aboutLicenses = Get-TomlStringArray -Path 'about.toml' -Key 'accepted'

$diffs = Compare-Object -ReferenceObject $denyLicenses -DifferenceObject $aboutLicenses -CaseSensitive
if ($diffs) {
    $lines = $diffs | ForEach-Object {
        $missingIn = if ($_.SideIndicator -eq '<=') { 'about.toml の accepted' } else { 'deny.toml の allow' }
        "  $($_.InputObject) ($missingIn にありません)"
    }
    throw (@('エラー: deny.toml の allow と about.toml の accepted が一致しません') + $lines) -join [Environment]::NewLine
}
