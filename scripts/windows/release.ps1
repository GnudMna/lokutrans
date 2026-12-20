# ========================================================================
# Script Name : release.ps1
# Description : リリース手順を一括実行する (バージョン更新 / CHANGELOG / 品質チェック / 実モデル検証 / Git / MSI / ポータブル ZIP)
# Usage       : git checkout -b release/v0.1.0
#               ./release.ps1 -Version 0.1.0
#               ./release.ps1 -Bump Patch -DryRun
# Requires    : PowerShell 7.0+, Git, Node.js 26, pnpm
#
# 前提:
#   - MSI / ポータブル ZIP を作る場合は環境変数 LOKUTRANS_SIGNING_KEY に更新署名用 minisign 秘密鍵のパスを設定すること
#     (keys/update-signing/*.pub に対応する公開鍵があり、minisign コマンドが使えること)
#   - MSI / ポータブル ZIP を作る場合は cargo-about と mdBook が使えること (同梱文書の生成)
#   - FuguMT と quickmt の日英・英日のモデルと Hy-MT3 のモデルを取得済みであること (実モデルでの用語集検証 glossary_model を必須で実行する。スキップ不可)
#   - release/v{version} ブランチ上で実行すること (ブランチ名と更新バージョンが一致必須)
#   - Git タグは Gitea 上で付与する (本スクリプトでは作成しない)
#
# 途中で失敗した場合:
#   - 原因を直し、同じブランチで同じ -Version を指定して再実行する (更新済みのファイルとコミットは引き継ぐ)
#   - 署名だけが失敗した場合は sign-release.ps1 で署名のみやり直せる
#
# オプション:
#   -Bump Patch|Minor|Major   現在のバージョンから SemVer インクリメント
#   -Version x.y.z             明示的な新バージョン指定 (-Bump と排他)
#   -Date yyyy-MM-dd           リリース日 (既定: 本日)
#   -DryRun                    変更内容を表示するのみ
#   -SkipCheck                 check.ps1 (fmt / clippy / deny / test / doc) をスキップ
#   -SkipMsi                   build-msi.ps1 をスキップ
#   -SkipPortable              build-portable.ps1 をスキップ
#   -NoCommit                  Git コミットを作成しない
#   -AllowDirty                未コミット変更があっても続行する
# ========================================================================

#requires -Version 7.0

