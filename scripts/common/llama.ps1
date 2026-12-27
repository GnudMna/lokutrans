# ========================================================================
# Script Name : llama.ps1
# Description : 同梱する llama.cpp (llama-server.exe と DLL) の固定版の取得と検証 (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'llama.ps1')
# Requires    : PowerShell 7.0+
#
# 取得元: https://github.com/ggml-org/llama.cpp の b13368 (CPU 版の Windows x64 配布物)
# 翻訳モデル Hy-MT3 の推論に使う (crates/lokutrans/src/engine/translator/infer/llama/)
# 版を上げるときは $LlamaRelease・SHA-256 (アーカイブとライセンス)・
# scripts/templates/llama-notices.txt の版の記載・wix/main.wxs の Component Llama を同時に変える
# ソース内にだけ表示があるもの (llamafile の sgemm・YaRN) は llama-notices.txt に直接書いている
#
# 出力: {Cargo target}/llama/{target-triple}/ に同梱するファイルだけを置く
#   $LlamaRuntimeFiles   llama-server.exe と DLL (実行ファイルの隣の llama\ へ置く)
#   licenses/            THIRD_PARTY_NOTICES へ転記するライセンス
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

$LlamaRelease = 'b13368'

# target triple ごとの配布アーカイブと SHA-256 (翻訳エンジンの oneDNN が x64 専用のため x64 のみ)
$LlamaArchives = @{
    'x86_64-pc-windows-msvc' = @{
        Name   = 'llama-b13368-bin-win-cpu-x64.zip'
        Sha256 = '6DDC1B22F4D41C191097CB1474E6CCC64D76F006C2B178CB04C61E64CDDC103F'
    }
}

# 同梱するファイル (llama-server.exe の実行に要るものだけ。ほかのツールと RPC は含めない)
# ggml-cpu-*.dll は CPU の命令セットごとの実装で、llama.cpp が起動時に合うものを選ぶ
# wix/main.wxs の Component Llama と一致させる (build-msi.ps1 が確かめる)
$LlamaRuntimeFiles = @(
    'llama-server.exe'
    'llama-server-impl.dll'
    'llama-common.dll'
    'llama.dll'
    'mtmd.dll'
    'ggml.dll'
    'ggml-base.dll'
    'ggml-cpu-alderlake.dll'
    'ggml-cpu-cannonlake.dll'
    'ggml-cpu-cascadelake.dll'
    'ggml-cpu-cooperlake.dll'
    'ggml-cpu-haswell.dll'
    'ggml-cpu-icelake.dll'
    'ggml-cpu-ivybridge.dll'
    'ggml-cpu-piledriver.dll'
    'ggml-cpu-sandybridge.dll'
    'ggml-cpu-sapphirerapids.dll'
    'ggml-cpu-skylakex.dll'
    'ggml-cpu-sse42.dll'
    'ggml-cpu-x64.dll'
    'ggml-cpu-zen4.dll'
    'libomp.dll'
)

