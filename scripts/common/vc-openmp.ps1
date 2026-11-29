# ========================================================================
# Script Name : vc-openmp.ps1
# Description : 同梱する MSVC の OpenMP ランタイム (vcomp140.dll) の場所の解決 (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'vc-openmp.ps1')
# Requires    : PowerShell 7.0+, Visual Studio (C++ ワークロード)
#
# 翻訳エンジン (CTranslate2 / oneDNN) は MSVC の OpenMP でビルドされ、lokutrans.exe は vcomp140.dll を読み込む
# Visual C++ 再頒布可能パッケージが無い PC でも起動できるよう、実行ファイルの隣に同梱する
# 取得元は Visual Studio の再頒布用フォルダ (VC\Redist\MSVC\{版}\x64\Microsoft.VC*.OpenMP)
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

$VcOpenMpDllName = 'vcomp140.dll'

# 最新の MSVC 再頒布用フォルダにある x64 の vcomp140.dll を返す
#
# Microsoft の署名が有効でなければ失敗する
function Get-VcOpenMpRuntime {
    [CmdletBinding()]
    param()

    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) {
        throw 'エラー: vswhere.exe が見つかりません。Visual Studio (C++ ワークロード) をインストールしてください'
    }
    $installation = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ([string]::IsNullOrWhiteSpace($installation)) {
        throw 'エラー: C++ ワークロードを含む Visual Studio が見つかりません'
    }

    $redistRoot = Join-Path $installation 'VC\Redist\MSVC'
    $candidates = Get-ChildItem -LiteralPath $redistRoot -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d+(\.\d+)+$' } |
        Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object {
            # ワイルドカードのパスと -Filter を併用すると何も返らないため、OpenMP のフォルダを先に探す
            Get-ChildItem -LiteralPath (Join-Path $_.FullName 'x64') -Directory -Filter 'Microsoft.VC*.OpenMP' -ErrorAction SilentlyContinue |
                ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -Filter $VcOpenMpDllName -File }
        } |
        Select-Object -First 1
    if (-not $candidates) {
        throw "エラー: $redistRoot に x64 の $VcOpenMpDllName が見つかりません"
    }

    $signature = Get-AuthenticodeSignature -LiteralPath $candidates.FullName
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw "エラー: $($candidates.FullName) の署名を確認できません (Status=$($signature.Status))"
    }
    return $candidates.FullName
}