[CmdletBinding()]
param(
    [string]$Version,

    [ValidateSet('Patch', 'Minor', 'Major')]
    [string]$Bump,

    [string]$Date = (Get-Date -Format 'yyyy-MM-dd'),

    [switch]$DryRun,
    [switch]$SkipCheck,
    [switch]$SkipMsi,
    [switch]$SkipPortable,
    [switch]$NoCommit,
    [switch]$AllowDirty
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
    . (Join-Path $PSScriptRoot '..\common\release-version.ps1')
    . (Join-Path $PSScriptRoot '..\common\update-signing.ps1')
    . (Join-Path $PSScriptRoot '..\common\cargo-target.ps1')
    . (Join-Path $PSScriptRoot '..\common\llama.ps1')

    if ($Date -notmatch '^\d{4}-\d{2}-\d{2}$') {
        throw "エラー: -Date は yyyy-MM-dd 形式で指定してください: $Date"
    }

    if ($Version -and $Bump) {
        throw 'エラー: -Version と -Bump は同時に指定できません'
    }

    # 署名の準備はビルド前に確認し、成果物を作ってから失敗しないようにする
    $needsSigning = -not ($SkipMsi -and $SkipPortable)
    $signingSecretKey = if ($needsSigning) {
        Assert-UpdateSigningReady -ProjectRoot $ProjectRoot
    } else {
        $null
    }

    # 同梱文書 (THIRD_PARTY_NOTICES と利用者向けドキュメント) の生成に使うツールも、コミット前に確認する
    if ($needsSigning) {
        . (Join-Path $PSScriptRoot '..\common\build-user-docs.ps1')
        Assert-MdBookInstalled
        if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) {
            throw 'エラー: cargo-about が見つかりません (インストール: cargo install cargo-about --locked --features cli)'
        }
    }

    $currentVersion = Get-WorkspaceVersion -ProjectRoot $ProjectRoot
    $newVersion = if ($Version) {
        $Version
    } elseif ($Bump) {
        Get-BumpedSemVer -Version $currentVersion -Bump $Bump
    } else {
        throw 'エラー: -Version または -Bump を指定してください (例: -Bump Patch)'
    }

    # -Bump は現在の版から数えるため、版を書き換えた後の再実行では次の版になってしまう
    if ($Bump -and (git branch --show-current) -eq "release/v$currentVersion" -and
        (Test-ChangelogReleaseSection -ProjectRoot $ProjectRoot -Version $currentVersion)) {
        throw "エラー: $currentVersion のリリースは途中まで進んでいます。再開するには -Version $currentVersion を指定してください"
    }

    # CHANGELOG にリリース節があれば、同じ版の前回の実行が途中で失敗したとみなして再開する
    $isResume = Test-ChangelogReleaseSection -ProjectRoot $ProjectRoot -Version $newVersion
    $isVersionUpdated = $isResume -and $currentVersion -eq $newVersion
    if (-not $isVersionUpdated) {
        Assert-NewVersionIsGreater -CurrentVersion $currentVersion -NewVersion $newVersion
    }

    $releaseBranch = "release/v$newVersion"
    $releaseFiles = Get-ReleaseVersionFilePaths -ProjectRoot $ProjectRoot

    Write-Host 'Lokutrans リリース準備'
    Write-Host "  現在のバージョン: $currentVersion"
    Write-Host "  新しいバージョン: $newVersion"
    Write-Host "  リリース日:       $Date"
    Write-Host "  リリースブランチ: $releaseBranch"
    if ($DryRun) {
        Write-Host '  モード:           DryRun (ファイルは変更しません)'
    }
    if ($isResume) {
        Write-Host '  再開:             CHANGELOG.md は更新済みのため変更しません (-Date は反映されません)'
    }
    Write-Host ''

    Assert-GitReleaseBranch -ProjectRoot $ProjectRoot -NewVersion $newVersion

    if (-not $DryRun -and -not $AllowDirty) {
        # 再開時は、前回の実行が書き換えたファイルの未コミット変更を許可する
        $allowedPaths = if ($isResume) {
            @($releaseFiles | ForEach-Object { [System.IO.Path]::GetRelativePath($ProjectRoot, $_).Replace('\', '/') })
        } else {
            @()
        }
        Assert-GitWorkingTreeClean -ProjectRoot $ProjectRoot -AllowedPaths $allowedPaths
    }
    if ($isResume) {
        Assert-ChangelogUnreleasedEmpty -ProjectRoot $ProjectRoot -Version $newVersion
    }
    # 完了済みの版を指定した誤実行は途中失敗と区別できず、成果物を上書きするため確認する
    if ($isResume -and -not $DryRun) {
        $answer = Read-Host "$newVersion のリリースを再開します。同じ版の成果物は上書きされます。続行しますか [y/N]"
        if ($answer -ne 'y') {
            throw 'エラー: リリースの再開を中止しました'
        }
    }

    Write-Host 'バージョン関連ファイルを更新します...'
    # CHANGELOG を先に更新する (Unreleased 節が空なら、何も書き換えずに失敗する)
    if (-not $isResume) {
        Update-ChangelogForRelease `
            -ProjectRoot $ProjectRoot `
            -NewVersion $newVersion `
            -ReleaseDate $Date `
            -DryRun:$DryRun
    }
    if (-not $isVersionUpdated) {
        Set-WorkspaceCargoVersion -ProjectRoot $ProjectRoot -NewVersion $newVersion -DryRun:$DryRun
    }
    Sync-WorkspaceCargoLock -ProjectRoot $ProjectRoot -DryRun:$DryRun
    Write-Host ''

    if ($DryRun) {
        Write-Host 'DryRun のため、品質チェック・Git・MSI・ポータブル ZIP は実行しません'
        return
    }

    if (-not $SkipCheck) {
        Write-Host '品質チェックを実行します (check.ps1)...'
        Write-Host ''
        $checkScript = Join-Path $PSScriptRoot 'check.ps1'
        & $checkScript
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: check.ps1 が終了コード $LASTEXITCODE で失敗しました"
        }
        Write-Host ''
    } else {
        Write-Host '品質チェックをスキップしました (-SkipCheck)'
        Write-Host ''
        # glossary_model のビルドで build.rs が ui/dist を埋め込むため、check.ps1 の代わりに画面を用意する
        Invoke-UiFrontendBuild -ProjectRoot $ProjectRoot
        Write-Host ''
    }

    # 実モデルでの用語集検証 (CI が無いため必須。モデル未取得なら失敗する)
    # Hy-MT3 はテストの実行ファイルの隣に llama-server.exe が無いため、同梱する固定版を環境変数で指す
    $llamaPackage = Get-LlamaPackage -CargoTargetDir (Get-CargoTargetDirectory -ProjectRoot $ProjectRoot) -Triple (Get-RustHostTriple)
    # 対話中のシェルへ値を残さないよう、終了時に元へ戻す (未設定だった場合は削除する)
    $previousLlama = $env:LOKUTRANS_LLAMA
    $env:LOKUTRANS_LLAMA = Join-Path $llamaPackage 'llama-server.exe'
    try {
        Write-Host '実モデルで用語集を検証します (glossary_model)...'
        Write-Host ''
        cargo test --test glossary_model -- --ignored --nocapture
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: cargo test --test glossary_model が終了コード $LASTEXITCODE で失敗しました (モデルが未取得の場合は、debug ビルドが読む $env:LOCALAPPDATA\lokutrans-dev\models へ用意してから再実行する。cargo run で FuguMT・quickmt・Hy-MT3 をそれぞれ選んで日英・英日を一度ずつ翻訳するか、製品版の $env:LOCALAPPDATA\lokutrans\models の中身をコピーする)"
        }
    } finally {
        if ($null -eq $previousLlama) {
            Remove-Item Env:\LOKUTRANS_LLAMA -ErrorAction SilentlyContinue
        } else {
            $env:LOKUTRANS_LLAMA = $previousLlama
        }
    }
    Write-Host ''

    if (-not $NoCommit) {
        $filesToCommit = $releaseFiles | Where-Object { Test-Path -LiteralPath $_ }
        New-ReleaseGitCommit -ProjectRoot $ProjectRoot -NewVersion $newVersion -FilePaths $filesToCommit
        Write-Host ''
    } else {
        Write-Host 'Git コミットをスキップしました (-NoCommit)'
        Write-Host '  手動でコミットする場合: git add Cargo.toml Cargo.lock CHANGELOG.md'
        Write-Host "  推奨メッセージ: Release: v$newVersion"
        Write-Host ''
    }

    $msiBuilt = $false
    if (-not $SkipMsi) {
        Write-Host 'MSI インストーラーを作成します (build-msi.ps1)...'
        Write-Host ''
        $msiScript = Join-Path $PSScriptRoot 'build-msi.ps1'
        & $msiScript
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: build-msi.ps1 が終了コード $LASTEXITCODE で失敗しました"
        }
        $msiBuilt = $true
        Write-Host ''
    } else {
        Write-Host 'MSI 作成をスキップしました (-SkipMsi)'
        Write-Host ''
    }

    if (-not $SkipPortable) {
        Write-Host 'ポータブル ZIP を作成します (build-portable.ps1)...'
        Write-Host ''
        $portableScript = Join-Path $PSScriptRoot 'build-portable.ps1'
        # MSI 作成済みなら dist プロファイルの成果物と THIRD_PARTY_NOTICES を再利用する
        # (配列スプラットだと '-SkipBuild' が位置引数になりバインドに失敗する)
        if ($msiBuilt) {
            & $portableScript -SkipBuild -SkipNotices
        } else {
            & $portableScript
        }
        if ($LASTEXITCODE -ne 0) {
            throw "エラー: build-portable.ps1 が終了コード $LASTEXITCODE で失敗しました"
        }
        Write-Host ''
    } else {
        Write-Host 'ポータブル ZIP 作成をスキップしました (-SkipPortable)'
        Write-Host ''
    }

    if ($needsSigning) {
        Write-Host '更新アセットへ署名します (minisign)...'
        # 作成した種別は必ず署名対象に含まれていることを確認する
        Invoke-UpdateAssetSigning -ProjectRoot $ProjectRoot -Version $newVersion -SecretKeyPath $signingSecretKey `
            -RequireMsi:(-not $SkipMsi) -RequirePortable:(-not $SkipPortable)
        Write-Host ''
    }

    Write-Host 'リリース手順が完了しました'
    Write-Host ''
    Write-Host '次の作業 (手動):'
    Write-Host "  - リモートへ push: git push -u origin $releaseBranch"
    Write-Host "  - Gitea 上で v$newVersion タグを付与する"
    Write-Host '  - GitHub Release へ MSI / ポータブル ZIP と署名ファイル (.minisig) をアップロードする'
    $cargoTargetDir = Get-CargoTargetDirectory -ProjectRoot $ProjectRoot
    Write-Host "      MSI:      $cargoTargetDir\wix\lokutrans-{version}-{arch}.msi (+ .msi.minisig)"
    Write-Host "      Portable: $cargoTargetDir\portable\lokutrans-{version}-{target-triple}-portable.zip (+ .zip.minisig)"
}
