# ========================================================================
# Script Name : check.ps1
# Description : Windows用の品質チェックスクリプト(fmt / 画面のビルド・整形検証・ESLint・テスト / 画面の型の最新性 / clippy / ライセンス一致 / 表示の版 / deny / test / doc)
# Usage       : ./check.ps1
# Requires    : PowerShell 7.0+, cargo-deny, Node.js 26, pnpm
# ========================================================================

#requires -Version 7.0

# シェルオプションを設定(エラー時に即終了)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ダブルクリック実行時の Enter 待ちヘルパーを読み込み
. (Join-Path $PSScriptRoot '..\common\wait-if-double-clicked.ps1')
. (Join-Path $PSScriptRoot '..\common\ui-frontend.ps1')

Invoke-ScriptMain {
    # プロジェクトルートへ移動
    . (Join-Path $PSScriptRoot '..\common\cd-project-root.ps1')

    # 品質チェックを開始(--locked で Cargo.lock の更新漏れもエラーにする)
    Write-Host '品質チェックを実行しています...'
    Write-Host ''

    # コード整形を検証
    Write-Host 'コード整形を検証中...'
    cargo fmt --check
    if ($LASTEXITCODE -ne 0) {
        throw "エラー: cargo fmt --check が終了コード $LASTEXITCODE で失敗しました"
    }
    Write-Host ''

    # 画面をビルド (clippy / test / doc が build.rs で ui/dist を埋め込むため先に行う)
    Write-Host '画面 (crates/lokutrans/ui/) をビルド中...'
    Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
    Write-Host ''

    # 画面の ESLint とテスト
    Write-Host '画面 (crates/lokutrans/ui/) の整形検証・ESLint・テストを実行中...'
    Invoke-UiFrontendCheck -ProjectRoot $ProjectRoot
    Write-Host ''

    # 画面の型を Rust から再生成し、書き出し前と内容が変わらないか検証
    Write-Host '画面の型 (crates/lokutrans/ui/src/generated) の最新性を検証中...'
    $generatedDir = Join-Path $ProjectRoot 'crates/lokutrans/ui/src/generated'
    $getGeneratedHash = {
        Get-ChildItem -Path $generatedDir -File -Recurse |
            Sort-Object FullName |
            ForEach-Object { '{0} {1}' -f $_.Name, (Get-FileHash -Path $_.FullName -Algorithm SHA256).Hash }
    }
    $generatedBefore = (& $getGeneratedHash) -join "`n"
    # 生成されなくなった古いファイルを見逃さないよう、書き出し前に全て消す
    # (書き出しが失敗したときは退避した内容へ戻す)
    $generatedBackup = Join-Path ([System.IO.Path]::GetTempPath()) ('lokutrans-generated-' + [guid]::NewGuid())
    Copy-Item -Path $generatedDir -Destination $generatedBackup -Recurse
    try {
        Get-ChildItem -Path $generatedDir -File -Recurse | Remove-Item -Force
        cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings --locked
        $exportExitCode = $LASTEXITCODE
        if ($exportExitCode -ne 0) {
            Get-ChildItem -Path $generatedDir -File -Recurse | Remove-Item -Force
            Copy-Item -Path (Join-Path $generatedBackup '*') -Destination $generatedDir -Recurse -Force
            throw "エラー: 画面の型の書き出しが終了コード $exportExitCode で失敗しました"
        }
    }
    finally {
        Remove-Item -Path $generatedBackup -Recurse -Force -ErrorAction SilentlyContinue
    }
    $generatedAfter = (& $getGeneratedHash) -join "`n"
    if ($generatedBefore -ne $generatedAfter) {
        throw 'エラー: crates/lokutrans/ui/src/generated が Rust の型と一致しませんでした。書き出し直したので、差分を確認してコミットしてください'
    }
    Write-Host ''

    # Clippy を実行
    Write-Host 'Clippy を実行中...'
    cargo clippy --all-targets --locked -- -D warnings
    if ($LASTEXITCODE -ne 0) {
        throw "エラー: cargo clippy が終了コード $LASTEXITCODE で失敗しました"
    }
    Write-Host ''

    # 許可ライセンスの一致を検証
    Write-Host '許可ライセンスの一致を検証中...'
    . (Join-Path $PSScriptRoot '..\common\check-license-sync.ps1')
    Write-Host ''

    # C / C++ ライブラリの表示の版を検証
    Write-Host 'C / C++ ライブラリの表示の版を検証中...'
    . (Join-Path $PSScriptRoot '..\common\check-native-notices.ps1')
    Write-Host ''

    # サプライチェーン監査を実行
    Write-Host 'サプライチェーン監査を実行中...'
    . (Join-Path $PSScriptRoot '..\common\cargo-deny-check.ps1')
    Write-Host ''

    # テストを実行
    Write-Host 'テストを実行中...'
    cargo test --all-targets --locked
    if ($LASTEXITCODE -ne 0) {
        throw "エラー: cargo test が終了コード $LASTEXITCODE で失敗しました"
    }

    cargo test --doc --locked
    if ($LASTEXITCODE -ne 0) {
        throw "エラー: cargo test --doc が終了コード $LASTEXITCODE で失敗しました"
    }
    Write-Host ''

    # ドキュメントを生成(警告をエラーとして扱う)
    Write-Host 'ドキュメントを生成中...'
    $previousRustdocFlags = $env:RUSTDOCFLAGS
    $env:RUSTDOCFLAGS = '-D warnings'
    try {
        cargo doc --no-deps --locked
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: cargo doc が終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        if ($null -eq $previousRustdocFlags) {
            Remove-Item Env:RUSTDOCFLAGS -ErrorAction SilentlyContinue
        } else {
            $env:RUSTDOCFLAGS = $previousRustdocFlags
        }
    }
    Write-Host ''

    # 完了メッセージを表示
    Write-Host 'すべてのチェックが完了しました'
}
