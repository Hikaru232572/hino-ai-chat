param(
    [Parameter(Mandatory)]
    [ValidateSet('Snapshot','Start','Close','Install','Update','UninstallDefault','ShowUninstaller','ShowUpdateUninstaller')]
    [string]$Action,
    [string]$Setup,
    [string]$Label
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$root = Join-Path $repo '.local/s7'
$install = Join-Path $root 'app'
$app = Join-Path $install 'hino-ai-chat.exe'
$uninstaller = Join-Path $install 'uninstall.exe'
$env:LOCALAPPDATA = Join-Path $root 'profile/local'
$env:APPDATA = Join-Path $root 'profile/roaming'
$env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $root 'profile/webview'
foreach ($dir in @($root, $install, (Join-Path $root 'profile'), $env:LOCALAPPDATA, $env:APPDATA)) {
    if ((Test-Path -LiteralPath $dir) -and ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Reparse point in isolated path: $dir"
    }
}
$registry = 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall'
$registered = @(Get-ChildItem -LiteralPath $registry | Get-ItemProperty | Where-Object DisplayName -eq 'hino AI Chat')
foreach ($record in $registered) {
    if ($record.InstallLocation.Trim('"') -ine $install -or $record.UninstallString.Trim('"') -ine $uninstaller) {
        throw 'A Hino installation outside the isolated S7 directory exists'
    }
}
$running = @(Get-Process hino-ai-chat -ErrorAction SilentlyContinue | Where-Object Path -ieq $app)
if ($running -and $Action -notin @('Close','Start')) { throw 'Close the isolated Hino app first' }

switch ($Action) {
    'Start' {
        if ($running) { throw 'The S7 application is already running' }
        if (Get-Process hino-ai-chat -ErrorAction SilentlyContinue) { throw 'Another Hino application is running' }
        $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-address=127.0.0.1 --remote-debugging-port=49414'
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
        if (Get-Command node.exe -ErrorAction SilentlyContinue) { throw 'Test PATH contains Node' }
        New-Item -ItemType Directory -Force -Path $env:WEBVIEW2_USER_DATA_FOLDER | Out-Null
        (Start-Process -FilePath $app -WorkingDirectory $install -PassThru).Id
    }
    'Close' {
        foreach ($process in $running) {
            if (!$process.CloseMainWindow() -or !$process.WaitForExit(15000)) { throw 'Isolated application did not close' }
        }
    }
    { $_ -in @('Install','Update') } {
        if (!$Setup) { throw 'Supply the candidate installer' }
        $arguments = @('/S')
        if ($Action -eq 'Update') { $arguments += '/UPDATE' }
        $arguments += "/D=$install"
        $file = (Get-Item -LiteralPath $Setup).FullName
        $process = Start-Process -FilePath $file -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
        if ($process.ExitCode -ne 0) { throw "NSIS exit $($process.ExitCode)" }
        $record = Get-ChildItem -LiteralPath $registry | Get-ItemProperty | Where-Object DisplayName -eq 'hino AI Chat'
        if ($record.InstallLocation.Trim('"') -ine $install) { throw 'Installer did not use the isolated path' }
        [pscustomobject]@{ Version = $record.DisplayVersion; InstallerSHA256 = (Get-FileHash -LiteralPath $file).Hash }
    }
    'UninstallDefault' {
        if (!$registered) { throw 'Isolated installation must be registered' }
        $process = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
        if ($process.ExitCode -ne 0 -or (Test-Path -LiteralPath $app)) { throw "Uninstall did not complete ($($process.ExitCode))" }
    }
    { $_ -in @('ShowUninstaller','ShowUpdateUninstaller') } {
        if (!$registered) { throw 'Isolated installation must be registered' }
        if ($Action -eq 'ShowUpdateUninstaller') {
            (Start-Process -FilePath $uninstaller -ArgumentList '/UPDATE' -WorkingDirectory $install -PassThru).Id
        } else {
            (Start-Process -FilePath $uninstaller -WorkingDirectory $install -PassThru).Id
        }
    }
    'Snapshot' {
        if ($Label -notmatch '^[a-z][a-z0-9-]+$') { throw 'Supply a lowercase evidence label' }
        $data = foreach ($base in @($env:LOCALAPPDATA, $env:APPDATA)) {
            if (!(Test-Path -LiteralPath $base)) { continue }
            Get-ChildItem -LiteralPath $base -File -Recurse -Force | Sort-Object FullName | ForEach-Object {
                [pscustomobject]@{ Path = [IO.Path]::GetRelativePath($root, $_.FullName).Replace('\','/'); Bytes = $_.Length; SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash }
            }
        }
        $dist = Join-Path $install 'resources/baishou/runtime/dist/index.cjs'
        $notice = Join-Path $install 'resources/baishou/legal/README.txt'
        $evidence = [pscustomobject]@{
            Label = $Label
            Version = $registered.DisplayVersion
            BackendSHA256 = if (Test-Path -LiteralPath $dist) { (Get-FileHash -LiteralPath $dist).Hash }
            NoticeSHA256 = if (Test-Path -LiteralPath $notice) { (Get-FileHash -LiteralPath $notice).Hash }
            Files = @($data)
        }
        $json = $evidence | ConvertTo-Json -Depth 4
        $json | Set-Content -LiteralPath (Join-Path $root "$Label.json") -Encoding utf8
        "$Label $($evidence.Version) $($evidence.Files.Count) files"
    }
}
