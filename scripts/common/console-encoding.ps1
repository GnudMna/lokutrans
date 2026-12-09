# ========================================================================
# Script Name : console-encoding.ps1
# Description : コンソールの出力エンコーディング (外部コマンドの出力の読み取りと、パイプで渡す文字列) を UTF-8 (BOM なし) に揃える。入力 ([Console]::InputEncoding) は変更しない(ドットソース用)
#               pwsh は既定でコンソールのコードページ (日本語環境では CP932) で外部コマンドの出力を読むため、
#               UTF-8 で出力する cargo / pnpm / node などの日本語が化ける。これを防ぐ
# Usage       : . (Join-Path $PSScriptRoot '..\common\console-encoding.ps1')
#               $previous = Set-Utf8ConsoleEncoding
#               try { ... } finally { Restore-ConsoleEncoding -Previous $previous }
# Requires    : PowerShell 7.0+
# ========================================================================

#requires -Version 7.0

# 入出力エンコーディングを UTF-8 にし、元の設定を返す
function Set-Utf8ConsoleEncoding {
    $previous = [pscustomobject]@{
        ConsoleOutput  = [Console]::OutputEncoding
        PipelineOutput = $global:OutputEncoding
    }

    $utf8 = [System.Text.UTF8Encoding]::new($false)
    try {
        [Console]::OutputEncoding = $utf8
    } catch {
        # コンソールが無いホスト (サービス・一部の CI) では設定できないため、そのまま続行する
        Write-Verbose "コンソールの出力エンコーディングを設定できませんでした: $($_.Exception.Message)"
    }
    $global:OutputEncoding = $utf8

    return $previous
}

# Set-Utf8ConsoleEncoding が返した設定へ戻す
function Restore-ConsoleEncoding {
    param(
        [Parameter(Mandatory = $true)]
        [psobject]$Previous
    )

    try {
        [Console]::OutputEncoding = $Previous.ConsoleOutput
    } catch {
        Write-Verbose "コンソールの出力エンコーディングを戻せませんでした: $($_.Exception.Message)"
    }
    $global:OutputEncoding = $Previous.PipelineOutput
}
