# Turns the project mark (docs/assets/mark.svg) into every icon file the three
# platforms read: rust/assets/aetox.ico for the Windows PE resource, aetox.icns
# for the macOS bundle, and the per-size PNGs the Linux desktop entry points at.
# All of them come from the one SVG, so no platform can show a different drawing
# than the README does. Up to 32 px it is mark-small.svg, the same letter solid: the
# hollow line of the mark closes up there.
#
#   pwsh scripts/make-icons.ps1
#   pwsh scripts/make-icons.ps1 -Source docs/assets/mark.svg -Browser <msedge.exe>
#
# Rendering is Edge or Chrome in headless mode: the SVG is rasterised at each
# target size on the machine that cuts the release, so 16px is drawn at 16px
# rather than resampled from 1024. A window narrower than ~200px comes back a
# blank PNG on this engine, which is why every size renders in a window of at
# least 256px and is then cropped to its corner box.
param(
  [string]$Source = '',
  [string]$Browser = ''
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
if (-not $Source) { $Source = Join-Path $root 'docs/assets/mark.svg' }
$Source = (Resolve-Path $Source).Path
$SmallSource = Join-Path $root 'docs/assets/mark-small.svg'
$SmallUpTo = 32

function Find-Browser {
  $candidates = @(
    "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe",
    "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
    "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
    "${env:ProgramFiles(x86)}\Google\Chrome\Application\chrome.exe",
    "$env:LOCALAPPDATA\Google\Chrome\Application\chrome.exe"
  )
  foreach ($path in $candidates) {
    if ($path -and (Test-Path -LiteralPath $path)) { return $path }
  }
  throw 'No Edge or Chrome found; pass -Browser <path to msedge.exe or chrome.exe>'
}

if (-not $Browser) { $Browser = Find-Browser }
$Browser = (Resolve-Path $Browser).Path

# The .ico carries the sizes the shell picks per DPI: 20 at 125%, 24 at 150%,
# 40 at 250%, and 16/32/48/64/128/256 everywhere else. Windows has accepted PNG
# payloads in every entry since Vista, which is what this file has always used.
$icoSizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
# The hicolor tree stops at 512; the icns needs 1024 for ic10 (512 pt @2x).
$linuxSizes = 16, 24, 32, 48, 64, 128, 256, 512
$icnsChunks = [ordered]@{
  'ic11' = 32   # 16 pt @2x
  'ic12' = 64   # 32 pt @2x
  'ic07' = 128  # 128 pt
  'ic13' = 256  # 128 pt @2x
  'ic08' = 256  # 256 pt
  'ic14' = 512  # 256 pt @2x
  'ic09' = 512  # 512 pt
  'ic10' = 1024 # 512 pt @2x
}
$renderSizes = @($icoSizes + $linuxSizes + $icnsChunks.Values | Sort-Object -Unique)

$work = Join-Path ([IO.Path]::GetTempPath()) "aetox-icons-$PID"
New-Item -ItemType Directory -Force -Path $work | Out-Null

try {
  # One page, the size in the query string: writing a file per size would let
  # the copies drift from the SVG the README shows.
  function Write-Page([string]$from, [string]$name) {
  $svg = Get-Content -LiteralPath $from -Raw
  $svg = $svg -replace '^\s*<\?xml[^>]*\?>\s*', ''
  $html = @"
<!doctype html>
<meta charset="utf-8">
<style>
  html, body { margin: 0; padding: 0; background: transparent; overflow: hidden; }
  svg { display: block; }
</style>
$svg
<script>
  const size = Number(new URLSearchParams(location.search).get('size'));
  const mark = document.querySelector('svg');
  mark.setAttribute('width', size);
  mark.setAttribute('height', size);
</script>
"@
  $page = Join-Path $work $name
  Set-Content -LiteralPath $page -Value $html -Encoding utf8
  'file:///' + ($page -replace '\\', '/')
  }
  $largeUrl = Write-Page $Source 'mark.html'
  $smallUrl = Write-Page $SmallSource 'mark-small.html'

  # Rasterise one size and return its PNG bytes, already cropped to the box the
  # icon occupies at the page's top-left corner.
  function Render-Mark([int]$size) {
    $window = [Math]::Max($size, 256)
    $pageUrl = if ($size -le $SmallUpTo) { $smallUrl } else { $largeUrl }
    $shot = Join-Path $work "shot-$size.png"
    if (Test-Path -LiteralPath $shot) { Remove-Item -LiteralPath $shot }
    $profile = Join-Path $work "profile-$size"
    $browserArgs = @(
      '--headless', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
      '--disable-extensions', '--force-device-scale-factor=1',
      '--default-background-color=00000000', '--virtual-time-budget=1500',
      "--window-size=$window,$window", "--user-data-dir=$profile",
      "--screenshot=$shot", "$pageUrl`?size=$size"
    )
    & $Browser @browserArgs 2>&1 | Out-Null
    if (-not (Test-Path -LiteralPath $shot)) {
      throw "the browser wrote no screenshot for ${size}px ($Browser)"
    }
    $image = [System.Drawing.Image]::FromFile($shot)
    try {
      if ($image.Width -lt $size -or $image.Height -lt $size) {
        throw "the ${size}px render came back $($image.Width)x$($image.Height)"
      }
      $box = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
      $crop = $image.Clone($box, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
      try {
        # A blank frame is what a too-small window or a capture taken before the
        # first paint looks like, and it would ship an invisible icon.
        $opaque = 0
        for ($y = 0; $y -lt $size -and $opaque -eq 0; $y += [Math]::Max(1, [int]($size / 16))) {
          for ($x = 0; $x -lt $size; $x += [Math]::Max(1, [int]($size / 16))) {
            if ($crop.GetPixel($x, $y).A -gt 0) { $opaque = 1; break }
          }
        }
        if ($opaque -eq 0) { throw "the ${size}px render is fully transparent" }
        $stream = New-Object System.IO.MemoryStream
        $crop.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
        return ,$stream.ToArray()
      } finally { $crop.Dispose() }
    } finally { $image.Dispose() }
  }

  # Render each size once and keep the PNG bytes: the same bytes go into the
  # icns chunks, the ico entries and the hicolor tree, so the three platforms
  # cannot drift apart.
  $png = @{}
  foreach ($size in $renderSizes) { $png[$size] = Render-Mark $size }

  # ICO: header, one 16-byte directory entry per image, then the payloads.
  # Width and height are one byte each, with 0 meaning 256.
  $body = New-Object System.IO.MemoryStream
  $offset = 6 + 16 * $icoSizes.Count
  foreach ($size in $icoSizes) {
    $data = $png[$size]
    $dim = if ($size -ge 256) { 0 } else { $size }
    $body.WriteByte([byte]$dim)
    $body.WriteByte([byte]$dim)
    $body.WriteByte(0); $body.WriteByte(0)            # palette, reserved
    $planes = [BitConverter]::GetBytes([uint16]1)
    $bits = [BitConverter]::GetBytes([uint16]32)
    $length = [BitConverter]::GetBytes([uint32]$data.Length)
    $where = [BitConverter]::GetBytes([uint32]$offset)
    $body.Write($planes, 0, 2)
    $body.Write($bits, 0, 2)
    $body.Write($length, 0, 4)
    $body.Write($where, 0, 4)
    $offset += $data.Length
  }
  foreach ($size in $icoSizes) {
    $data = $png[$size]
    $body.Write($data, 0, $data.Length)
  }

  $ico = New-Object System.IO.MemoryStream
  $ico.Write([byte[]](0, 0), 0, 2)                    # reserved
  $ico.Write([BitConverter]::GetBytes([uint16]1), 0, 2)
  $ico.Write([BitConverter]::GetBytes([uint16]$icoSizes.Count), 0, 2)
  $bodyBytes = $body.ToArray()
  $ico.Write($bodyBytes, 0, $bodyBytes.Length)
  $icoOut = Join-Path $root 'rust/assets/aetox.ico'
  [IO.File]::WriteAllBytes($icoOut, $ico.ToArray())
  "$icoOut ($((Get-Item $icoOut).Length) bytes, $($icoSizes.Count) entries: $($icoSizes -join ', '))"
  $ico.Dispose(); $body.Dispose()

  # ICNS: 'icns' + total length, then chunks of type + length + payload. Every
  # type written here takes PNG payloads, which is what macOS reads for anything
  # Retina; the old uncompressed ARGB types are not needed.
  $body = New-Object System.IO.MemoryStream
  foreach ($type in $icnsChunks.Keys) {
    $data = $png[$icnsChunks[$type]]
    $body.Write([Text.Encoding]::ASCII.GetBytes($type), 0, 4)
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
  "$icnsOut ($((Get-Item $icnsOut).Length) bytes, $($icnsChunks.Count) chunks)"
  $icns.Dispose(); $body.Dispose()

  # Linux: the freedesktop icon theme layout, which is where a .desktop file's
  # Icon= name is looked up.
  foreach ($size in $linuxSizes) {
    $dir = Join-Path $root "packaging/linux/share/icons/hicolor/${size}x${size}/apps"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $out = Join-Path $dir 'aetox-runtime.png'
    [IO.File]::WriteAllBytes($out, $png[$size])
  }
  "packaging/linux/share/icons/hicolor/*/apps/aetox-runtime.png ($($linuxSizes.Count) sizes: $($linuxSizes -join ', '))"
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
