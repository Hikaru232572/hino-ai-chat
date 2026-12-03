# Prepare the bundled Claude Agent SDK: pinned official Node runtime and the
# exact SDK/CLI packages. Existing matching files are reused and verified.
# Never copies the developer-only `.local` SDK into the product resources.
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "runtime-assets.ps1")

$RepoRoot = Split-Path -Parent $PSScriptRoot
$AgentDir = Join-Path $RepoRoot "src-tauri\resources\agent-sdk"
$LockFile = Join-Path $RepoRoot "tools\agent-sdk.lock.json"
$NodeVersion = "24.18.0"
$SdkVersion = "0.3.317"

function Get-NodeSha256 {
  $sums = Invoke-WebRequest -Uri "https://nodejs.org/dist/v$NodeVersion/SHASUMS256.txt" -UseBasicParsing
  $line = ($sums.Content -split "`n") |
    Where-Object { $_ -match "^([0-9a-f]{64})\s+win-x64/node\.exe\s*$" } |
    Select-Object -First 1
  if (-not $line) { throw "SHA256SUMS 中没有 win-x64/node.exe" }
  return ($line -split "\s+")[0]
}

New-Item -ItemType Directory -Force -Path $AgentDir | Out-Null
if (-not (Test-Path (Join-Path $AgentDir "bridge.mjs"))) {
  throw "缺少 src-tauri/resources/agent-sdk/bridge.mjs"
}

$NodeExe = Join-Path $AgentDir "node.exe"
$Pinned = if (Test-Path $LockFile) { Get-Content $LockFile -Raw | ConvertFrom-Json }
$NodeOk = $false
if (Test-Path $NodeExe) {
  $current = (& $NodeExe --version).Trim()
  $NodeOk = ($current -eq "v$NodeVersion") -and (!$Pinned -or
    ($Pinned.nodeVersion -eq $NodeVersion -and (Get-RuntimeAssetSha256 $NodeExe) -eq $Pinned.nodeSha256))
}
$NodeSha = $null
if (-not $NodeOk) {
  $NodeSha = Get-NodeSha256
  if ($Pinned -and $Pinned.nodeVersion -eq $NodeVersion -and $Pinned.nodeSha256 -ne $NodeSha) {
    throw "Pinned Node SHA256 does not match the official checksum."
  }
  $tmp = Join-Path $env:TEMP "hino-node-$NodeVersion.download"
  $downloaded = $false
  foreach ($url in @(
    "https://cdn.npmmirror.com/binaries/node/v$NodeVersion/win-x64/node.exe",
    "https://nodejs.org/dist/v$NodeVersion/win-x64/node.exe"
  )) {
    curl.exe -sS -L --fail --max-time 600 -o $tmp $url
    if ($LASTEXITCODE -eq 0) {
      $actual = Get-RuntimeAssetSha256 $tmp
      if ($actual -eq $NodeSha) {
        $downloaded = $true
        break
      }
    }
    Write-Host "下载失败，尝试下一个源：$url"
  }
  if (-not $downloaded) {
    Remove-Item $tmp -Force -ErrorAction SilentlyContinue
    throw "无法下载校验通过的 Node $NodeVersion"
  }
  Move-Item $tmp $NodeExe -Force
}
if ((& $NodeExe --version).Trim() -ne "v$NodeVersion") {
  throw "内置 Node 版本校验失败"
}
if (-not $NodeSha) {
  $NodeSha = Get-RuntimeAssetSha256 $NodeExe
}

$SdkDir = Join-Path $AgentDir "node_modules\@anthropic-ai\claude-agent-sdk"
$SdkOk = (Test-Path (Join-Path $SdkDir "package.json")) -and
  ((Get-Content (Join-Path $SdkDir "package.json") -Raw | ConvertFrom-Json).version -eq $SdkVersion)
if (-not $SdkOk) {
  $manifest = Join-Path $AgentDir "package.json"
  @{
    name = "hino-agent-sdk"
    private = $true
    dependencies = @{ "@anthropic-ai/claude-agent-sdk" = $SdkVersion }
  } | ConvertTo-Json | Set-Content $manifest -Encoding UTF8
  Push-Location $AgentDir
  $InheritedAllowScripts = $env:npm_config_allow_scripts
  try {
    # npm run's inherited override is valid for npm exec, not a project install.
    Remove-Item -LiteralPath Env:npm_config_allow_scripts -ErrorAction SilentlyContinue
    $registry = $env:HINO_AGENT_NPM_REGISTRY
    if ($registry) {
      npm install --omit=dev --no-audit --no-fund --include=optional --registry $registry
    } else {
      npm install --omit=dev --no-audit --no-fund --include=optional
    }
    if ($LASTEXITCODE -ne 0) { throw "npm install 失败" }
  } finally {
    $env:npm_config_allow_scripts = $InheritedAllowScripts
    Pop-Location
  }
}
$SdkPackage = Get-Content (Join-Path $SdkDir "package.json") -Raw | ConvertFrom-Json
if ($SdkPackage.version -ne $SdkVersion) { throw "SDK 版本不是 $SdkVersion" }
$Cli = Join-Path $AgentDir "node_modules\@anthropic-ai\claude-agent-sdk-win32-x64\claude.exe"
if (-not (Test-Path $Cli)) { throw "缺少 Claude Code CLI：$Cli" }
$CliVersion = (Get-Item $Cli).VersionInfo.FileVersion
$PlatformPackage = Join-Path $AgentDir "node_modules\@anthropic-ai\claude-agent-sdk-win32-x64\package.json"
if ($Pinned -and $Pinned.nodeVersion -eq $NodeVersion -and $Pinned.nodeSha256 -eq $NodeSha -and
    $Pinned.sdkVersion -eq $SdkVersion -and $Pinned.platformVersion -eq $SdkVersion -and
    $Pinned.cliVersion -eq $CliVersion -and (Test-Path $PlatformPackage) -and
    ((Get-Content $PlatformPackage -Raw | ConvertFrom-Json).version -eq $SdkVersion)) {
  Write-Host "Agent SDK ready: node v$NodeVersion, sdk $SdkVersion, cli $CliVersion"
  return
}

$SdkIntegrity = (npm view "@anthropic-ai/claude-agent-sdk@$SdkVersion" dist.integrity).Trim()
$PlatformIntegrity = (npm view "@anthropic-ai/claude-agent-sdk-win32-x64@$SdkVersion" dist.integrity).Trim()

@{ schema = 1; nodeVersion = $NodeVersion; nodeSha256 = $NodeSha; nodeSource = "https://nodejs.org/dist/v$NodeVersion/win-x64/node.exe"; sdkVersion = $SdkVersion; sdkIntegrity = $SdkIntegrity; platformVersion = $SdkVersion; platformIntegrity = $PlatformIntegrity; cliVersion = $CliVersion } |
  ConvertTo-Json | Set-Content $LockFile -Encoding UTF8

Write-Host "Agent SDK ready: node v$NodeVersion, sdk $SdkVersion, cli $CliVersion"
