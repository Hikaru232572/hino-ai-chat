param(
  [Parameter(Mandatory = $true)][string]$Source,
  [string]$Output
)

$ErrorActionPreference = 'Stop'
$root = Get-Item -LiteralPath $Source
if (-not $root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
  throw 'Source 必须是实际的插件目录。'
}
$sourcePath = $root.FullName
$manifestPath = Join-Path $sourcePath 'manifest.json'
$manifestFile = Get-Item -LiteralPath $manifestPath
if ($manifestFile.Length -gt 256KB) { throw 'manifest.json 超过 256 KiB。' }
$manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
if ($manifest.manifestVersion -ne 1 -or $manifest.pluginApi -ne 1) {
  throw 'manifestVersion 与 pluginApi 必须为 1。'
}
if ($manifest.id -cnotmatch '^[a-z0-9]+(?:-[a-z0-9]+)*$' -or $manifest.id.Length -gt 64 -or
    $manifest.version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[A-Za-z0-9.-]{1,40})?$' -or
    [string]::IsNullOrWhiteSpace($manifest.name) -or $manifest.name.Length -gt 80) {
  throw '插件名称、ID 或版本无效。'
}

$files = [System.Collections.Generic.Dictionary[string,IO.FileInfo]]::new([StringComparer]::Ordinal)
$seen = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$expandedSize = 0L
foreach ($item in Get-ChildItem -LiteralPath $sourcePath -Recurse -Force) {
  $relative = $item.FullName.Substring($sourcePath.TrimEnd('\').Length + 1).Replace('\', '/')
  if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "插件包禁止符号链接或目录联接：$relative"
  }
  foreach ($piece in $relative.Split('/')) {
    if ($piece -match '[<>:"|?*\x00-\x1f]|[. ]$' -or $piece -match '^(CON|PRN|AUX|NUL|COM[1-9¹²³]|LPT[1-9¹²³])(\.|$)') {
      throw "路径不能安全地解包到 Windows：$relative"
    }
  }
  if (-not $seen.Add($relative)) { throw "路径在 Windows 上重复：$relative" }
  if ($item.PSIsContainer) { continue }
  $files.Add($relative, $item)
  $expandedSize += $item.Length
}
if ($files.Count -gt 5000 -or $expandedSize -gt 100MB) {
  throw '插件包最多包含 5000 个文件，解包后不得超过 100 MiB。'
}
$capabilities = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($capability in $manifest.capabilities) {
  if ($capability -cnotin @('appearance', 'ui', 'server', 'media') -or -not $capabilities.Add($capability)) {
    throw "能力未知或重复：$capability"
  }
}
foreach ($name in @('appearance', 'ui', 'server')) {
  $contribution = $manifest.$name
  if ($capabilities.Contains($name) -ne ($null -ne $contribution)) {
    throw "能力与入口声明不匹配：$name"
  }
  if ($null -eq $contribution) { continue }
  if ($name -eq 'appearance' -and $contribution.kind -ceq 'declarative') { continue }
  if ([string]::IsNullOrWhiteSpace($contribution.entry) -or -not $files.ContainsKey($contribution.entry)) {
    throw "找不到包内入口：$name / $($contribution.entry)"
  }
}

if (-not $Output) {
  $Output = Join-Path (Join-Path $PSScriptRoot '../.local/plugin-packages') ("{0}-{1}.hino-plugin" -f $manifest.id, $manifest.version)
}
$outputPath = [IO.Path]::GetFullPath($Output)
if ([IO.Path]::GetExtension($outputPath) -ine '.hino-plugin') {
  throw '输出文件扩展名必须为 .hino-plugin。'
}
if ($outputPath.StartsWith($sourcePath + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
  throw '输出文件必须位于插件源码目录之外。'
}
$outputDir = Split-Path -Parent $outputPath
New-Item -ItemType Directory -Force -Path $outputDir | Out-Null
$tempZip = Join-Path $outputDir ('.' + [guid]::NewGuid() + '.zip')
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
  $archive = [IO.Compression.ZipFile]::Open($tempZip, [IO.Compression.ZipArchiveMode]::Create)
  try {
    foreach ($relative in ($files.Keys | Sort-Object)) {
      [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
        $archive, $files[$relative].FullName, $relative, [IO.Compression.CompressionLevel]::Optimal
      ) | Out-Null
    }
  } finally {
    $archive.Dispose()
  }
  if ((Get-Item -LiteralPath $tempZip).Length -gt 100MB) { throw '压缩包超过 100 MiB。' }
  if ([IO.File]::Exists($outputPath)) {
    [IO.File]::Replace($tempZip, $outputPath, [NullString]::Value)
  } else {
    [IO.File]::Move($tempZip, $outputPath)
  }
} finally {
  if (Test-Path -LiteralPath $tempZip) { Remove-Item -LiteralPath $tempZip -Force }
}
Write-Output $outputPath
