# ========================================================================
# Script Name : changed-files.ps1
# Description : 変更ファイルから品質チェックの対象 (rust / node) を判定する (ドットソース用。check.ps1 -Quick が使う)
# Usage       : . (Join-Path $PSScriptRoot 'changed-files.ps1')
# Requires    : PowerShell 7.0+, Git
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# 比較の基準にするブランチ (先に見つかったもの)。develop から切る運用のため develop を優先する
$script:QuickBaseCandidates = @(
    'origin/develop', 'github/develop', 'develop', 'origin/main', 'github/main', 'main'
)

# 基準ブランチとの分岐点以降に変更されたファイル (コミット済み + 作業ツリー + 未追跡) を返す
#
# 基準が見つからない・git が失敗した場合は $null を返す (呼び出し側は全チェックにする)
function Get-ChangedFiles {
    [CmdletBinding()]
    param()

    $base = $null
    foreach ($candidate in $script:QuickBaseCandidates) {
        git rev-parse --verify --quiet "$candidate^{commit}" *> $null
        if ($LASTEXITCODE -eq 0) {
            $base = $candidate
            break
        }
    }
    if (-not $base) {
        return $null
    }

    $mergeBase = git merge-base HEAD $base 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $mergeBase) {
        return $null
    }

    $committed = @(git diff --name-only $mergeBase HEAD)
    if ($LASTEXITCODE -ne 0) { return $null }
    $working = @(git diff --name-only HEAD)
    if ($LASTEXITCODE -ne 0) { return $null }
    $untracked = @(git ls-files --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { return $null }

    return @($committed + $working + $untracked | Where-Object { $_ } | Sort-Object -Unique)
}

# 変更ファイルから実行すべきレーンを判定する
#
# 既知の 2 種類だけを絞り込み、どちらにも当たらないファイルは全レーンにする (迷うときは実行する側に倒す)。
# - Rust だけに効くファイル (.rs・Cargo.*・clippy.toml など): node レーンは結果が変わらない
# - node だけに効くファイル (ESLint・knip などの設定、画面のテスト): Rust レーンは結果が変わらない
# 画面のソース (ui/src・index.html) は build.rs が exe へ埋め込み、Rust のテストも読むため全レーンにする。
# Markdown は cargo test が docs/dev/architecture.md のパスを確かめるため全レーンにする。
# 変更が無い (空) 場合はすべて $false になる。呼び出し側が全チェックへ戻す
function Get-QuickCheckPlan {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [AllowEmptyCollection()]
        [string[]]$Files
    )

    $rustOnlyPattern = '(\.rs|^Cargo\.(toml|lock)|/Cargo\.toml|^deny\.toml|^clippy\.toml|^rustfmt\.toml|^about\.toml|^rust-toolchain\.toml|^\.cargo/.*)$'
    $nodeOnlyPattern = '^(package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml|knip\.json|\.markdownlint-cli2\.jsonc|\.npmrc|\.node-version|crates/lokutrans/ui/(package\.json|eslint\.config\.js|stylelint\.config\.js|\.prettier(rc\.json|ignore)|tsconfig[^/]*\.json|scripts/.*|test/(?!fixtures/).*))$'

    $rust = $false
    $node = $false
    foreach ($file in $Files) {
        $path = $file.Replace('\', '/')
        if ($path -match $rustOnlyPattern) {
            $rust = $true
        }
        elseif ($path -match $nodeOnlyPattern) {
            $node = $true
        }
        else {
            $rust = $true
            $node = $true
        }
    }

    return [pscustomobject]@{ Rust = $rust; Node = $node }
}
