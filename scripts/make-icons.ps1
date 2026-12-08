# Turns one square source PNG into the two icon sets the release ships:
# rust/assets/aetox.icns for the macOS bundle, and the per-size PNGs the Linux
# desktop entry points at. The Windows .ico is not made here: Windows needs the
# sizes the shell picks per DPI and rc.exe reads them straight out of the file
# the desktop app already publishes.
#
#   pwsh scripts/make-icons.ps1 -Source D:\Aetox\Aetox\desktop\build\appicon.png
#
# The source is the 1024x1024 mark the desktop app renders, so both sets come
# from the same drawing rather than from an upscaled 256.
param(
  [Parameter(Mandatory = $true)][string]$Source
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
# The hicolor tree stops at 512; the icns needs 1024 for ic10 (512 pt @2x).
$sizes = 16, 24, 32, 48, 64, 128, 256, 512
$render = $sizes + 1024

$img = [System.Drawing.Image]::FromFile($Source)
if ($img.Width -ne $img.Height) {
  throw "$Source is $($img.Width)x$($img.Height); a square source is required"
}

# Render each size once and keep the PNG bytes: the same bytes go into the icns
# chunks and into the hicolor tree, so the two platforms cannot drift apart.
$png = @{}
foreach ($size in $render) {
  $bmp = New-Object System.Drawing.Bitmap($size, $size)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
  $g.DrawImage($img, 0, 0, $size, $size)
  $g.Dispose()
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $png[$size] = $ms.ToArray()
  $ms.Dispose()
  $bmp.Dispose()
}
$img.Dispose()

# ICNS: 'icns' + total length, then chunks of type + length + payload. Every
# type written here takes PNG payloads, which is what macOS reads for anything
# Retina; the old uncompressed ARGB types are not needed.
$chunks = [ordered]@{
  'ic11' = 32   # 16 pt @2x
  'ic12' = 64   # 32 pt @2x
  'ic07' = 128  # 128 pt
  'ic13' = 256  # 128 pt @2x
  'ic08' = 256  # 256 pt
  'ic14' = 512  # 256 pt @2x
  'ic09' = 512  # 512 pt
  'ic10' = 1024 # 512 pt @2x
}
$body = New-Object System.IO.MemoryStream
foreach ($type in $chunks.Keys) {
  $data = $png[$chunks[$type]]
  $typeBytes = [Text.Encoding]::ASCII.GetBytes($type)
  $body.Write($typeBytes, 0, 4)
  $len = [BitConverter]::GetBytes([uint32]($data.Length + 8))
  [Array]::Reverse($len)
  $body.Write($len, 0, 4)
  $body.Write($data, 0, $data.Length)
}
$icns = New-Object System.IO.MemoryStream
$icns.Write([Text.Encoding]::ASCII.GetBytes('icns'), 0, 4)
$total = [BitConverter]::GetBytes([uint32]($body.Length + 8))
[Array]::Reverse($total)
$icns.Write($total, 0, 4)
$bodyBytes = $body.ToArray()
$icns.Write($bodyBytes, 0, $bodyBytes.Length)

$icnsOut = Join-Path $root 'rust/assets/aetox.icns'
[IO.File]::WriteAllBytes($icnsOut, $icns.ToArray())
"$icnsOut ($((Get-Item $icnsOut).Length) bytes, $($chunks.Count) chunks)"
$icns.Dispose(); $body.Dispose()

# Linux: the freedesktop icon theme layout, which is where a .desktop file's
# Icon= name is looked up.
foreach ($size in $sizes) {
  $dir = Join-Path $root "packaging/linux/share/icons/hicolor/${size}x${size}/apps"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $out = Join-Path $dir 'aetox-runtime.png'
  [IO.File]::WriteAllBytes($out, $png[$size])
}
"packaging/linux/share/icons/hicolor/*/apps/aetox-runtime.png ($($sizes.Count) sizes: $($sizes -join ', '))"
