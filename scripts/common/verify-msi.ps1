# ========================================================================
# Script Name : verify-msi.ps1
# Description : ビルド済み MSI のメタデータと同梱ファイルを検証する (ドットソース用)
# Usage       : . (Join-Path $PSScriptRoot 'verify-msi.ps1'); Invoke-MsiPackageVerification -ProjectRoot $ProjectRoot
# Requires    : PowerShell 7.0+, Windows (Windows Installer COM)
# ========================================================================

#requires -Version 7.0

Set-StrictMode -Version Latest

. (Join-Path $PSScriptRoot 'cargo-target.ps1')
. (Join-Path $PSScriptRoot 'llama.ps1')
. (Join-Path $PSScriptRoot 'release-version.ps1')

# ======================================================================
# 定数
# ======================================================================

$script:MsiExpectedProductName = 'Lokutrans'
$script:MsiExpectedManufacturer = 'GnudMna'
$script:MsiExpectedLanguage = '1041'
$script:MsiExpectedFeatureIds = @('Binaries')

# 実行ファイルの隣 (bin\) に置くファイル。llama\ 配下は llama.ps1 の $LlamaRuntimeFiles から足す
$script:MsiBinFiles = @(
    'lokutrans.exe',
    'lokutrans-updater.exe',
    'pdfium.dll',
    'vcomp140.dll'
)
# インストール先の直下に置く同梱文書
$script:MsiRootFiles = @(
    'LICENSE',
    'THIRD_PARTY_NOTICES'
)
# 利用者向けドキュメント (docs\) の各ページ。docs/user/SUMMARY.md の章に対応する
$script:MsiRequiredDocPages = @(
    'index.html',
    'introduction.html',
    'usage.html',
    'files.html',
    'data.html',
    'models.html',
    'privacy.html',
    'troubleshooting.html',
    'changelog.html'
)
# PE ヘッダーのマシン種別 (IMAGE_FILE_MACHINE_AMD64)。翻訳エンジンの oneDNN が x64 専用のため x64 のみ
$script:MsiExpectedPeMachine = 0x8664
$script:MsiExpectedPlatformTemplate = 'x64'
$script:MsiMinExecutableBytes = 512 * 1024
$script:MsiThirdPartyNoticesHeader = '第三者ソフトウェアに関する表示'

# ======================================================================
# メタデータ読み取り
# ======================================================================

# crates/lokutrans/Cargo.toml の [package.metadata.wix] から upgrade-guid を読み取る
function Get-LokutransUpgradeGuid {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    $manifestPath = Join-Path $ProjectRoot 'crates\lokutrans\Cargo.toml'
    $content = Get-Content -LiteralPath $manifestPath -Raw -Encoding utf8
    if ($content -match '(?m)^upgrade-guid\s*=\s*"([^"]+)"') {
        return $Matches[1].ToUpperInvariant()
    }
    throw 'エラー: crates/lokutrans/Cargo.toml から upgrade-guid を読み取れませんでした'
}

# wix/main.wxs から UpgradeCode を読み取る
function Get-WixUpgradeCode {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot
    )

    $content = Get-Content -LiteralPath (Join-Path $ProjectRoot 'wix\main.wxs') -Raw -Encoding utf8
    if ($content -match "UpgradeCode='([^']+)'") {
        return $Matches[1].ToUpperInvariant()
    }
    throw 'エラー: wix/main.wxs から UpgradeCode を読み取れませんでした'
}

# 検証する MSI のパスを決める (指定が無ければ {target}/wix から版に一致するものを探す)
function Resolve-BuiltMsiPath {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [Parameter(Mandatory = $true)]
        [string]$Version,

        [string]$MsiPath
    )

    if ($MsiPath) {
        if (-not (Test-Path -LiteralPath $MsiPath -PathType Leaf)) {
            throw "エラー: 指定した MSI が見つかりません: $MsiPath"
        }
        return (Resolve-Path -LiteralPath $MsiPath).Path
    }

    $wixDir = Join-Path (Get-CargoTargetDirectory -ProjectRoot $ProjectRoot) 'wix'
    if (-not (Test-Path -LiteralPath $wixDir)) {
        throw "エラー: $wixDir が見つかりません。先に build-msi.ps1 を実行してください"
    }
    $escaped = [regex]::Escape($Version)
    $candidates = @(Get-ChildItem -LiteralPath $wixDir -Filter 'lokutrans-*.msi' -File |
        Where-Object { $_.Name -match "^lokutrans-$escaped-" })
    if ($candidates.Count -eq 0) {
        throw "エラー: 版 $Version の MSI が見つかりません ($wixDir)"
    }
    if ($candidates.Count -gt 1) {
        $names = ($candidates | ForEach-Object { $_.Name }) -join ', '
        throw "エラー: 版 $Version に一致する MSI が複数あります。-MsiPath で指定してください: $names"
    }
    return $candidates[0].FullName
}

