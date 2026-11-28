# Hino 壁纸引擎 1.8.1

这个插件将 [DSH Wallpaper Engine](https://github.com/elysia395/dsh-wallpaper-engine) 1.4.2（提交 17f659a）移植到 Hino。它支持读取本机壁纸目录、渲染图片、视频、Web 和 Scene 壁纸，以及 Windows 系统频谱、媒体信息和侧栏与输入框玻璃效果。主对话区的遮罩由宿主控制。

## 准备媒体桥并打包

在仓库根目录用 PowerShell 运行。媒体桥使用上游 v0.1.5 的 Windows x64 运行件。

~~~powershell
$bin = 'plugins/wallpaper-engine/media/bin'
New-Item -ItemType Directory -Path $bin -Force | Out-Null
$exe = Join-Path $bin 'media-bridge.exe'
Invoke-WebRequest -Uri 'https://github.com/oneincase/media-bridge/releases/download/v0.1.5/media-bridge-win32-x64.exe' -OutFile $exe
if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne '61A7F6DD5D9B012ACEEBC4180D9B429B17CD519764C92EA217ACF3E63407EE0C') {
    throw '媒体桥 SHA-256 不匹配，停止打包'
}
powershell -NoProfile -ExecutionPolicy Bypass -File tools/pack-plugin.ps1 -Source plugins/wallpaper-engine -Output artifacts/wallpaper-engine-1.8.1.hino-plugin
~~~

在 Hino 的「设置 → 插件」安装生成的包，然后启用壁纸引擎并选择本机壁纸。WebWallGL、Scene 读取器和媒体桥的许可分别保存在 vendor 和 media 目录。