# THIRD_PARTY_NOTICES へ転記するライセンス (並べる順)
# Archive: 配布アーカイブ内のファイル / Source: 同じ版のソースのファイル (配布アーカイブに含まれないため取得する)
# Url: llama.cpp のビルドが別のリポジトリから取り込むもののファイル
# (BoringSSL の版は同じ版の vendor/cpp-httplib/CMakeLists.txt の BORINGSSL_VERSION)
$LlamaLicenses = @(
    @{ Name = 'LICENSE-llama.cpp'; Title = 'llama.cpp と ggml'; Source = 'LICENSE'; Sha256 = '94F29BBED6A22C35B992C5C6EBF0E7C92F13B836B90F36F461C9CF2F0F1D010D' }
    @{ Name = 'LICENSE-jsonhpp'; Title = 'nlohmann/json (llama.cpp に組み込み)'; Source = 'licenses/LICENSE-jsonhpp'; Sha256 = 'C0D068392EA65358B798B8C165103560F06E9E3B38C4AB4E2D8810A7B931AF86' }
    @{ Name = 'LICENSE-Wuffs'; Title = 'Wuffs (llama.cpp に組み込み)'; Source = 'vendor/wuffs/LICENSE'; Sha256 = 'F8AC2C75E7F629A87565C80D61FF9FE5AA15CDEA0BDA997D52A4DC13FDBD19CB' }
    @{ Name = 'LICENSE-cpp-httplib'; Title = 'cpp-httplib (llama.cpp に組み込み)'; Source = 'vendor/cpp-httplib/LICENSE'; Sha256 = '4B45CBE16D7B71B89AE6127E26E0D90A029198CA5E958AD8E3D0B8BBED364D8B' }
    @{ Name = 'LICENSE-BoringSSL'; Title = 'BoringSSL (llama.cpp に組み込み)'; Url = 'https://raw.githubusercontent.com/google/boringssl/0.20261208.0/LICENSE'; Sha256 = '827C8D8FC207C2392794EEF9E00FE246F9F61FDCC132556C275BE3DD8C3CD97F' }
    @{ Name = 'LICENSE-xxHash'; Title = 'xxHash (llama.cpp に組み込み)'; Source = 'vendor/hash/xxhash/LICENSE'; Sha256 = '6FFEDBC0F7878612D2B23589F1FF2AB15633E1DF7963A5D9FC750EC5500C7E7A' }
    @{ Name = 'LICENSE-rotate-bits'; Title = 'rotate-bits (llama.cpp に組み込み)'; Source = 'vendor/hash/rotate-bits/LICENSE.md'; Sha256 = 'CA0B44AEC101AFB6B46F4C39B23369FA06A64FB9C0ADD37C2689D702156FEE55' }
    @{ Name = 'LICENSE-LLVM-OpenMP'; Title = 'LLVM OpenMP (libomp.dll)'; Archive = 'LICENSE-LLVM-OpenMP' }
)

# 取得したファイルの SHA-256 を確かめ、違えば消して止める
function Assert-LlamaDownloadHash {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [string]$Sha256,

        [Parameter(Mandatory = $true)]
        [string]$Label
    )

    $hash = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    if ($hash -ne $Sha256) {
        Remove-Item -LiteralPath $Path -Force
        throw "エラー: $Label の SHA-256 が固定値と一致しません (actual=$hash)"
    }
}

# 展開先に同梱ファイルとライセンスがすべてあるか
function Test-LlamaPackageComplete {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$Root
    )

    foreach ($name in $LlamaRuntimeFiles) {
        if (-not (Test-Path -LiteralPath (Join-Path $Root $name))) {
            return $false
        }
    }
    foreach ($license in $LlamaLicenses) {
        if (-not (Test-Path -LiteralPath (Join-Path $Root "licenses\$($license.Name)"))) {
            return $false
        }
    }
    return $true
}