# ======================================================================
# Windows Installer データベース
# ======================================================================

# MSI の文字列から NUL と前後の空白を除く
function Get-NormalizedMsiString {
    [CmdletBinding()]
    param(
        [AllowNull()]
        [AllowEmptyString()]
        [string]$Value
    )

    if ([string]::IsNullOrEmpty($Value)) {
        return [string]::Empty
    }
    return $Value.Replace([string][char]0, [string]::Empty).Trim()
}

# SQL を実行し、各レコードの 1 列目の文字列を返す
function Get-MsiColumnValues {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        $Database,

        [Parameter(Mandatory = $true)]
        [string]$Sql
    )

    $values = [System.Collections.Generic.List[string]]::new()
    $view = $Database.OpenView($Sql)
    try {
        [void]$view.Execute()
        while ($true) {
            $record = $view.Fetch()
            if ($null -eq $record) {
                break
            }
            $values.Add((Get-NormalizedMsiString -Value ([string]$record.StringData(1))))
        }
    } finally {
        [void]$view.Close()
    }
    return $values.ToArray()
}

# Property テーブルの値を返す (無ければ空文字列)
function Get-MsiPropertyValue {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        $Database,

        [Parameter(Mandatory = $true)]
        [string]$Name
    )

    $escaped = $Name.Replace("'", "''")
    $values = @(Get-MsiColumnValues -Database $Database -Sql "SELECT Value FROM Property WHERE Property = '$escaped'")
    if ($values.Count -eq 0) {
        return [string]::Empty
    }
    return $values[0]
}

# Summary Information の Template (例: x64;1041) を返す
function Get-MsiPlatformTemplate {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        $Database
    )

    # PID_TEMPLATE = 7
    return Get-NormalizedMsiString -Value ([string]$Database.SummaryInformation(0).Property(7))
}

# ======================================================================
# 検証
# ======================================================================

# MSI のメタデータ (Property / Summary / File / Feature) を検証する
function Assert-MsiDatabaseContents {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$MsiPath,

        [Parameter(Mandatory = $true)]
        [string]$ExpectedVersion,

        [Parameter(Mandatory = $true)]
        [string]$ExpectedUpgradeCode,

        [Parameter(Mandatory = $true)]
        [string[]]$ExpectedFiles
    )

    $installer = New-Object -ComObject WindowsInstaller.Installer
    # 0 = msiOpenDatabaseModeReadOnly
    $database = $installer.OpenDatabase($MsiPath, 0)
    try {
        $expected = [ordered]@{
            ProductName    = $script:MsiExpectedProductName
            ProductVersion = $ExpectedVersion
            Manufacturer   = $script:MsiExpectedManufacturer
            ProductLanguage = $script:MsiExpectedLanguage
        }
        foreach ($name in $expected.Keys) {
            $actual = Get-MsiPropertyValue -Database $database -Name $name
            if ($actual -cne $expected[$name]) {
                throw "エラー: MSI の $name が期待と異なります (実際: '$actual'、期待: '$($expected[$name])')"
            }
        }

        $upgradeCode = (Get-MsiPropertyValue -Database $database -Name 'UpgradeCode').Trim('{', '}').ToUpperInvariant()
        if ($upgradeCode -ne $ExpectedUpgradeCode) {
            throw "エラー: MSI の UpgradeCode が期待と異なります (実際: $upgradeCode、期待: $ExpectedUpgradeCode)"
        }

        # perUser (wix/main.wxs の InstallScope) では ALLUSERS を置かないか 2 (MSIINSTALLPERUSER と併用) にする
        $allUsers = Get-MsiPropertyValue -Database $database -Name 'ALLUSERS'
        if ($allUsers -and $allUsers -ne '2') {
            throw "エラー: perUser のインストールを想定していますが ALLUSERS=$allUsers です"
        }

        $template = Get-MsiPlatformTemplate -Database $database
        $platform = ($template -split ';')[0]
        if ($platform -ne $script:MsiExpectedPlatformTemplate) {
            throw "エラー: MSI の Platform が期待と異なります (Template: '$template'、期待: $($script:MsiExpectedPlatformTemplate))"
        }

        # File テーブルの FileName は「短い名前|長い名前」の形がある
        $fileNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
        foreach ($value in @(Get-MsiColumnValues -Database $database -Sql 'SELECT FileName FROM File')) {
            $null = $fileNames.Add(($value -split '\|')[-1])
        }
        $missing = @($ExpectedFiles | ForEach-Object { Split-Path -Leaf $_ } | Where-Object { -not $fileNames.Contains($_) })
        if ($missing.Count -gt 0) {
            throw "エラー: MSI の File テーブルに次のファイルがありません: $($missing -join ', ')"
        }

        $features = @(Get-MsiColumnValues -Database $database -Sql 'SELECT Feature FROM Feature')
        foreach ($feature in $script:MsiExpectedFeatureIds) {
            if ($features -notcontains $feature) {
                throw "エラー: MSI の Feature テーブルに $feature がありません"
            }
        }
    } finally {
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($database)
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
    }
}

