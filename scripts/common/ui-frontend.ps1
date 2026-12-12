# ========================================================================
# Script Name : ui-frontend.ps1
# Description : 画面 (crates/lokutrans/ui/) の依存導入・ライセンス確認・型検査とビルド、整形検証・ESLint・Stylelint・テスト、
#               画面の型 (src/generated) の最新性、リポジトリ全体の Markdown・未使用コード・依存の監査 (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot '..\common\ui-frontend.ps1'); Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
#               整形検証・ESLint・Stylelint・テストは Invoke-UiFrontendBuild の後に Invoke-UiFrontendCheck -ProjectRoot $ProjectRoot
#               Markdown・knip・pnpm audit は Invoke-UiFrontendBuild の後に Invoke-WorkspaceNodeCheck -ProjectRoot $ProjectRoot
#               画面の型の最新性は Assert-UiGeneratedTypesCurrent -ProjectRoot $ProjectRoot (cargo を使う)
# Requires    : PowerShell 7.0+, Node.js 26 と pnpm
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

# ワークスペース (リポジトリ直下と ui/) の依存をロックファイルどおりに入れ、ライセンスを確かめてから ui/dist を作る
#
# cargo の build / clippy / test / doc / wix は build.rs で ui/dist を exe へ埋め込むため、その前に呼ぶ
function Invoke-UiFrontendBuild {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    if (-not (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        throw @(
            'エラー: pnpm が見つかりません (画面のビルドに Node.js と pnpm が要ります)',
            'インストール: corepack enable pnpm、または https://pnpm.io/installation'
        ) -join [Environment]::NewLine
    }

    # ワークスペース全体の依存をロックファイルどおりに入れる (直下の pnpm-lock.yaml の更新漏れもエラーにする)
    Push-Location -LiteralPath $ProjectRoot
    try {
        pnpm install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: pnpm install が終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        Pop-Location
    }

    $uiDir = Join-Path $ProjectRoot 'crates/lokutrans/ui'
    Push-Location -LiteralPath $uiDir
    try {
        # deny.toml と同じ方針 (パーミッシブのみ) で npm 依存のライセンスを確かめる
        pnpm run --silent licenses
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: npm 依存のライセンス確認が終了コード $LASTEXITCODE で失敗しました"
        }

        # 型検査とビルド (ui/dist)
        pnpm run --silent build
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: pnpm run build が終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        Pop-Location
    }
}

# ui/ の整形検証・ESLint・Stylelint・テスト (node --test) を実行する
#
# Invoke-UiFrontendBuild の pnpm install で入れた依存を使うため、その後に呼ぶ
function Invoke-UiFrontendCheck {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    $uiDir = Join-Path $ProjectRoot 'crates/lokutrans/ui'
    Push-Location -LiteralPath $uiDir
    try {
        # 整形を検証 (cargo fmt --check に相当。直すときは ui/ で pnpm run format)
        pnpm run --silent format:check
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の整形検証が終了コード $LASTEXITCODE で失敗しました (crates/lokutrans/ui/ で pnpm run format を実行してください)"
        }

        # 警告も失敗にする (package.json の lint が --max-warnings 0 を付ける)
        pnpm run --silent lint
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の ESLint が終了コード $LASTEXITCODE で失敗しました"
        }

        pnpm run --silent lint:css
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の Stylelint が終了コード $LASTEXITCODE で失敗しました"
        }

        pnpm run --silent test
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面のテストが終了コード $LASTEXITCODE で失敗しました"
        }
    } finally {
        Pop-Location
    }
}

# リポジトリ全体の Markdown の書式 (markdownlint)・未使用の export と依存 (knip)・npm 依存の脆弱性 (pnpm audit) を確かめる
#
# Invoke-UiFrontendBuild の pnpm install で入れた依存を使うため、その後に呼ぶ
function Invoke-WorkspaceNodeCheck {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    Push-Location -LiteralPath $ProjectRoot
    try {
        pnpm run --silent lint:md
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: markdownlint が終了コード $LASTEXITCODE で失敗しました (直下で pnpm run lint:md:fix を実行し、残りは手で直してください)"
        }

        pnpm run --silent knip
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: knip (未使用の export・依存) が終了コード $LASTEXITCODE で失敗しました"
        }

        # high 以上で失敗にする (low / moderate は表示だけ)
        pnpm run --silent audit:deps
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: pnpm audit が終了コード $LASTEXITCODE で失敗しました (high 以上の脆弱性があります)"
        }
    } finally {
        Pop-Location
    }
}

# 画面の型 (crates/lokutrans/ui/src/generated) を Rust から書き出し直し、内容が変わらないことを確かめる
#
# 書き出しは一時フォルダへ行い (環境変数 TS_RS_EXPORT_DIR で .cargo/config.toml の [env] を上書きする)、
# 比べ終えるまで src/generated には触れない。check.ps1 の node レーンが並列に型を読むため。
# 差分があれば src/generated を書き出した内容へ置き換えて失敗にする (生成されなくなった古いファイルも消える。差分を確かめてコミットする)
function Assert-UiGeneratedTypesCurrent {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    $generatedDir = Join-Path $ProjectRoot 'crates/lokutrans/ui/src/generated'
    $exportDir = Join-Path ([System.IO.Path]::GetTempPath()) ('lokutrans-generated-' + [guid]::NewGuid())
    $getHashes = {
        param($Dir)
        Get-ChildItem -LiteralPath $Dir -File -Recurse |
            Sort-Object FullName |
            ForEach-Object { '{0} {1}' -f $_.FullName.Substring($Dir.Length), (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
    }

    $null = New-Item -ItemType Directory -Path $exportDir -Force
    $previousExportDir = $env:TS_RS_EXPORT_DIR
    try {
        $env:TS_RS_EXPORT_DIR = $exportDir
        cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings --locked
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: 画面の型の書き出しが終了コード $LASTEXITCODE で失敗しました"
        }
        if (-not (Get-ChildItem -LiteralPath $exportDir -File -Recurse)) {
            throw "エラー: 画面の型が書き出されませんでした ($exportDir)"
        }

        $before = (& $getHashes $generatedDir) -join "`n"
        $after = (& $getHashes $exportDir) -join "`n"
        if ($before -ne $after) {
            Get-ChildItem -LiteralPath $generatedDir -File -Recurse | Remove-Item -Force
            Get-ChildItem -LiteralPath $exportDir | Copy-Item -Destination $generatedDir -Recurse -Force
            throw 'エラー: crates/lokutrans/ui/src/generated が Rust の型と一致しませんでした。書き出し直したので、差分を確認してコミットしてください'
        }
    } finally {
        if ($null -eq $previousExportDir) {
            Remove-Item Env:TS_RS_EXPORT_DIR -ErrorAction SilentlyContinue
        } else {
            $env:TS_RS_EXPORT_DIR = $previousExportDir
        }
        Remove-Item -LiteralPath $exportDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
