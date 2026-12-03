# ========================================================================
# Script Name : pdfium.ps1
# Description : 同梱する PDFium (pdfium.dll) の固定版の取得と検証 (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'pdfium.ps1')
# Requires    : PowerShell 7.0+, tar (Windows 10 以降に同梱)
#
# 取得元: https://github.com/bblanchon/pdfium-binaries の chromium/8125
# pdfium-render の feature `pdfium_8125` と版をそろえる (ルートの Cargo.toml の [workspace.dependencies])
# 版を上げるときは $PdfiumRelease・SHA-256・ルートの Cargo.toml の feature を同時に変える
#
# 出力: {Cargo target}/pdfium/{target-triple}/ に展開する
#   bin/pdfium.dll       同梱する DLL
#   LICENSE, licenses/   THIRD_PARTY_NOTICES へ転記するライセンス
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

$PdfiumRelease = 'chromium/8125'

# target triple ごとの配布アーカイブと SHA-256 (翻訳エンジンの oneDNN が x64 専用のため x64 のみ)
$PdfiumArchives = @{
    'x86_64-pc-windows-msvc'  = @{
        Name   = 'pdfium-win-x64.tgz'
        Sha256 = '9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b'
    }
}

# 固定版の PDFium を取得・検証・展開し、展開先のフォルダを返す
#
# 展開済みでアーカイブの SHA-256 が一致すれば取得し直さない
function Get-PdfiumPackage {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$CargoTargetDir,

        [Parameter(Mandatory = $true)]
        [string]$Triple
    )

    if (-not $PdfiumArchives.ContainsKey($Triple)) {
        throw "エラー: PDFium の配布物が無い target です: $Triple"
    }
    $archive = $PdfiumArchives[$Triple]
    $root = Join-Path $CargoTargetDir "pdfium\$Triple"
    $archivePath = Join-Path $CargoTargetDir "pdfium\$($archive.Name)"
    $dllPath = Join-Path $root 'bin\pdfium.dll'
    New-Item -ItemType Directory -Path (Split-Path -Parent $archivePath) -Force | Out-Null

    $valid = (Test-Path -LiteralPath $archivePath) -and
        ((Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash -eq $archive.Sha256)
    if (-not $valid) {
        $url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$([uri]::EscapeDataString($PdfiumRelease))/$($archive.Name)"
        Write-Host "PDFium を取得しています: $url"
        $tmp = "$archivePath.download"
        Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing
        $hash = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash
        if ($hash -ne $archive.Sha256) {
            Remove-Item -LiteralPath $tmp -Force
            throw "エラー: $($archive.Name) の SHA-256 が固定値と一致しません (actual=$hash)"
        }
        Move-Item -LiteralPath $tmp -Destination $archivePath -Force
        if (Test-Path -LiteralPath $root) {
            Remove-Item -LiteralPath $root -Recurse -Force
        }
    }

    if (-not (Test-Path -LiteralPath $dllPath)) {
        New-Item -ItemType Directory -Path $root -Force | Out-Null
        tar -xzf $archivePath -C $root
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: $($archive.Name) を展開できませんでした (tar の終了コード $LASTEXITCODE)"
        }
        if (-not (Test-Path -LiteralPath $dllPath)) {
            throw "エラー: 展開した PDFium に bin\pdfium.dll がありません: $root"
        }
    }

    return $root
}

# 展開した PDFium のライセンスから THIRD_PARTY_NOTICES の節を作る
#
# 節の見出しと説明は scripts/templates/pdfium-notices.txt、本文は配布物の LICENSE と licenses/ 以下
function Get-PdfiumNoticesText {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [Parameter(Mandatory = $true)]
        [string]$PackageRoot
    )

    $template = Join-Path $ProjectRoot 'scripts\templates\pdfium-notices.txt'
    $header = (Get-Content -LiteralPath $template -Raw -Encoding utf8).TrimEnd()
    if (-not $header.Contains($PdfiumRelease)) {
        throw "エラー: $template に「$PdfiumRelease」の記載がありません。PDFium の版を変えたら表示を更新してください"
    }

    $separator = '-' * 80
    $parts = [System.Collections.Generic.List[string]]::new()
    $parts.Add($header)
    $licenseFiles = @(Get-Item -LiteralPath (Join-Path $PackageRoot 'LICENSE')) +
        @(Get-ChildItem -LiteralPath (Join-Path $PackageRoot 'licenses') -File | Sort-Object Name)
    foreach ($file in $licenseFiles) {
        $title = if ($file.Name -eq 'LICENSE') { 'pdfium-binaries (ビルドと配布)' } else { $file.BaseName }
        $body = (Get-Content -LiteralPath $file.FullName -Raw -Encoding utf8).TrimEnd()
        $parts.Add("$separator`n`n$title`n`n$body")
    }
    return ($parts -join "`n`n")
}
