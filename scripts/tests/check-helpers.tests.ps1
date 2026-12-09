# ========================================================================
# Script Name : check-helpers.tests.ps1
# Description : check.ps1 が使うヘルパー (-Quick のレーン判定・レーンの並列実行) のテスト
# Usage       : pwsh -NoProfile -File scripts/tests/check-helpers.tests.ps1 (check.ps1 の supply レーンも実行する)
# Requires    : PowerShell 7.0+
# ========================================================================
#
# 依存を増やさないよう Pester は使わず、失敗を集めて最後に終了コード 1 で返す

#requires -Version 7.0

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot '..\common\console-encoding.ps1')
# 単独で実行されるため、出力を UTF-8 にして日本語の化けを防ぐ (プロセスごと終わるので戻さない)
$null = Set-Utf8ConsoleEncoding
. (Join-Path $PSScriptRoot '..\common\changed-files.ps1')
. (Join-Path $PSScriptRoot '..\common\parallel.ps1')

$script:Failures = [System.Collections.Generic.List[string]]::new()

# 条件が成り立たなければ失敗として記録する
function Assert-That {
    param(
        [Parameter(Mandatory = $true)]
        [bool]$Condition,

        [Parameter(Mandatory = $true)]
        [string]$Message
    )

    if (-not $Condition) {
        $script:Failures.Add($Message)
    }
}

# ======================================================================
# Get-QuickCheckPlan
# ======================================================================