# 固定版の llama.cpp を取得・検証し、同梱するファイルだけを置いたフォルダを返す
#
# 配置済みでアーカイブの SHA-256 が一致すれば取得し直さない
function Get-LlamaPackage {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$CargoTargetDir,

        [Parameter(Mandatory = $true)]
        [string]$Triple
    )

    if (-not $LlamaArchives.ContainsKey($Triple)) {
        throw "エラー: llama.cpp の配布物が無い target です: $Triple"
    }
    $archive = $LlamaArchives[$Triple]
    $root = Join-Path $CargoTargetDir "llama\$Triple"
    $archivePath = Join-Path $CargoTargetDir "llama\$($archive.Name)"
    New-Item -ItemType Directory -Path (Split-Path -Parent $archivePath) -Force | Out-Null

    $valid = (Test-Path -LiteralPath $archivePath) -and
        ((Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash -eq $archive.Sha256)
    if (-not $valid) {
        $url = "https://github.com/ggml-org/llama.cpp/releases/download/$LlamaRelease/$($archive.Name)"
        Write-Host "llama.cpp を取得しています: $url"
        $tmp = "$archivePath.download"
        Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing
        Assert-LlamaDownloadHash -Path $tmp -Sha256 $archive.Sha256 -Label $archive.Name
        Move-Item -LiteralPath $tmp -Destination $archivePath -Force
        if (Test-Path -LiteralPath $root) {
            Remove-Item -LiteralPath $root -Recurse -Force
        }
    }

    if (Test-LlamaPackageComplete -Root $root) {
        return $root
    }

    # 展開はいったん別のフォルダへ行い、同梱するものだけを移す
    $extractDir = "$root.extract"
    if (Test-Path -LiteralPath $extractDir) {
        Remove-Item -LiteralPath $extractDir -Recurse -Force
    }
    if (Test-Path -LiteralPath $root) {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir
    $licensesDir = Join-Path $root 'licenses'
    New-Item -ItemType Directory -Path $licensesDir -Force | Out-Null
    foreach ($name in $LlamaRuntimeFiles) {
        $source = Join-Path $extractDir $name
        if (-not (Test-Path -LiteralPath $source)) {
            throw "エラー: $($archive.Name) に $name がありません"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $root $name) -Force
    }
    foreach ($license in $LlamaLicenses) {
        $dest = Join-Path $licensesDir $license.Name
        if ($license.ContainsKey('Archive')) {
            $source = Join-Path $extractDir $license.Archive
            if (-not (Test-Path -LiteralPath $source)) {
                throw "エラー: $($archive.Name) に $($license.Archive) がありません"
            }
            Copy-Item -LiteralPath $source -Destination $dest -Force
        } else {
            $url = if ($license.ContainsKey('Url')) {
                $license.Url
            } else {
                "https://raw.githubusercontent.com/ggml-org/llama.cpp/$LlamaRelease/$($license.Source)"
            }
            Write-Host "llama.cpp のライセンスを取得しています: $url"
            Invoke-WebRequest -Uri $url -OutFile $dest -UseBasicParsing
            Assert-LlamaDownloadHash -Path $dest -Sha256 $license.Sha256 -Label $license.Name
        }
    }
    Remove-Item -LiteralPath $extractDir -Recurse -Force

    if (-not (Test-LlamaPackageComplete -Root $root)) {
        throw "エラー: llama.cpp の配置が不完全です: $root"
    }
    return $root
}

# 配置した llama.cpp のライセンスから THIRD_PARTY_NOTICES の節を作る
#
# 節の見出しと説明は scripts/templates/llama-notices.txt、本文は licenses/ 以下 ($LlamaLicenses の順)
function Get-LlamaNoticesText {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [Parameter(Mandatory = $true)]
        [string]$PackageRoot
    )

    $template = Join-Path $ProjectRoot 'scripts\templates\llama-notices.txt'
    $header = (Get-Content -LiteralPath $template -Raw -Encoding utf8).TrimEnd()
    if (-not $header.Contains($LlamaRelease)) {
        throw "エラー: $template に「$LlamaRelease」の記載がありません。llama.cpp の版を変えたら表示を更新してください"
    }

    $separator = '-' * 80
    $parts = [System.Collections.Generic.List[string]]::new()
    $parts.Add($header)
    foreach ($license in $LlamaLicenses) {
        $path = Join-Path $PackageRoot "licenses\$($license.Name)"
        $body = (Get-Content -LiteralPath $path -Raw -Encoding utf8).TrimEnd()
        $parts.Add("$separator`n`n$($license.Title)`n`n$body")
    }
    return ($parts -join "`n`n")
}

# wix/main.wxs の Component Llama が同梱ファイルと一致するか確かめる
#
# MSI とポータブル版で同梱するファイルがずれないようにする
function Assert-LlamaWixComponent {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$MainWxsPath
    )

    [xml]$wxs = Get-Content -LiteralPath $MainWxsPath -Raw -Encoding utf8
    $ns = [System.Xml.XmlNamespaceManager]::new($wxs.NameTable)
    $ns.AddNamespace('w', 'http://schemas.microsoft.com/wix/2006/wi')
    $names = @($wxs.SelectNodes("//w:Component[@Id='Llama']/w:File", $ns) | ForEach-Object { $_.Name })
    $diff = Compare-Object -ReferenceObject $LlamaRuntimeFiles -DifferenceObject $names
    if ($diff) {
        $detail = ($diff | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" }) -join ', '
        throw "エラー: wix/main.wxs の Component Llama が scripts/common/llama.ps1 の `$LlamaRuntimeFiles と一致しません ($detail)"
    }
}
