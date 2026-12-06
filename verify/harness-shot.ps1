# Starts the built harness, waits for its window, captures the screen, then
# closes it. The capture is the proof: a build whose window never draws is not
# a finished build, and a process handle alone does not show that.
param(
  [string]$Exe = 'D:\Aetox\aetox\aetox.exe',
  [string]$Out = 'D:\Aetox\aetox-runtime\.aetox-rt\tmp\harness-window.png',
  [int]$Settle = 12
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

$p = Start-Process $Exe -PassThru
for ($i = 0; $i -lt 40; $i++) {
  Start-Sleep -Milliseconds 750
  $p.Refresh()
  if ($p.HasExited) { break }
  if ($p.MainWindowHandle -ne 0) { break }
}
Start-Sleep -Seconds $Settle
$p.Refresh()
$handle = $p.MainWindowHandle
$title = $p.MainWindowTitle

$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
New-Item -ItemType Directory -Force (Split-Path -Parent $Out) | Out-Null
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose()
$bmp.Dispose()

Write-Output "alive=$(-not $p.HasExited) handle=$handle title=$title shot=$Out"
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
