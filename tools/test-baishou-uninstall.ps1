param([string]$Output)
$ErrorActionPreference = 'Stop'
$compiler = Join-Path $env:LOCALAPPDATA 'tauri/NSIS/makensis.exe'
$root = Join-Path ([IO.Path]::GetTempPath()) ('hino-s7-hook-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
& $compiler /V2 "/DFIXTURE_DIR=$root" (Join-Path $PSScriptRoot 'baishou-s7-hook-fixture.nsi')
if ($LASTEXITCODE -ne 0) { throw 'Could not compile the NSIS hook fixture' }
$fixture = Join-Path $root 'fixture.exe'
$p = Start-Process -FilePath $fixture -WindowStyle Hidden -Wait -PassThru
if ($p.ExitCode -ne 0) { throw 'Could not create the fixture uninstaller' }
$data = Join-Path $root 'data'
$env:LOCALAPPDATA = Join-Path $data 'local'
$env:APPDATA = Join-Path $data 'roam'
$fixtures = @(
    'local/hino-ai-chat/chat.sqlite', 'local/hino-ai-chat/baishou/bot-vaults.json',
    'local/hino-ai-chat/baishou/pending-writes.json', 'local/hino-ai-chat/logs/hino.log',
    'roam/chat.hino.desktop/app.txt', 'local/hino-ai-chat-neighbor/sentinel.txt', 'roam/other-app/sentinel.txt'
)
foreach ($item in $fixtures) {
    $destination = Join-Path $data $item
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
    [IO.File]::WriteAllText($destination, $item)
}
$linkedRoot = Join-Path $env:LOCALAPPDATA 'chat.hino.desktop'
$nested = Join-Path $env:LOCALAPPDATA 'hino-ai-chat/junction'
New-Item -ItemType Junction -Path $linkedRoot -Target (Join-Path $env:APPDATA 'other-app') | Out-Null
New-Item -ItemType Junction -Path $nested -Target (Join-Path $env:LOCALAPPDATA 'hino-ai-chat-neighbor') | Out-Null

function Get-FixtureSnapshot {
    Get-ChildItem -LiteralPath $data -Recurse -File | Sort-Object FullName | ForEach-Object {
        [pscustomobject]@{
            Path = [IO.Path]::GetRelativePath($data, $_.FullName).Replace('\','/')
            SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash
        }
    }
}
function Invoke-FixtureUninstaller([switch]$Update) {
    $arguments = @()
    if ($Update) { $arguments += '/UPDATE' }
    $arguments += "_?=$root"
    $uninstaller = Join-Path $root 'uninstall-fixture.exe'
    $p = Start-Process -FilePath $uninstaller -ArgumentList $arguments -Wait -WindowStyle Hidden -PassThru
    if ($p.ExitCode -ne 0) { throw "Fixture failed with exit $($p.ExitCode)" }
}
$before = @(Get-FixtureSnapshot)
Invoke-FixtureUninstaller -Update
$updated = @(Get-FixtureSnapshot)
$linksKept = (Test-Path -LiteralPath $nested) -and (Test-Path -LiteralPath $linkedRoot)
if ((Compare-Object $before $updated -Property Path,SHA256) -or !$linksKept) { throw '/UPDATE must preserve the files and both links' }
Invoke-FixtureUninstaller
$deleted = @(Get-FixtureSnapshot)
$adjacent = @($before | Where-Object Path -match 'hino-ai-chat-neighbor|other-app')
$linksRemoved = !(Test-Path -LiteralPath $nested) -and !(Test-Path -LiteralPath $linkedRoot)
if ((Compare-Object $adjacent $deleted -Property Path,SHA256) -or !$linksRemoved) { throw 'Checked deletion affected files outside the Hino directories' }
$evidence = [pscustomobject]@{ Before = $before; Update = $updated; Delete = $deleted; UpdateLinksPreserved = $linksKept; NormalLinksRemoved = $linksRemoved }
if ($Output) { $evidence | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Output -Encoding utf8 }
"PASS /UPDATE retained $($updated.Count) files and both links. Checked normal cleanup retained $($deleted.Count) adjacent files and removed both links."
