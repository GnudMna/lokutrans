# ========================================================================
# Script Name : ui-frontend.ps1
# Description : 画面 (crates/lokutrans/ui/) の依存導入・ライセンス確認・型検査とビルド、整形検証・ESLint・Stylelint・テスト (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot '..\common\ui-frontend.ps1'); Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
#               整形検証・ESLint・Stylelint・テストは Invoke-UiFrontendBuild の後に Invoke-UiFrontendCheck -ProjectRoot $ProjectRoot
# Requires    : PowerShell 7.0+, Node.js 26 と npm
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

# ui/ の依存をロックファイルどおりに入れ、ライセンスを確かめてから ui/dist を作る
#
# cargo の build / clippy / test / doc / wix は build.rs で ui/dist を exe へ埋め込むため、その前に呼ぶ
function Invoke-UiFrontendBuild {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    if (-not (Get-Command npm -ErrorAction SilentlyContinue)) {
        throw @(
            'エラー: npm が見つかりません (画面のビルドに Node.js が要ります)',
            'インストール: https://nodejs.org/ から LTS 版'
        ) -join [Environment]::NewLine
    }

    $uiDir = Join-Path $ProjectRoot 'crates/lokutrans/ui'
    Push-Location -LiteralPath $uiDir
    try {
        # 依存をロックファイルどおりに入れる (package-lock.json の更新漏れもエラーにする)
        npm ci --no-audit --no-fund
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: npm ci が終了コード $LASTEXITCODE で失敗しました"
        }

        # deny.toml と同じ方針 (パーミッシブのみ) で npm 依存のライセンスを確かめる
        npm run --silent licenses
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: npm 依存のライセンス確認が終了コード $LASTEXITCODE で失敗しました"
        }

        # 型検査とビルド (ui/dist)
        npm run --silent build
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: npm run build が終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        Pop-Location
    }
}

# ui/ の整形検証・ESLint・Stylelint・テスト (node --test) を実行する
#
# Invoke-UiFrontendBuild の npm ci で入れた依存を使うため、その後に呼ぶ
function Invoke-UiFrontendCheck {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    $uiDir = Join-Path $ProjectRoot 'crates/lokutrans/ui'
    Push-Location -LiteralPath $uiDir
    try {
        # 整形を検証 (cargo fmt --check に相当。直すときは ui/ で npm run format)
        npm run --silent format:check
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の整形検証が終了コード $LASTEXITCODE で失敗しました (crates/lokutrans/ui/ で npm run format を実行してください)"
        }

        # 警告も失敗にする (package.json の lint が --max-warnings 0 を付ける)
        npm run --silent lint
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の ESLint が終了コード $LASTEXITCODE で失敗しました"
        }

        npm run --silent lint:css
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の Stylelint が終了コード $LASTEXITCODE で失敗しました"
        }

        npm run --silent test
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面のテストが終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        Pop-Location
    }
}
