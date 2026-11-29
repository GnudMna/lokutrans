# ========================================================================
# Script Name : cargo-target.ps1
# Description : Cargo の target ディレクトリとホスト triple の解決 (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'cargo-target.ps1')
# Requires    : PowerShell 7.0+, Rust / Cargo
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

# rustc の host triple を取得する
function Get-RustHostTriple {
    [CmdletBinding()]
    param()

    $output = & rustc -vV 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "エラー: rustc -vV が終了コード $LASTEXITCODE で失敗しました"
    }

    foreach ($line in $output) {
        if ($line -match '^host:\s+(.+)$') {
            return $Matches[1].Trim()
        }
    }

    throw 'エラー: rustc -vV から host triple を読み取れませんでした'
}

# Cargo の target ディレクトリを解決する
#
# 優先順位: 環境変数 CARGO_TARGET_DIR > Cargo の設定 (build.target-dir。親ディレクトリの
# .cargo/config.toml を含む) > {ProjectRoot}/target
#
# `cargo metadata` の JSON は UTF-8 で出力されるため、読む間だけコンソールの出力エンコーディングを
# UTF-8 にする (既定のコードページでは日本語パスが化ける)
function Get-CargoTargetDirectory {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
        return [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
    }

    $previousEncoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
        Push-Location -LiteralPath $ProjectRoot
        try {
            $json = & cargo metadata --no-deps --format-version 1 --offline 2>$null
            if ($LASTEXITCODE -eq 0 -and $json) {
                $directory = ($json | ConvertFrom-Json).target_directory
                if (-not [string]::IsNullOrWhiteSpace($directory)) {
                    return [System.IO.Path]::GetFullPath($directory)
                }
            }
        }
        finally {
            Pop-Location
        }
    }
    catch {
        Write-Verbose "cargo metadata で target ディレクトリを取得できませんでした: $_"
    }
    finally {
        [Console]::OutputEncoding = $previousEncoding
    }

    return Join-Path $ProjectRoot 'target'
}

# 配布プロファイル (`dist`) の実行ファイルパスを解決する
function Resolve-DistExecutable {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [string]$FileName = 'lokutrans.exe'
    )

    $targetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    $candidates = @(
        (Join-Path $targetDir "dist\$FileName"),
        (Join-Path $targetDir "dist\deps\$FileName")
    )

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) {
            return (Get-Item -LiteralPath $candidate).FullName
        }
    }

    $checked = ($candidates | ForEach-Object { "  - $_" }) -join [Environment]::NewLine
    throw @"
エラー: 実行ファイル ($FileName) が見つかりません。
探索した target ディレクトリ: $targetDir
確認した候補:
$checked

先に配布ビルド (cargo build --profile dist) を実行するか、-SkipBuild を外してください。
CARGO_TARGET_DIR を使っている場合は、ビルド時と同じ値がこのシェルにも設定されているか確認してください。
"@
}
