# ========================================================================
# Script Name : check-native-notices.ps1
# Description : native-notices.txt の版と Cargo.lock の版の一致検証(ドットソース用。プロジェクトルートで読む)
# Usage       : . (Join-Path $PSScriptRoot 'check-native-notices.ps1')
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# native-notices.txt は下記クレートに同梱された C / C++ ソースの表示を手で転記している。
# クレートの版が変わると同梱ソースと表示がずれるため、Cargo.lock の版と一致しなければ止める
$nativeNoticesPath = 'scripts/templates/native-notices.txt'
$lock = Get-Content -LiteralPath 'Cargo.lock' -Raw -Encoding utf8
$nativeText = Get-Content -LiteralPath $nativeNoticesPath -Raw -Encoding utf8
foreach ($crate in @('ct2rs-sys', 'sentencepiece-sys', 'onednn-src')) {
    $pattern = '(?m)^name = "' + [regex]::Escape($crate) + '"\r?\nversion = "(?<version>[^"]+)"'
    $match = [regex]::Match($lock, $pattern)
    if (-not $match.Success) {
        throw "エラー: Cargo.lock に $crate が見つかりません"
    }
    $label = "$crate $($match.Groups['version'].Value)"
    if (-not $nativeText.Contains($label)) {
        throw @(
            "エラー: $nativeNoticesPath に「$label」の記載がありません",
            "$crate の版を変えた場合は、同梱される C / C++ ライブラリとライセンスを確認して表示を更新してください"
        ) -join [Environment]::NewLine
    }
}
