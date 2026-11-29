# ========================================================================
# Script Name : generate-third-party-notices.ps1
# Description : THIRD_PARTY_NOTICES を cargo-about で生成し、C / C++ ライブラリ・PDFium・llama.cpp・利用者向けドキュメントの素材表示を追記する
# Usage       : . (Join-Path $PSScriptRoot 'generate-third-party-notices.ps1')
# Requires    : PowerShell 7.0+, cargo-about, tar (PDFium の展開)
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'assert.ps1')
. (Join-Path $PSScriptRoot 'cargo-target.ps1')
. (Join-Path $PSScriptRoot 'pdfium.ps1')
. (Join-Path $PSScriptRoot 'llama.ps1')

if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) {
    throw @(
        'エラー: cargo-about が見つかりません',
        '',
        '以下でインストールしてください:',
        '  cargo install cargo-about --locked --features cli'
    ) -join [Environment]::NewLine
}

. (Join-Path $PSScriptRoot 'cd-project-root.ps1')

$OutputFile = Join-Path $ProjectRoot 'THIRD_PARTY_NOTICES'
$Template = Join-Path $ProjectRoot 'scripts\templates\third-party-notices.hbs'
$Manifest = Join-Path $ProjectRoot 'Cargo.toml'
$Config = Join-Path $ProjectRoot 'about.toml'
$NativeNotices = Join-Path $ProjectRoot 'scripts\templates\native-notices.txt'
$UserDocsNotices = Join-Path $ProjectRoot 'scripts\templates\user-docs-notices.txt'
$PdfiumNotices = Join-Path $ProjectRoot 'scripts\templates\pdfium-notices.txt'
$LlamaNotices = Join-Path $ProjectRoot 'scripts\templates\llama-notices.txt'

foreach ($path in @($Template, $Config, $NativeNotices, $PdfiumNotices, $LlamaNotices, $UserDocsNotices)) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "エラー: THIRD_PARTY_NOTICES の素材が見つかりません: $path"
    }
}

# native-notices.txt は ct2rs / sentencepiece-sys / onednn-src に同梱された C / C++ ソースの表示を手で転記している。
# クレートの版が変わると同梱ソースと表示がずれるため、Cargo.lock の版と一致しなければ止める
$lock = Get-Content -LiteralPath (Join-Path $ProjectRoot 'Cargo.lock') -Raw -Encoding utf8
$nativeText = Get-Content -LiteralPath $NativeNotices -Raw -Encoding utf8
foreach ($crate in @('ct2rs', 'sentencepiece-sys', 'onednn-src')) {
    $pattern = '(?m)^name = "' + [regex]::Escape($crate) + '"\r?\nversion = "(?<version>[^"]+)"'
    $match = [regex]::Match($lock, $pattern)
    if (-not $match.Success) {
        throw "エラー: Cargo.lock に $crate が見つかりません"
    }
    $label = "$crate $($match.Groups['version'].Value)"
    if (-not $nativeText.Contains($label)) {
        throw @(
            "エラー: $NativeNotices に「$label」の記載がありません",
            "$crate の版を変えた場合は、同梱される C / C++ ライブラリとライセンスを確認して表示を更新してください"
        ) -join [Environment]::NewLine
    }
}

Write-Host 'THIRD_PARTY_NOTICES を生成しています...'

cargo about generate $Template `
    --config $Config `
    --manifest-path $Manifest `
    --output-file $OutputFile `
    --locked

Assert-LastExitCode -CommandLabel 'cargo about generate'

# 同梱する pdfium.dll のライセンスは、取得した配布物のライセンスファイルから作る
$pdfiumPackage = Get-PdfiumPackage -CargoTargetDir (Get-CargoTargetDirectory -ProjectRoot $ProjectRoot) -Triple (Get-RustHostTriple)
$pdfiumText = Get-PdfiumNoticesText -ProjectRoot $ProjectRoot -PackageRoot $pdfiumPackage

# 同梱する llama.cpp (Hy-MT3 の推論) のライセンスも、取得した配布物とソースのライセンスファイルから作る
$llamaPackage = Get-LlamaPackage -CargoTargetDir (Get-CargoTargetDirectory -ProjectRoot $ProjectRoot) -Triple (Get-RustHostTriple)
$llamaText = Get-LlamaNoticesText -ProjectRoot $ProjectRoot -PackageRoot $llamaPackage

# cargo-about は Rust の依存だけを扱うため、C / C++ ライブラリ・PDFium・llama.cpp・利用者向けドキュメント (mdBook の HTML) の素材の表示を追記する
$notices = (Get-Content -LiteralPath $OutputFile -Raw -Encoding utf8).TrimEnd() + "`n`n" +
    $nativeText.TrimEnd() + "`n`n" +
    $pdfiumText.TrimEnd() + "`n`n" +
    $llamaText.TrimEnd() + "`n`n" +
    (Get-Content -LiteralPath $UserDocsNotices -Raw -Encoding utf8)
Set-Content -LiteralPath $OutputFile -Value $notices -Encoding utf8NoBOM -NoNewline

Write-Host "生成しました: $OutputFile"
