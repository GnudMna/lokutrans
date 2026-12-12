# ========================================================================
# Script Name : check.ps1
# Description : Windows用の品質チェックスクリプト
#               (fmt / ライセンス一致 / 表示の版 / deny / 画面のビルド・整形検証・ESLint・Stylelint・テスト /
#                Markdown / knip / pnpm audit / 画面の型の最新性 / clippy / test / doc)
# Usage       : ./check.ps1 [-Quick]
#               -Quick は基準ブランチ (origin/develop など) との差分に関係するレーンだけを実行する
#               (例: 画面のテストだけの変更なら Rust 側を省く)。基準が見つからない・差分が無い場合は全チェックを実行する。
#               PR 前・リリース前の最終確認は -Quick なしで行うこと
# Requires    : PowerShell 7.0+, cargo-deny, Node.js 26, pnpm
# ========================================================================

#requires -Version 7.0

param(
    [switch]$Quick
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
    . (Join-Path $PSScriptRoot '..\common\parallel.ps1')
    . (Join-Path $PSScriptRoot '..\common\changed-files.ps1')

    $runRust = $true
    $runNode = $true
    if ($Quick) {
        $changed = Get-ChangedFiles
        if ($null -eq $changed -or $changed.Count -eq 0) {
            Write-Host 'note: -Quick: 変更ファイルを判定できないため全チェックを実行します'
        } else {
            $plan = Get-QuickCheckPlan -Files $changed
            $runRust = $plan.Rust
            $runNode = $plan.Node
            Write-Host "-Quick: 変更 $($changed.Count) ファイル -> rust=$runRust node=$runNode"
        }
        Write-Host ''
    }

    # 品質チェックを開始(--locked で Cargo.lock の更新漏れもエラーにする)
    Write-Host '品質チェックを実行しています...'
    Write-Host ''

    # 画面をビルド (clippy / test / doc が build.rs で ui/dist を埋め込むため、レーンより先に行う)。
    # pnpm install はレーン内で走らせると node_modules を書き換えながら他のレーンが読むため、ここで済ませる
    Write-Host '画面 (crates/lokutrans/ui/) をビルド中...'
    Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
    Write-Host ''

    # 互いに依存しない処理をレーンに分けて並列に実行する (レーン内は直列で、最初の失敗で止まる)。
    # cargo のビルドは target ディレクトリのロックを取り合うため、画面の型・clippy・test・doc は 1 つの rust レーンにまとめる。
    # fmt・ライセンスの照合・cargo deny は target を使わない (deny は advisory DB の取得で待つ) ので別レーン (supply) に出す
    $commonDir = Join-Path $PSScriptRoot '..\common'
    $lanes = @()
    if ($runRust) {
        $lanes += @{
            Name   = 'supply'
            Script = {
                param($CommonDir, $ProjectRoot)

                Write-Host 'コード整形を検証中...'
                cargo fmt --check
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: cargo fmt --check が終了コード $LASTEXITCODE で失敗しました"
                }

                Write-Host 'check.ps1 のヘルパー (-Quick のレーン判定・並列実行) をテスト中...'
                pwsh -NoProfile -File (Join-Path $CommonDir '..\tests\check-helpers.tests.ps1')
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: check.ps1 のヘルパーのテストが終了コード $LASTEXITCODE で失敗しました"
                }

                Write-Host '許可ライセンスの一致を検証中...'
                . (Join-Path $CommonDir 'check-license-sync.ps1')

                Write-Host 'C / C++ ライブラリの表示の版を検証中...'
                . (Join-Path $CommonDir 'check-native-notices.ps1')

                Write-Host 'サプライチェーン監査を実行中...'
                . (Join-Path $CommonDir 'cargo-deny-check.ps1')
            }
        }
        $lanes += @{
            Name   = 'rust'
            Script = {
                param($CommonDir, $ProjectRoot)
                . (Join-Path $CommonDir 'ui-frontend.ps1')

                Write-Host '画面の型 (crates/lokutrans/ui/src/generated) の最新性を検証中...'
                Assert-UiGeneratedTypesCurrent -ProjectRoot $ProjectRoot

                Write-Host 'Clippy を実行中...'
                cargo clippy --all-targets --locked -- -D warnings
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: cargo clippy が終了コード $LASTEXITCODE で失敗しました"
                }

                Write-Host 'テストを実行中...'
                cargo test --all-targets --locked
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: cargo test が終了コード $LASTEXITCODE で失敗しました"
                }
                cargo test --doc --locked
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: cargo test --doc が終了コード $LASTEXITCODE で失敗しました"
                }

                # ドキュメントを生成(警告をエラーとして扱う)。レーンは別プロセスなので環境変数は戻さなくてよい
                Write-Host 'ドキュメントを生成中...'
                $env:RUSTDOCFLAGS = '-D warnings'
                cargo doc --no-deps --locked
                if ($LASTEXITCODE -ne 0) {
                    throw "エラー: cargo doc が終了コード $LASTEXITCODE で失敗しました"
                }
            }
        }
    }
    if ($runNode) {
        $lanes += @{
            Name   = 'node'
            Script = {
                param($CommonDir, $ProjectRoot)
                . (Join-Path $CommonDir 'ui-frontend.ps1')

                Write-Host '画面 (crates/lokutrans/ui/) の整形検証・ESLint・Stylelint・テストを実行中...'
                Invoke-UiFrontendCheck -ProjectRoot $ProjectRoot

                Write-Host 'Markdown・未使用コード (knip)・npm 依存の脆弱性を検証中...'
                Invoke-WorkspaceNodeCheck -ProjectRoot $ProjectRoot
            }
        }
    }

    if ($lanes.Count -gt 0) {
        Write-Host "並列に実行しています ($(($lanes | ForEach-Object { $_.Name }) -join ' / '))..."
        Write-Host ''
        Invoke-ParallelLanes -ArgumentList @($commonDir, $ProjectRoot) -Lanes $lanes
    }
    Write-Host ''

    # 完了メッセージを表示
    Write-Host 'すべてのチェックが完了しました'
}
