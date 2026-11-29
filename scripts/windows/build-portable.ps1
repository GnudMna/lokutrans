# ========================================================================
# Script Name : build-portable.ps1
# Description : Windows 向けポータブル配布物の作成
# Usage       : ./build-portable.ps1 [-SkipBuild] [-SkipZip] [-SkipNotices]
# Requires    : PowerShell 7.0+, Rust / Cargo, mdBook (利用者向けドキュメントの生成),
#               Visual Studio (C++ ワークロード。同梱する vcomp140.dll の取得元)
#               (既定では cargo-about も必要。-SkipNotices で省略可)
#
# 前提:
#   - 実行ファイル隣の `portable` マーカーでポータブルモードになること
#     (詳細は docs/user/data.md の「ポータブル版」)
#
# 出力:
#   target/portable/lokutrans-{version}-{target-triple}-portable/
#   target/portable/lokutrans-{version}-{target-triple}-portable.zip
# ========================================================================

#requires -Version 7.0

[CmdletBinding()]
param(
    # 配布ビルドをスキップし、既存の target/dist/lokutrans.exe と lokutrans-updater.exe を使う
    [switch]$SkipBuild,

    # ZIP 作成をスキップし、配布フォルダのみ作成する
    [switch]$SkipZip,

    # THIRD_PARTY_NOTICES を生成せず、既存のファイルを同梱する (MSI 作成直後の再利用向け)
    [switch]$SkipNotices
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')
. (Join-Path $PSScriptRoot '..\common\ui-frontend.ps1')

Invoke-ScriptMain {
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')
    . (Join-Path $PSScriptRoot '..\common\assert.ps1')
    . (Join-Path $PSScriptRoot '..\common\release-version.ps1')
    . (Join-Path $PSScriptRoot '..\common\cargo-target.ps1')
    . (Join-Path $PSScriptRoot '..\common\pdfium.ps1')
    . (Join-Path $PSScriptRoot '..\common\llama.ps1')
    . (Join-Path $PSScriptRoot '..\common\vc-openmp.ps1')

    $ExeName = 'lokutrans.exe'
    $UpdaterName = 'lokutrans-updater.exe'
    $PdfiumDllName = 'pdfium.dll'
    $LlamaDirName = 'llama'
    $MarkerName = 'portable'
    $LicenseName = 'LICENSE'
    $NoticesName = 'THIRD_PARTY_NOTICES'
    $ReadmeName = 'PORTABLE.txt'
    $DocsDirName = 'docs'

    # パスを削除する。失敗時は利用中プロセスの可能性を案内する
    function Remove-PathIfExists {
        [CmdletBinding()]
        param(
            [Parameter(Mandatory = $true)]
            [string]$Path,

            [Parameter(Mandatory = $true)]
            [string]$Label
        )

        if (-not (Test-Path -LiteralPath $Path)) {
            return
        }

        try {
            Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop
        } catch {
            throw @"
エラー: $Label を削除できませんでした: $Path
$($_.Exception.Message)

lokutrans.exe が起動中、またはエクスプローラー / 別プロセスがファイルを開いている可能性があります。
終了してから再実行してください。
"@
        }
    }

    # 配布フォルダを ZIP 化する
    function New-PortableZipArchive {
        [CmdletBinding()]
        param(
            [Parameter(Mandatory = $true)]
            [string]$SourceDirectory,

            [Parameter(Mandatory = $true)]
            [string]$DestinationZip
        )

        Add-Type -AssemblyName System.IO.Compression.FileSystem

        $tempZip = "$DestinationZip.tmp"
        Remove-PathIfExists -Path $tempZip -Label '一時 ZIP'
        Remove-PathIfExists -Path $DestinationZip -Label '既存 ZIP'

        try {
            [System.IO.Compression.ZipFile]::CreateFromDirectory(
                $SourceDirectory,
                $tempZip,
                [System.IO.Compression.CompressionLevel]::Optimal,
                $true
            )
            Move-Item -LiteralPath $tempZip -Destination $DestinationZip -Force
        } catch {
            Remove-PathIfExists -Path $tempZip -Label '一時 ZIP'
            throw @"
エラー: ZIP の作成に失敗しました: $DestinationZip
$($_.Exception.Message)

エクスプローラーで ZIP を開いていないか確認し、再実行してください。
"@
        }
    }

    Write-Host 'ポータブル配布物の作成を開始します...'
    Write-Host ''

    $cargoTargetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    Write-Host "Cargo target ディレクトリ: $cargoTargetDir"
    Write-Host ''

    $licenseSource = Join-Path $ProjectRoot $LicenseName
    if (-not (Test-Path -LiteralPath $licenseSource)) {
        throw "エラー: $LicenseName が見つかりません: $licenseSource"
    }

    # 同梱文書 (THIRD_PARTY_NOTICES と利用者向けドキュメント) を用意する
    $noticesSource = Join-Path $ProjectRoot $NoticesName
    if (-not $SkipNotices) {
        . (Join-Path $PSScriptRoot '..\common\generate-third-party-notices.ps1')
        Write-Host ''
    } else {
        Write-Host "$NoticesName の生成をスキップしました (-SkipNotices。既存のファイルを同梱します)"
        Write-Host ''
    }
    if (-not (Test-Path -LiteralPath $noticesSource)) {
        throw "エラー: $NoticesName が見つかりません: $noticesSource (-SkipNotices を外して生成してください)"
    }

    . (Join-Path $PSScriptRoot '..\common\build-user-docs.ps1')
    $userDocsSource = Invoke-UserDocsBuild -ProjectRoot $ProjectRoot
    Write-Host ''

    $version = Get-WorkspaceVersion -ProjectRoot $ProjectRoot
    $triple = Get-RustHostTriple
    $portableRoot = Join-Path $cargoTargetDir 'portable'
    New-Item -ItemType Directory -Path $portableRoot -Force | Out-Null

    if (-not $SkipBuild) {
        # 画面をビルド (build.rs が ui/dist を exe へ埋め込むため先に行う)
        Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
        Write-Host ''
        Write-Host "配布ビルドを実行中 (profile dist, $triple)..."
        cargo build --profile dist --locked -p lokutrans -p lokutrans-updater
        Assert-LastExitCode -CommandLabel 'cargo build --profile dist --locked -p lokutrans -p lokutrans-updater'
        Write-Host ''
    } else {
        Write-Host "配布ビルドをスキップしました (-SkipBuild, $triple)"
        Write-Host ''
    }

    $exeSource = Resolve-DistExecutable -ProjectRoot $ProjectRoot -FileName $ExeName
    Write-Host "使用する実行ファイル: $exeSource"
    $updaterSource = Resolve-DistExecutable -ProjectRoot $ProjectRoot -FileName $UpdaterName
    Write-Host "使用する更新プログラム: $updaterSource"
    Write-Host ''

    $packageName = "lokutrans-$version-$triple-portable"
    $stagingDir = Join-Path $portableRoot $packageName
    $stagingWorkDir = Join-Path $portableRoot "$packageName.building"
    $zipPath = Join-Path $portableRoot "$packageName.zip"

    Remove-PathIfExists -Path $stagingWorkDir -Label '作業用配布フォルダ'
    New-Item -ItemType Directory -Path $stagingWorkDir -Force | Out-Null

    Copy-Item -LiteralPath $exeSource -Destination (Join-Path $stagingWorkDir $ExeName) -Force
    # アプリ内の更新で使う。本体が %TEMP% へコピーして起動する
    Copy-Item -LiteralPath $updaterSource -Destination (Join-Path $stagingWorkDir $UpdaterName) -Force
    # PDF の翻訳で実行ファイルと同じフォルダから読み込む
    $pdfiumPackage = Get-PdfiumPackage -CargoTargetDir $cargoTargetDir -Triple $triple
    Copy-Item -LiteralPath (Join-Path $pdfiumPackage "bin\$PdfiumDllName") -Destination (Join-Path $stagingWorkDir $PdfiumDllName) -Force
    # Hy-MT3 の推論に使う llama-server.exe と DLL。実行ファイルの隣の llama\ から起動する
    $llamaPackage = Get-LlamaPackage -CargoTargetDir $cargoTargetDir -Triple $triple
    $llamaDest = Join-Path $stagingWorkDir $LlamaDirName
    New-Item -ItemType Directory -Path $llamaDest -Force | Out-Null
    foreach ($name in $LlamaRuntimeFiles) {
        Copy-Item -LiteralPath (Join-Path $llamaPackage $name) -Destination (Join-Path $llamaDest $name) -Force
    }
    # 翻訳エンジンの OpenMP ランタイム。Visual C++ 再頒布可能パッケージが無い PC でも起動できるようにする
    Copy-Item -LiteralPath (Get-VcOpenMpRuntime) -Destination (Join-Path $stagingWorkDir $VcOpenMpDllName) -Force
    Copy-Item -LiteralPath $licenseSource -Destination (Join-Path $stagingWorkDir $LicenseName) -Force
    Copy-Item -LiteralPath $noticesSource -Destination (Join-Path $stagingWorkDir $NoticesName) -Force
    Copy-Item -LiteralPath $userDocsSource -Destination (Join-Path $stagingWorkDir $DocsDirName) -Recurse -Force

    $markerPath = Join-Path $stagingWorkDir $MarkerName
    New-Item -ItemType File -Path $markerPath -Force | Out-Null

    $portableReadme = @"
Lokutrans ポータブル版
======================

このフォルダには ``portable`` マーカーが含まれます。
起動すると設定・ログ・モデルは同じフォルダ内の ``data\`` に保存されます。
更新の差し替えでは ``data\`` は上書きしません。

必要なもの:
- Windows (x64)

使い方:
1. このフォルダを任意の場所 (USB メモリなど) へ置く
2. lokutrans.exe を起動する (初回はトレイに常駐する)
3. 初めてその方向を訳すときに、Hugging Face からその方向のモデルを取得する

更新:
- 設定またはトレイメニューの「適用」から行う
- lokutrans-updater.exe は更新に使うため、lokutrans.exe と同じフォルダに置いたままにする (直接は起動しない)

注意:
- モデルは同梱しません。取得後の推論はオフラインです
- 使い方・データの場所・モデルの詳細は docs\index.html をブラウザで開いて参照してください
- アプリ本体のライセンス (MIT License) は LICENSE、第三者ソフトウェアのライセンスは THIRD_PARTY_NOTICES にあります
"@
    Set-Content -LiteralPath (Join-Path $stagingWorkDir $ReadmeName) -Value $portableReadme.TrimEnd() -Encoding utf8

    $requiredNames = @($ExeName, $UpdaterName, $PdfiumDllName, $VcOpenMpDllName, $MarkerName, $LicenseName, $NoticesName, $ReadmeName, "$DocsDirName\index.html") +
        @($LlamaRuntimeFiles | ForEach-Object { "$LlamaDirName\$_" })
    foreach ($name in $requiredNames) {
        $path = Join-Path $stagingWorkDir $name
        if (-not (Test-Path -LiteralPath $path)) {
            throw "エラー: 配布物に必要なファイルがありません: $path"
        }
    }

    $markerItem = Get-Item -LiteralPath (Join-Path $stagingWorkDir $MarkerName)
    if ($markerItem.PSIsContainer) {
        throw "エラー: $MarkerName がディレクトリになっています (ファイルである必要があります)"
    }

    try {
        Remove-PathIfExists -Path $stagingDir -Label '既存の配布フォルダ'
        Move-Item -LiteralPath $stagingWorkDir -Destination $stagingDir -Force -ErrorAction Stop
    } catch {
        throw @"
$($_.Exception.Message)

新しい配布物は一時フォルダにあります: $stagingWorkDir
既存フォルダ内の lokutrans.exe を終了してから再実行するか、一時フォルダを利用してください。
"@
    }

    Write-Host '配布フォルダを作成しました:'
    Write-Host "  $stagingDir"
    Write-Host ''

    if (-not $SkipZip) {
        Write-Host 'ZIP を作成しています...'
        New-PortableZipArchive -SourceDirectory $stagingDir -DestinationZip $zipPath
        Write-Host "作成しました: $zipPath"
        Write-Host ''
    } else {
        Write-Host 'ZIP 作成をスキップしました (-SkipZip)'
        Write-Host ''
    }

    Write-Host 'ポータブル配布物の作成が完了しました'
}
