# ========================================================================
# Script Name : rebuild-ui.ps1
# Description : Claude Code の Stop フック。画面 (crates/lokutrans/ui/) の変更が ui/dist より新しければ pnpm run build で作り直す
# Usage       : .claude/settings.json の hooks.Stop から呼ぶ (標準入力にフックの JSON を受け取る)
# Requires    : PowerShell 7.0+, Git, Node.js 26 と pnpm
# ========================================================================
#
# cargo の build / test / clippy は build.rs で ui/dist を埋め込むため、画面を直したまま作業を終えると
# 古い画面のまま動作確認やテストが進む。応答の終わりに作り直してその漏れを防ぐ
#
# - ビルドが失敗したら終了コード 2 で応答の終了を止め、エラーを Claude へ返す
# - 一度止めたあとの再実行 (stop_hook_active) では止めず、systemMessage で知らせるだけにする (無限ループを避ける)

#requires -Version 7.0

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Claude Code は出力を UTF-8 として読むため、コンソールの既定 (CP932) から切り替える
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$raw = [Console]::In.ReadToEnd()
$active = $false
try {
    $active = [bool]($raw | ConvertFrom-Json -ErrorAction Stop).stop_hook_active
} catch {
    $active = $raw -match '"stop_hook_active"\s*:\s*true'
}

$root = if ($env:CLAUDE_PROJECT_DIR) { $env:CLAUDE_PROJECT_DIR } else { (git rev-parse --show-toplevel) }
$uiDir = Join-Path $root 'crates/lokutrans/ui'

# ビルドの入力になる、変更中・未追跡のファイル (削除は対象外。dist との新旧を比べられないため)
# ソース・ページに加え、出力を変え得る依存 (package.json・ロックファイル) と型設定 (tsconfig*.json) も含める。
# ロックファイルは ui/ と、pnpm ワークスペースにした場合の直下の両方を見る (無いパスは git が無視する)
# -z で NUL 区切りにし、ASCII 以外のファイル名も引用符・8 進表記なしで受け取る。
# 名前の変更 (R) とコピー (C) は「新しいパス NUL 元のパス」の 2 要素になるため、元のパスを読み飛ばす
$buildInputs = @(
    'crates/lokutrans/ui/src',
    'crates/lokutrans/ui/index.html',
    'crates/lokutrans/ui/vite.config.ts',
    'crates/lokutrans/ui/package.json',
    'crates/lokutrans/ui/pnpm-lock.yaml',
    ':(glob)crates/lokutrans/ui/tsconfig*.json',
    'pnpm-lock.yaml'
)
$entries = @((git -C $root status --porcelain -z -uall -- @buildInputs | Out-String) -split "`0")
$changed = [System.Collections.Generic.List[string]]::new()
for ($i = 0; $i -lt $entries.Count; $i++) {
    $entry = $entries[$i]
    if ($entry.Length -lt 4) {
        continue
    }
    $status = $entry.Substring(0, 2)
    if ($status[0] -in 'R', 'C') {
        $i++
    }
    if ($status.Contains('D')) {
        continue
    }
    $path = Join-Path $root $entry.Substring(3)
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        $changed.Add($path)
    }
}
if ($changed.Count -eq 0) {
    exit 0
}

# 変更が ui/dist より古ければ、すでに作り直し済み
$distIndex = Join-Path $uiDir 'dist/index.html'
if (Test-Path -LiteralPath $distIndex) {
    $distTime = (Get-Item -LiteralPath $distIndex).LastWriteTimeUtc
    $newer = @($changed | Where-Object { (Get-Item -LiteralPath $_).LastWriteTimeUtc -gt $distTime })
    if ($newer.Count -eq 0) {
        exit 0
    }
}

if (-not (Test-Path -LiteralPath (Join-Path $uiDir 'node_modules'))) {
    @{ systemMessage = '画面の依存が未導入のため ui/dist を作り直していません (crates/lokutrans/ui/ で pnpm install --frozen-lockfile)' } |
        ConvertTo-Json -Compress
    exit 0
}

Push-Location -LiteralPath $uiDir
try {
    $out = pnpm run --silent build 2>&1 | Out-String
    $code = $LASTEXITCODE
} finally {
    Pop-Location
}
if ($code -eq 0) {
    exit 0
}

if ($active) {
    @{ systemMessage = ('画面のビルドエラーが残っています:' + [Environment]::NewLine + $out) } | ConvertTo-Json -Compress
    exit 0
}
[Console]::Error.WriteLine('画面 (crates/lokutrans/ui/) の pnpm run build が失敗しました:' + [Environment]::NewLine + $out)
exit 2
