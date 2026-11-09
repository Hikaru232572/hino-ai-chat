Add-Type -AssemblyName System.Drawing
$iconRoot = Join-Path $PSScriptRoot '..\src-tauri\icons'
[IO.Directory]::CreateDirectory($iconRoot) | Out-Null
foreach ($size in @(32,128,256)) {
  $bitmap = [Drawing.Bitmap]::new($size,$size)
  $graphics = [Drawing.Graphics]::FromImage($bitmap)
  $graphics.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $graphics.Clear([Drawing.ColorTranslator]::FromHtml('#53644c'))
  $pen = [Drawing.Pen]::new([Drawing.ColorTranslator]::FromHtml('#faf9f6'),($size * 0.10))
  $pen.StartCap = [Drawing.Drawing2D.LineCap]::Round
  $pen.EndCap = [Drawing.Drawing2D.LineCap]::Round
  $graphics.DrawLine($pen,[single]($size*.34),[single]($size*.26),[single]($size*.34),[single]($size*.74))
  $path = [Drawing.Drawing2D.GraphicsPath]::new()
  $path.AddBezier([single]($size*.34),[single]($size*.53),[single]($size*.34),[single]($size*.36),[single]($size*.67),[single]($size*.36),[single]($size*.67),[single]($size*.56))
  $path.AddLine([single]($size*.67),[single]($size*.56),[single]($size*.67),[single]($size*.74))
  $graphics.DrawPath($pen,$path)
  $bitmap.Save((Join-Path $iconRoot "$($size)x$($size).png"),[Drawing.Imaging.ImageFormat]::Png)
  $path.Dispose(); $pen.Dispose(); $graphics.Dispose(); $bitmap.Dispose()
}
$png = [IO.File]::ReadAllBytes((Join-Path $iconRoot '256x256.png'))
$stream = [IO.File]::Create((Join-Path $iconRoot 'icon.ico'))
$writer = [IO.BinaryWriter]::new($stream)
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]1)
$writer.Write([byte]0); $writer.Write([byte]0); $writer.Write([byte]0); $writer.Write([byte]0)
$writer.Write([uint16]1); $writer.Write([uint16]32); $writer.Write([uint32]$png.Length); $writer.Write([uint32]22); $writer.Write($png)
$writer.Dispose()
