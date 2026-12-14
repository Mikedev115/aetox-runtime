# The measuring half of one window: a process tree's peak working set, and the
# wall clock of a run, sampled the same way whichever runner is measured.
#
# Shared by window.ps1 (the gate of docs/adr/0004-ram-gate-is-tree-peak-vs-vitest.md)
# and pairs.ps1 (the equal-worker benchmark), so that a number from one script and
# a number from the other are the same measurement.

# Working set of a process and every descendant, in MB.
function Get-TreeMb([int]$root) {
  $all = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)
  $ids = New-Object 'System.Collections.Generic.HashSet[int]'
  [void]$ids.Add($root)
  do {
    $added = $false
    foreach ($p in $all) {
      $pp = [int]$p.ParentProcessId
      if ($pp -and $ids.Contains($pp) -and -not $ids.Contains([int]$p.ProcessId)) {
        [void]$ids.Add([int]$p.ProcessId)
        $added = $true
      }
    }
  } while ($added)
  $sum = 0L
  foreach ($p in $all) { if ($ids.Contains([int]$p.ProcessId)) { $sum += [int64]$p.WorkingSetSize } }
  [math]::Round($sum / 1MB, 1)
}

# Starts a process, samples its tree every 5 s, returns wall, exit and peak.
function Invoke-Sampled([string]$exe, [string[]]$argv, [string]$cwd, [string]$stdout, [string]$stderr) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $exe -WorkingDirectory $cwd -PassThru -NoNewWindow `
    -ArgumentList $argv -RedirectStandardOutput $stdout -RedirectStandardError $stderr
  $peak = 0.0
  while (-not $p.HasExited) {
    Start-Sleep -Seconds 5
    $mb = Get-TreeMb $p.Id
    if ($mb -gt $peak) { $peak = $mb }
  }
  $sw.Stop()
  $p.WaitForExit()
  [pscustomobject]@{ Wall = [math]::Round($sw.Elapsed.TotalSeconds, 1); Exit = $p.ExitCode; Peak = $peak }
}
