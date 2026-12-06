# Starts the freshly built harness for a few seconds and reports whether its
# window exists, then closes it. A build that cannot draw is not a build.
$ErrorActionPreference = 'Stop'
$p = Start-Process 'D:\Aetox\aetox\aetox.exe' -PassThru
$handle = 0
$title = ''
for ($i = 0; $i -lt 30; $i++) {
  Start-Sleep -Seconds 1
  $p.Refresh()
  if ($p.HasExited) { break }
  if ($p.MainWindowHandle -ne 0) { $handle = $p.MainWindowHandle; $title = $p.MainWindowTitle; break }
}
Write-Output "alive=$(-not $p.HasExited) window=$handle title=$title"
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