# PE ヘッダーのマシン種別が x64 であることを確かめる
function Assert-PeMachineX64 {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $reader = [System.IO.BinaryReader]::new($stream)
        $stream.Position = 0x3C
        $peOffset = $reader.ReadInt32()
        $stream.Position = $peOffset
        if ($reader.ReadUInt32() -ne 0x00004550) {
            throw "エラー: PE 形式ではありません: $Path"
        }
        $machine = $reader.ReadUInt16()
    } finally {
        $stream.Dispose()
    }
    if ($machine -ne $script:MsiExpectedPeMachine) {
        throw ("エラー: {0} のマシン種別が x64 ではありません (0x{1:X4})" -f $Path, $machine)
    }
}

# MSI を管理インストール (msiexec /a) で一時フォルダへ展開する
function Expand-MsiAdministrative {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$MsiPath,

        [Parameter(Mandatory = $true)]
        [string]$TargetDir
    )

    $null = New-Item -ItemType Directory -Path $TargetDir -Force
    $logPath = Join-Path $TargetDir '..\msi-verify.log'
    $process = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\msiexec.exe') `
        -ArgumentList @('/a', "`"$MsiPath`"", '/qn', "TARGETDIR=`"$TargetDir`"", '/l*', "`"$logPath`"") `
        -Wait -PassThru -NoNewWindow
    if ($process.ExitCode -ne 0) {
        throw "エラー: msiexec /a が終了コード $($process.ExitCode) で失敗しました (ログ: $logPath)"
    }
}

# 展開したファイルの配置・大きさ・中身を検証する
function Assert-ExtractedMsiContents {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ExtractDir,

        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [Parameter(Mandatory = $true)]
        [string[]]$ExpectedFiles,

        # 直下の THIRD_PARTY_NOTICES (生成物) と一致することも確かめる
        [switch]$CompareNotices
    )

    # 管理インストールは LocalAppDataFolder などの親フォルダも作るため、lokutrans.exe の位置からインストール先を決める
    $exe = @(Get-ChildItem -LiteralPath $ExtractDir -Recurse -File -Filter 'lokutrans.exe')
    if ($exe.Count -ne 1) {
        throw "エラー: 展開結果に bin\lokutrans.exe が 1 つだけあることを期待しましたが $($exe.Count) 個です ($ExtractDir)"
    }
    $appDir = Split-Path -Parent (Split-Path -Parent $exe[0].FullName)

    $missing = @($ExpectedFiles | Where-Object { -not (Test-Path -LiteralPath (Join-Path $appDir $_) -PathType Leaf) })
    if ($missing.Count -gt 0) {
        throw "エラー: 展開結果に次のファイルがありません ($appDir): $($missing -join ', ')"
    }

    foreach ($name in @('lokutrans.exe', 'lokutrans-updater.exe')) {
        $path = Join-Path $appDir "bin\$name"
        $size = (Get-Item -LiteralPath $path).Length
        if ($size -lt $script:MsiMinExecutableBytes) {
            throw "エラー: $name が小さすぎます ($size バイト。最低 $($script:MsiMinExecutableBytes) バイト)"
        }
    }
    foreach ($relative in @($ExpectedFiles | Where-Object { $_ -match '\.(exe|dll)$' })) {
        Assert-PeMachineX64 -Path (Join-Path $appDir $relative)
    }

    $notices = Join-Path $appDir 'THIRD_PARTY_NOTICES'
    $content = Get-Content -LiteralPath $notices -Raw -Encoding utf8
    if ($content -notmatch [regex]::Escape($script:MsiThirdPartyNoticesHeader)) {
        throw 'エラー: THIRD_PARTY_NOTICES に期待する見出しがありません'
    }
    # build-msi.ps1 が今回生成した THIRD_PARTY_NOTICES と同じものが入っているか。
    # 単独で別時点の MSI を検証するときは直下の生成物が別の版のことがあるため、build-msi.ps1 からの呼び出しでだけ確かめる
    $source = Join-Path $ProjectRoot 'THIRD_PARTY_NOTICES'
    if ($CompareNotices) {
        if (-not (Test-Path -LiteralPath $source)) {
            throw "エラー: 比べる THIRD_PARTY_NOTICES がありません: $source"
        }
        $expectedHash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
        $actualHash = (Get-FileHash -LiteralPath $notices -Algorithm SHA256).Hash
        if ($expectedHash -ne $actualHash) {
            throw 'エラー: MSI の THIRD_PARTY_NOTICES がリポジトリ直下で生成したものと一致しません (別の版で作った MSI の可能性があります)'
        }
    }
}

# ビルド済み MSI をまとめて検証する
#
# 展開の検証は msiexec /a で一時フォルダへ取り出して行う (インストールはしない)
function Invoke-MsiPackageVerification {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProjectRoot,

        [string]$MsiPath,

        [string]$Version,

        [switch]$SkipExtract,

        # 直下の THIRD_PARTY_NOTICES と MSI 内のものの一致も確かめる (build-msi.ps1 が作成直後に指定する)
        [switch]$CompareNotices
    )

    if (-not $Version) {
        $Version = Get-WorkspaceVersion -ProjectRoot $ProjectRoot
    }

    Write-Host 'MSI を検証しています...'
    Write-Host "  版: $Version"

    $cargoGuid = Get-LokutransUpgradeGuid -ProjectRoot $ProjectRoot
    $wixGuid = Get-WixUpgradeCode -ProjectRoot $ProjectRoot
    if ($cargoGuid -ne $wixGuid) {
        throw "エラー: UpgradeCode が一致しません (crates/lokutrans/Cargo.toml: $cargoGuid、wix/main.wxs: $wixGuid)"
    }

    $resolved = Resolve-BuiltMsiPath -ProjectRoot $ProjectRoot -Version $Version -MsiPath $MsiPath
    Write-Host "  対象: $resolved"

    $expectedFiles = @(
        $script:MsiRootFiles
        $script:MsiBinFiles | ForEach-Object { "bin\$_" }
        $LlamaRuntimeFiles | ForEach-Object { "bin\llama\$_" }
        $script:MsiRequiredDocPages | ForEach-Object { "docs\$_" }
    )

    Assert-MsiDatabaseContents `
        -MsiPath $resolved `
        -ExpectedVersion $Version `
        -ExpectedUpgradeCode $cargoGuid `
        -ExpectedFiles $expectedFiles
    Write-Host '  メタデータ: ProductName / ProductVersion / Manufacturer / 言語 / UpgradeCode / perUser / x64 / Feature / File テーブル'

    if ($SkipExtract) {
        Write-Host '  展開の検証は省略しました (-SkipExtract)'
        Write-Host 'MSI の検証が完了しました'
        return
    }

    $workDir = Join-Path ([System.IO.Path]::GetTempPath()) ('lokutrans-msi-verify-' + [guid]::NewGuid())
    try {
        $extractDir = Join-Path $workDir 'extract'
        Expand-MsiAdministrative -MsiPath $resolved -TargetDir $extractDir
        Assert-ExtractedMsiContents -ExtractDir $extractDir -ProjectRoot $ProjectRoot -ExpectedFiles $expectedFiles -CompareNotices:$CompareNotices
        Write-Host '  展開: 同梱ファイルの配置・実行ファイルの大きさ・PE のマシン種別 (x64)・THIRD_PARTY_NOTICES'
        if ($CompareNotices) {
            Write-Host '  THIRD_PARTY_NOTICES: 今回の生成物と一致'
        }
    } finally {
        Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
    }

    Write-Host 'MSI の検証が完了しました'
}