# 変更ファイル → 期待するレーン (Rust / Node)。正規表現の分岐ごとに 1 件以上置く
$planCases = @(
    # Rust だけに効く
    @{ Files = @('crates/lokutrans/src/engine/detect.rs'); Rust = $true; Node = $false }
    @{ Files = @('crates/lokutrans/build.rs'); Rust = $true; Node = $false }
    @{ Files = @('Cargo.toml'); Rust = $true; Node = $false }
    @{ Files = @('Cargo.lock'); Rust = $true; Node = $false }
    @{ Files = @('crates/lokutrans-updater/Cargo.toml'); Rust = $true; Node = $false }
    @{ Files = @('deny.toml'); Rust = $true; Node = $false }
    @{ Files = @('clippy.toml'); Rust = $true; Node = $false }
    @{ Files = @('rustfmt.toml'); Rust = $true; Node = $false }
    @{ Files = @('about.toml'); Rust = $true; Node = $false }
    @{ Files = @('rust-toolchain.toml'); Rust = $true; Node = $false }
    @{ Files = @('.cargo/config.toml'); Rust = $true; Node = $false }
    # Windows の区切り文字でも同じ判定になる
    @{ Files = @('crates\lokutrans\src\lib.rs'); Rust = $true; Node = $false }
    # npm だけに効く
    @{ Files = @('package.json'); Rust = $false; Node = $true }
    @{ Files = @('pnpm-lock.yaml'); Rust = $false; Node = $true }
    @{ Files = @('pnpm-workspace.yaml'); Rust = $false; Node = $true }
    @{ Files = @('knip.json'); Rust = $false; Node = $true }
    @{ Files = @('.markdownlint-cli2.jsonc'); Rust = $false; Node = $true }
    @{ Files = @('.npmrc'); Rust = $false; Node = $true }
    @{ Files = @('.node-version'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/package.json'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/eslint.config.js'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/stylelint.config.js'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/.prettierrc.json'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/.prettierignore'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/tsconfig.node.json'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/scripts/check-licenses.mjs'); Rust = $false; Node = $true }
    @{ Files = @('crates/lokutrans/ui/test/main.test.ts'); Rust = $false; Node = $true }
    # 両方に効く (Rust のテストが読む見本・exe へ埋め込む画面・cargo test が確かめる文書・スクリプト)
    @{ Files = @('crates/lokutrans/ui/test/fixtures/ipc-messages.json'); Rust = $true; Node = $true }
    @{ Files = @('crates/lokutrans/ui/src/main.ts'); Rust = $true; Node = $true }
    @{ Files = @('crates/lokutrans/ui/index.html'); Rust = $true; Node = $true }
    @{ Files = @('crates/lokutrans/ui/vite.config.ts'); Rust = $true; Node = $true }
    @{ Files = @('docs/dev/architecture.md'); Rust = $true; Node = $true }
    @{ Files = @('scripts/windows/check.ps1'); Rust = $true; Node = $true }
    # 名前の一部だけが一致するファイルは絞り込まない
    @{ Files = @('docs/Cargo.toml.md'); Rust = $true; Node = $true }
    @{ Files = @('crates/lokutrans/ui/package.json.bak'); Rust = $true; Node = $true }
    # 混在は和になる
    @{ Files = @('crates/lokutrans/src/lib.rs', 'knip.json'); Rust = $true; Node = $true }
    # 変更なしはどちらも $false (呼び出し側が全チェックへ戻す)
    @{ Files = @(); Rust = $false; Node = $false }
)

foreach ($case in $planCases) {
    $plan = Get-QuickCheckPlan -Files $case.Files
    $label = if ($case.Files.Count -eq 0) { '(変更なし)' } else { $case.Files -join ', ' }
    Assert-That ($plan.Rust -eq $case.Rust) "Get-QuickCheckPlan [$label]: Rust が $($plan.Rust) (期待: $($case.Rust))"
    Assert-That ($plan.Node -eq $case.Node) "Get-QuickCheckPlan [$label]: Node が $($plan.Node) (期待: $($case.Node))"
}

# ======================================================================
# Invoke-ParallelLanes
# ======================================================================

$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ('lokutrans-parallel-test-' + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $workDir -Force
try {
    # 成功するレーンはすべて最後まで実行し、引数を受け取る
    $okLanes = @(
        @{ Name = 'a'; Script = { param($Dir, $Value) Set-Content -LiteralPath (Join-Path $Dir 'a.txt') -Value "a-$Value" } }
        @{ Name = 'b'; Script = { param($Dir, $Value) Set-Content -LiteralPath (Join-Path $Dir 'b.txt') -Value "b-$Value" } }
    )
    $threw = $false
    try {
        Invoke-ParallelLanes -Lanes $okLanes -ArgumentList @($workDir, 'x') 6> $null
    } catch {
        $threw = $true
    }
    Assert-That (-not $threw) 'Invoke-ParallelLanes: 成功するレーンだけなら例外を投げないこと'
    foreach ($name in 'a', 'b') {
        $path = Join-Path $workDir "$name.txt"
        $content = if (Test-Path -LiteralPath $path) { (Get-Content -LiteralPath $path -Raw).Trim() } else { '' }
        Assert-That ($content -eq "$name-x") "Invoke-ParallelLanes: レーン $name が引数を受けて実行されること (内容: '$content')"
    }

    # 失敗したレーンがあっても他のレーンは最後まで実行し、失敗したレーン名をまとめて報告する
    # レーン内は最初の失敗で止まる
    $mixedLanes = @(
        @{ Name = 'bad'; Script = { param($Dir) throw 'わざと失敗'; Set-Content -LiteralPath (Join-Path $Dir 'after-throw.txt') -Value 'x' } }
        @{ Name = 'good'; Script = { param($Dir) Start-Sleep -Milliseconds 300; Set-Content -LiteralPath (Join-Path $Dir 'good.txt') -Value 'ok' } }
        @{ Name = 'native'; Script = { param($Dir) pwsh -NoProfile -Command 'exit 3'; if ($LASTEXITCODE -ne 0) { throw "終了コード $LASTEXITCODE" } } }
    )
    $message = ''
    try {
        Invoke-ParallelLanes -Lanes $mixedLanes -ArgumentList @($workDir) 6> $null
    } catch {
        $message = $_.Exception.Message
    }
    Assert-That ($message -match 'bad') "Invoke-ParallelLanes: 失敗したレーン名 (bad) を報告すること (メッセージ: '$message')"
    Assert-That ($message -match 'native') "Invoke-ParallelLanes: 外部コマンドの失敗で止めたレーン名 (native) を報告すること (メッセージ: '$message')"
    Assert-That ($message -notmatch 'good') "Invoke-ParallelLanes: 成功したレーン名 (good) を報告しないこと (メッセージ: '$message')"
    Assert-That (Test-Path -LiteralPath (Join-Path $workDir 'good.txt')) 'Invoke-ParallelLanes: 他のレーンが失敗しても成功するレーンは最後まで実行すること'
    Assert-That (-not (Test-Path -LiteralPath (Join-Path $workDir 'after-throw.txt'))) 'Invoke-ParallelLanes: レーン内は最初の失敗で止まること'

    # 終了後にジョブを残さない
    Assert-That (@(Get-Job | Where-Object { $_.Name -in 'a', 'b', 'bad', 'good', 'native' }).Count -eq 0) 'Invoke-ParallelLanes: 終了後にジョブを削除すること'
} finally {
    Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
}

# ======================================================================
# 結果
# ======================================================================

if ($script:Failures.Count -gt 0) {
    foreach ($failure in $script:Failures) {
        [Console]::Error.WriteLine("失敗: $failure")
    }
    [Console]::Error.WriteLine("check.ps1 のヘルパーのテスト: $($script:Failures.Count) 件失敗")
    exit 1
}
Write-Host "check.ps1 のヘルパーのテスト: すべて成功 ($($planCases.Count) 件のレーン判定と並列実行)"
