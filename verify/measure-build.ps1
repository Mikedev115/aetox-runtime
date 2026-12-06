# Measures the two frontend builds on the same machine: vite's and aetox-rt's.
# WSL cannot run this project's vite at all (its node_modules was installed on
# Windows, so the Linux rollup binding is absent), which is why both sides are
# measured here.
#
# Wall is the stopwatch; peak is the summed working set of every node (vite) or
# aetox-rt (ours) process, sampled every 200 ms.
param(
  [string]$Frontend = 'D:\Aetox\aetox\desktop\frontend',
  [string]$Rtd = 'D:\Aetox\aetox-runtime\bin\aetox-rt.exe'
)
$ErrorActionPreference = 'Stop'

function Measure-Peak {
  param([string]$Name, [scriptblock]$Start)
  $peak = 0
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = & $Start
  while (-not $p.HasExited) {
    $sum = 0
    Get-Process -Name $Name -ErrorAction SilentlyContinue | ForEach-Object { $sum += $_.WorkingSet64 }
    if ($sum -gt $peak) { $peak = $sum }
    Start-Sleep -Milliseconds 200
  }
  $sw.Stop()
  [pscustomobject]@{
    wall_s  = [math]::Round($sw.Elapsed.TotalSeconds, 1)
    peak_mb = [math]::Round($peak / 1MB, 1)
    exit    = $p.ExitCode
  }
}

Set-Location $Frontend
Remove-Item -Recurse -Force dist -ErrorAction SilentlyContinue
Write-Output '--- vite'
Measure-Peak -Name node -Start { Start-Process -FilePath 'cmd.exe' -ArgumentList '/c npx vite build >nul 2>&1' -WorkingDirectory $Frontend -PassThru -WindowStyle Hidden }

Remove-Item -Recurse -Force dist -ErrorAction SilentlyContinue
Write-Output '--- aetox-rt'
Measure-Peak -Name aetox-rt -Start { Start-Process -FilePath $Rtd -ArgumentList "build --store=$Frontend --out=dist ." -WorkingDirectory $Frontend -PassThru -WindowStyle Hidden }
