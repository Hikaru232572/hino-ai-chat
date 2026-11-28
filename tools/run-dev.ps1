[CmdletBinding()]
param(
  [Parameter(Mandatory)]
  [ValidatePattern('(?-i:^[a-z][a-z0-9]{0,23}$)')]
  [string] $Lane,

  [Parameter(Mandatory)]
  [ValidateRange(1024, 65535)]
  [int] $Port
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$profileRoot = Join-Path $repoRoot ".local\profiles\$Lane"
$tauriConfig = Get-Content -LiteralPath (Join-Path $repoRoot 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json
$tauriConfig.app.windows | ForEach-Object { $_.title = "$($_.title) [$Lane]" }
$config = @{
  identifier = "chat.hino.dev.$Lane"
  build = @{
    beforeDevCommand = "npm run dev -- --port $Port"
    devUrl = "http://127.0.0.1:$Port"
  }
  app = @{ windows = $tauriConfig.app.windows }
}

$configFile = Join-Path ([System.IO.Path]::GetTempPath()) ("hino-dev-$Lane-" + [guid]::NewGuid() + '.json')
$previousDataDir = $env:HINO_DATA_DIR
$previousWebViewDir = $env:WEBVIEW2_USER_DATA_FOLDER
$previousTargetDir = $env:CARGO_TARGET_DIR
$previousLane = $env:VITE_HINO_DEV_LANE
Push-Location -LiteralPath $repoRoot
try {
  $env:HINO_DATA_DIR = Join-Path $profileRoot 'data'
  $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $profileRoot 'webview'
  $env:CARGO_TARGET_DIR = Join-Path $repoRoot 'src-tauri\target'
  $env:VITE_HINO_DEV_LANE = $Lane
  [IO.File]::WriteAllText($configFile, ($config | ConvertTo-Json -Depth 32))

  if (-not (Test-Path -LiteralPath 'resources/THIRD_PARTY_NOTICES.txt' -PathType Leaf)) {
    node tools/third-party-notices.mjs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
  }

  Write-Host "Hino [$Lane] at http://127.0.0.1:$Port"
  Write-Host "Application data: $env:HINO_DATA_DIR"
  npm.cmd run tauri -- dev --config $configFile
  exit $LASTEXITCODE
} finally {
  $env:HINO_DATA_DIR = $previousDataDir
  $env:WEBVIEW2_USER_DATA_FOLDER = $previousWebViewDir
  $env:CARGO_TARGET_DIR = $previousTargetDir
  $env:VITE_HINO_DEV_LANE = $previousLane
  Pop-Location
  Remove-Item -LiteralPath $configFile -ErrorAction SilentlyContinue
}
