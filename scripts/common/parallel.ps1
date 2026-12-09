# ========================================================================
# Script Name : parallel.ps1
# Description : 互いに独立な処理 (レーン) を別プロセスで並列実行する共通ラッパー (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'parallel.ps1')
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# レーンを並列に実行し、出力を `[レーン名] ` を付けて順次表示する
#
# 各レーンは別プロセスの PowerShell ジョブで動くため、環境変数やカレントディレクトリの変更は
# 他のレーンと呼び出し元に影響しない (起動時点の環境変数は引き継ぐ)。
# レーン内は上から順に実行し、最初の失敗でそのレーンを止める。
# 1 つのレーンが失敗しても他のレーンは最後まで実行し、全レーンの終了後に失敗したレーン名をまとめて報告する。
# 判定のため出力を行単位で中継するので、cargo の進捗バーと色は出ない
function Invoke-ParallelLanes {
    [CmdletBinding()]
    param(
        # 各要素は @{ Name = '表示名'; Script = { param(...) ... } }
        [Parameter(Mandatory = $true)]
        [hashtable[]]$Lanes,

        # 各レーンのスクリプトブロックへ渡す引数
        [object[]]$ArgumentList = @()
    )

    $root = (Get-Location).Path
    $entries = [System.Collections.Generic.List[object]]::new()

    $show = {
        param($Entry)
        foreach ($line in @(Receive-Job -Job $Entry.Job -ErrorAction SilentlyContinue)) {
            Write-Host "[$($Entry.Name)] $line"
        }
    }

    # Ctrl+C や例外で中断されても、起動済みのジョブを止めて削除する
    try {
        foreach ($lane in $Lanes) {
            $job = Start-Job -Name $lane.Name -ArgumentList $root, $lane.Script.ToString(), $ArgumentList -ScriptBlock {
                param($Root, $Code, $LaneArguments)
                Set-StrictMode -Version Latest
                $ErrorActionPreference = 'Stop'
                # ジョブは別プロセスのため、外部コマンドの UTF-8 出力を読めるよう出力を揃える
                # コンソールが無いホストでは設定できないため、失敗してもジョブは続行する
                try {
                    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
                } catch {
                    $null = $_
                }
                $OutputEncoding = [System.Text.UTF8Encoding]::new($false)
                Set-Location -LiteralPath $Root
                try {
                    & ([scriptblock]::Create($Code)) @LaneArguments *>&1 | ForEach-Object { "$_" }
                }
                catch {
                    "エラー: $($_.Exception.Message)"
                    throw
                }
            }
            $entries.Add([pscustomobject]@{ Name = $lane.Name; Job = $job })
        }

        while ($entries | Where-Object { $_.Job.State -in 'NotStarted', 'Running' }) {
            foreach ($entry in $entries) {
                & $show $entry
            }
            Start-Sleep -Milliseconds 200
        }
        foreach ($entry in $entries) {
            & $show $entry
        }

        $failed = @($entries | Where-Object { $_.Job.State -ne 'Completed' } | ForEach-Object { $_.Name })
        if ($failed.Count -gt 0) {
            throw "エラー: 並列チェックが失敗しました ($($failed -join ', '))"
        }
    }
    finally {
        foreach ($entry in $entries) {
            Stop-Job -Job $entry.Job -ErrorAction SilentlyContinue
            Remove-Job -Job $entry.Job -Force -ErrorAction SilentlyContinue
        }
    }
}
