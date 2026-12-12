# ========================================================================
# Script Name : build-msi.ps1
# Description : Windows 向け MSI インストーラー作成スクリプト (cargo-wix)
# Usage       : ./build-msi.ps1 [-SkipBuild] [-SkipVerify]
# Requires    : PowerShell 7.0+, cargo-wix, WiX Toolset v3.14.1+, cargo-about, mdBook, Node.js 26, pnpm,
#               Visual Studio (C++ ワークロード。同梱する vcomp140.dll の取得元)
#
# 前提:
#   - cargo install cargo-wix --locked
#   - cargo install cargo-about --locked --features cli
#   - cargo install mdbook --locked --version <scripts/common/build-user-docs.ps1 の固定版>
#   - winget install WiXToolset.WiXToolset  (WiX v3。コード署名は不要)
#   - wix/main.wxs が存在すること (cargo wix init で生成)
#   - crates/lokutrans/Cargo.toml の culture = "ja-JP" でインストーラー UI を日本語化
#
# 出力:
#   target/wix/{パッケージ名}-{バージョン}-{アーキテクチャ}.msi
# ========================================================================

#requires -Version 7.0

[CmdletBinding()]
param(
    # ビルドをスキップし、既存の target/dist/*.exe から MSI のみ作成する
    [switch]$SkipBuild,

    # 作成後の MSI の検証 (verify-msi.ps1) を省く
    [switch]$SkipVerify
)

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ダブルクリック実行時の Enter 待ちヘルパーを読み込み
. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')
. (Join-Path $PSScriptRoot '..\common\ui-frontend.ps1')

Invoke-ScriptMain {
    # プロジェクトルートへ移動
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')
    . (Join-Path $PSScriptRoot '..\common\wix.ps1')
    . (Join-Path $PSScriptRoot '..\common\build-user-docs.ps1')
    . (Join-Path $PSScriptRoot '..\common\cargo-target.ps1')
    . (Join-Path $PSScriptRoot '..\common\vc-openmp.ps1')
    . (Join-Path $PSScriptRoot '..\common\llama.ps1')

    # WiX ソースの存在を確認 (crates/lokutrans/Cargo.toml の [package.metadata.wix] と対になる)
    $MainWxsPath = Join-Path $ProjectRoot 'wix\main.wxs'
    if (-not (Test-Path -LiteralPath $MainWxsPath)) {
        throw "エラー: wix\main.wxs が見つかりません。先に cargo wix init を実行してください。"
    }

    # MSI とポータブル版で同梱する llama.cpp のファイルがそろっているか確かめる
    Assert-LlamaWixComponent -MainWxsPath $MainWxsPath

    # 依存ツールを検証
    Assert-CargoWixInstalled
    Assert-WixToolsetInstalled
    Assert-MdBookInstalled

    # 同梱文書 (THIRD_PARTY_NOTICES と利用者向けドキュメント) を生成する
    . (Join-Path $PSScriptRoot '..\common\generate-third-party-notices.ps1')
    Write-Host ''

    $userDocsDir = Invoke-UserDocsBuild -ProjectRoot $ProjectRoot
    $cargoTargetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    $wixOutputDir = Join-Path $cargoTargetDir 'wix'
    $userDocsWxsPath = Join-Path $wixOutputDir 'user-docs.wxs'
    New-UserDocsWixFragment -DocsDir $userDocsDir -OutputPath $userDocsWxsPath
    Write-Host ''

    # wix/main.wxs の Component VcOpenMp が {target}\vcredist\ から vcomp140.dll を取り込む
    $vcredistDir = Join-Path $cargoTargetDir 'vcredist'
    New-Item -ItemType Directory -Path $vcredistDir -Force | Out-Null
    Copy-Item -LiteralPath (Get-VcOpenMpRuntime) -Destination (Join-Path $vcredistDir $VcOpenMpDllName) -Force

    Write-Host 'MSI インストーラーの作成を開始します...'
    Write-Host ''

    # cargo wix: WiX コンパイル/リンク (MSI 生成)
    # 実行ファイルは target/dist/ から取り込む (crates/lokutrans/Cargo.toml の [package.metadata.wix] profile = "dist")
    # cargo wix は本体のパッケージしかビルドしないため、更新プログラムを含めて先に自前でビルドし、--no-build を渡す
    # -p / -I wix/main.wxs: 本体のパッケージはリポジトリ直下に無いため、パッケージと WiX ソースを指定する。
    #   WiX ソース内の相対パス (LICENSE など) と locale はリポジトリ直下から解決する
    # -I: 利用者向けドキュメントの断片も追加する
    # --nocapture: WiX のメッセージを表示する
    $wixArgs = @('-p', 'lokutrans', '-I', 'wix/main.wxs', '-I', $userDocsWxsPath, '--nocapture', '--no-build')
    if (-not $SkipBuild) {
        # 画面をビルド (build.rs が ui/dist を exe へ埋め込むため先に行う)
        Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
        Write-Host ''

        cargo build --profile dist --locked -p lokutrans -p lokutrans-updater
        if ($LASTEXITCODE -ne 0) {
            throw @"
エラー: cargo build --profile dist --locked -p lokutrans -p lokutrans-updater が終了コード $LASTEXITCODE で失敗しました

上記の rustc / linker のメッセージを確認してください。

Rust 1.100 以上 (rust-toolchain.toml) と Visual Studio Build Tools (C++ ワークロード) が必要です。
"@
        }
        Write-Host ''
    }
    cargo wix @wixArgs

    if ($LASTEXITCODE -ne 0) {
        throw "エラー: cargo wix が終了コード $LASTEXITCODE で失敗しました"
    }

    # cargo-wix は Cargo の target 配下の wix へ出力する。見つからなければ署名漏れになるためここで止める
    $msi = @(Get-ChildItem -Path $wixOutputDir -Filter '*.msi' -File -ErrorAction SilentlyContinue)
    if ($msi.Count -eq 0) {
        throw "エラー: MSI が見つかりません: $wixOutputDir (CARGO_TARGET_DIR はビルド時と同じ値か確認してください)"
    }

    Write-Host ''
    Write-Host 'MSI の作成が完了しました:'
    Write-Host "  $wixOutputDir"

    # 同梱漏れ・版のずれ・アーキテクチャの誤りを配布前に止める
    if (-not $SkipVerify) {
        Write-Host ''
        . (Join-Path $PSScriptRoot '..\common\verify-msi.ps1')
        # 同じ版の別名の MSI が残っていても迷わないよう、今回 cargo wix が書き出した (最も新しい) MSI を渡す
        $builtMsi = $msi | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        Invoke-MsiPackageVerification -ProjectRoot $ProjectRoot -MsiPath $builtMsi.FullName -CompareNotices
    }
}
