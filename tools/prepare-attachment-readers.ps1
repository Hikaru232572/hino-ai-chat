param([string]$PdfArchive)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "runtime-assets.ps1")
$Repo = Split-Path -Parent $PSScriptRoot
$Resources = Join-Path $Repo "src-tauri\resources"
$Office = Join-Path $Resources "office-reader"
$Runtime = Join-Path $Resources "pdf-runtime"
$Lock = Get-Content -LiteralPath (Join-Path $PSScriptRoot "pdf-runtime.lock.json") -Raw | ConvertFrom-Json
$Cache = Join-Path $Repo ".local\attachment-runtime"
New-Item -ItemType Directory -Force -Path $Cache, $Runtime | Out-Null

function Test-AssetHash($Asset, [string]$Path) {
    return (Test-Path -LiteralPath $Path -PathType Leaf) -and
        ((Get-RuntimeAssetSha256 $Path) -eq $Asset.sha256)
}

function Get-Asset($Asset, [string]$Override) {
    if ($Override) {
        $Candidate = (Resolve-Path -LiteralPath $Override).Path
        if (-not (Test-AssetHash $Asset $Candidate)) { throw "Hash verification failed: $Candidate" }
        return $Candidate
    }
    $Destination = Join-Path $Cache $Asset.file
    if (Test-AssetHash $Asset $Destination) { return $Destination }

    foreach ($Url in $Asset.urls) {
        for ($Attempt = 0; $Attempt -lt 2; $Attempt++) {
            $Options = @("-fSsL", "--connect-timeout", "12", "--max-time", "100", "-o", $Destination, $Url)
            $StartingLength = 0
            if ($Asset.bytes -and (Test-Path -LiteralPath $Destination)) {
                $StartingLength = (Get-Item -LiteralPath $Destination).Length
                if ($StartingLength -ge $Asset.bytes) {
                    Remove-Item -LiteralPath $Destination -Force
                    $StartingLength = 0
                } elseif ($StartingLength -gt 0) {
                    $Options = @("-C", "-") + $Options
                }
            }
            & curl.exe @Options
            if (Test-AssetHash $Asset $Destination) { return $Destination }
            if (-not $Asset.bytes -or -not (Test-Path -LiteralPath $Destination) -or
                (Get-Item -LiteralPath $Destination).Length -le $StartingLength) {
                break
            }
        }
    }
    throw "No checksum-verified download was obtained for $($Asset.file)."
}

# npm run exports the parent allow-scripts setting as an environment override.
# npm 11 rejects that override for project installs, even with --ignore-scripts.
$InheritedAllowScripts = $env:npm_config_allow_scripts
try {
    Remove-Item -LiteralPath Env:npm_config_allow_scripts -ErrorAction SilentlyContinue
    & npm.cmd ci --prefix $Office --omit=dev --ignore-scripts --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) { throw "Installing the locked Office reader packages failed." }
} finally {
    $env:npm_config_allow_scripts = $InheritedAllowScripts
}

$Binary = Get-Asset $Lock.binary $PdfArchive
$Source = Get-Asset $Lock.source
$Recipe = Get-Asset $Lock.recipe
$PslSource = Get-Asset $Lock.pslSource

Add-Type -AssemblyName System.IO.Compression.FileSystem
$Archive = [IO.Compression.ZipFile]::OpenRead($Binary)
$Prefix = "poppler-$($Lock.version)/"
try {
    $Paths = @($Lock.binary.binFiles | ForEach-Object { "$Prefix" + "Library/bin/" + $_ })
    $Paths += @($Archive.Entries | Where-Object {
        $_.FullName.StartsWith("$Prefix" + "share/poppler/") -and $_.Name
    } | ForEach-Object { $_.FullName })
    foreach ($Path in $Paths) {
        $Entry = $Archive.GetEntry($Path)
        if (-not $Entry) { throw "PDF runtime archive is missing $Path." }
        $Relative = $Path.Substring($Prefix.Length)
        $Target = [IO.Path]::GetFullPath((Join-Path $Runtime $Relative))
        if (-not $Target.StartsWith($Runtime + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
            throw "Unexpected PDF runtime archive path: $Path"
        }
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Target) | Out-Null
        [IO.Compression.ZipFileExtensions]::ExtractToFile($Entry, $Target, $true)
    }
} finally {
    $Archive.Dispose()
}

$Sources = Join-Path $Runtime "source"
New-Item -ItemType Directory -Force -Path $Sources | Out-Null
Copy-Item -LiteralPath $Source -Destination (Join-Path $Sources "poppler-$($Lock.version).tar.xz") -Force
Copy-Item -LiteralPath $PslSource -Destination (Join-Path $Sources "libpsl-0.23.1.tar.gz") -Force
$Staging = Join-Path $Cache "recipe"
New-Item -ItemType Directory -Force -Path $Staging | Out-Null
$Info = @(& tar.exe -tf $Recipe | Where-Object { $_ -match '^info-[A-Za-z0-9._-]+\.tar\.zst$' })
if ($LASTEXITCODE -ne 0 -or $Info.Count -ne 1) { throw "Poppler build recipe metadata is missing." }
& tar.exe -xf $Recipe -C $Staging $Info[0]
if ($LASTEXITCODE -ne 0) { throw "Unable to extract Poppler recipe metadata." }
& tar.exe -xf (Join-Path $Staging $Info[0]) -C $Sources info/recipe info/licenses/COPYING
if ($LASTEXITCODE -ne 0) { throw "Unable to package the Poppler build recipe and GPL text." }
$Notices = Join-Path $Runtime "notices"
New-Item -ItemType Directory -Force -Path $Notices | Out-Null
Get-ChildItem -LiteralPath (Join-Path $Repo "licenses\pdf-runtime") -File |
    Copy-Item -Destination $Notices -Force

$StartupPath = $env:Path
try {
    $env:Path = Join-Path $env:SystemRoot "System32"
    foreach ($Tool in @("pdfinfo.exe", "pdftoppm.exe")) {
        & (Join-Path $Runtime "Library\bin\$Tool") -v
        if ($LASTEXITCODE -ne 0) { throw "Packaged $Tool cannot run on its own." }
    }
} finally {
    $env:Path = $StartupPath
}
