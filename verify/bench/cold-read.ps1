param(
  [string]$Files,
  [string]$SlowLog,
  [string]$Out
)

$ErrorActionPreference = 'Stop'
$inv = [System.Globalization.CultureInfo]::InvariantCulture

function Resolve-InputPath([string]$p) {
  if ([System.IO.Path]::IsPathRooted($p)) { return $p }
  return [System.IO.Path]::GetFullPath((Join-Path (Get-Location).Path $p))
}

if (-not $Files -and -not $SlowLog) {
  Write-Error 'cold-read.ps1 requires -Files <path> or -SlowLog <path>'
  exit 2
}

$outPath = $null
if ($Out) {
  $outPath = Resolve-InputPath $Out
  $outDir = [System.IO.Path]::GetDirectoryName($outPath)
  if ($outDir -and -not [System.IO.Directory]::Exists($outDir)) {
    [void][System.IO.Directory]::CreateDirectory($outDir)
  }
}

$script:logWriter = $null
if ($outPath) {
  $script:logWriter = [System.IO.StreamWriter]::new($outPath, $false, [System.Text.UTF8Encoding]::new($false))
}

function Emit([string]$line = '') {
  Write-Output $line
  if ($null -ne $script:logWriter) { $script:logWriter.WriteLine($line) }
}

$exitCode = 0
try {
  $sourceDesc = if ($Files) { "files=$Files" } else { "slowlog=$SlowLog" }
  Emit ("# cold-read.ps1 start={0} source={1}" -f (Get-Date).ToString('o'), $sourceDesc)

  $paths = New-Object System.Collections.Generic.List[string]
  if ($Files) {
    $filesPath = Resolve-InputPath $Files
    foreach ($line in [System.IO.File]::ReadAllLines($filesPath)) {
      $t = $line.Trim()
      if (-not $t -or $t.StartsWith('#')) { continue }
      $paths.Add($t)
    }
  }
  if ($SlowLog) {
    $slowPath = Resolve-InputPath $SlowLog
    $re = [regex]'^\s*timing slow-read\s+([0-9]+(?:\.[0-9]+)?)\s+(.+?)\s*$'
    foreach ($line in [System.IO.File]::ReadAllLines($slowPath)) {
      $m = $re.Match($line)
      if ($m.Success) { $paths.Add($m.Groups[2].Value.Trim()) }
    }
  }

  $existing = New-Object System.Collections.Generic.List[string]
  foreach ($p in $paths) {
    $full = Resolve-InputPath $p
    if ([System.IO.File]::Exists($full)) {
      $existing.Add($full)
    } else {
      Emit ("cold-read-missing {0}" -f $p)
    }
  }

  $count = $existing.Count
  if ($count -eq 0) {
    Emit 'cold-read files=0 total_bytes=0 pass1_ms=0.0 pass2_ms=0.0 avg_pass1_ms=0.00 avg_pass2_ms=0.00 max_pass1_ms=0.0 ()'
    $exitCode = 1
  } else {
    $freq = [System.Diagnostics.Stopwatch]::Frequency
    $pass1Ms = New-Object 'double[]' $count
    $ok = New-Object 'bool[]' $count
    $records = New-Object System.Collections.Generic.List[object]
    $totalBytes = [long]0
    $pass1Total = 0.0
    $pass1Count = 0
    $maxMs = -1.0
    $maxPath = ''

    for ($i = 0; $i -lt $count; $i++) {
      $p = $existing[$i]
      $t0 = [System.Diagnostics.Stopwatch]::GetTimestamp()
      try {
        $bytes = [System.IO.File]::ReadAllBytes($p)
        $len = $bytes.Length
        $bytes = $null
      } catch {
        Emit ("cold-read-error pass=1 path={0} error={1}" -f $p, $_.Exception.Message)
        continue
      }
      $t1 = [System.Diagnostics.Stopwatch]::GetTimestamp()
      $ms = ($t1 - $t0) * 1000.0 / $freq
      $ok[$i] = $true
      $pass1Ms[$i] = $ms
      $pass1Total += $ms
      $pass1Count++
      $totalBytes += $len
      $records.Add([pscustomobject]@{ Ms = $ms; Path = $p })
      if ($ms -gt $maxMs) { $maxMs = $ms; $maxPath = $p }
    }

    $pass2Total = 0.0
    $pass2Count = 0
    for ($i = 0; $i -lt $count; $i++) {
      if (-not $ok[$i]) { continue }
      $p = $existing[$i]
      $t0 = [System.Diagnostics.Stopwatch]::GetTimestamp()
      try {
        $bytes2 = [System.IO.File]::ReadAllBytes($p)
        $bytes2 = $null
      } catch {
        Emit ("cold-read-error pass=2 path={0} error={1}" -f $p, $_.Exception.Message)
        continue
      }
      $t1 = [System.Diagnostics.Stopwatch]::GetTimestamp()
      $pass2Total += ($t1 - $t0) * 1000.0 / $freq
      $pass2Count++
    }

    $avgPass1 = if ($pass1Count -gt 0) { $pass1Total / $pass1Count } else { 0.0 }
    $avgPass2 = if ($pass2Count -gt 0) { $pass2Total / $pass2Count } else { 0.0 }
    if ($pass1Count -eq 0) { $maxMs = 0.0 }

    $summary = [string]::Format(
      $inv,
      'cold-read files={0} total_bytes={1} pass1_ms={2:F1} pass2_ms={3:F1} avg_pass1_ms={4:F2} avg_pass2_ms={5:F2} max_pass1_ms={6:F1} ({7})',
      $pass1Count, $totalBytes, $pass1Total, $pass2Total, $avgPass1, $avgPass2, $maxMs, $maxPath)
    Emit $summary

    $slow = @($records | Sort-Object -Property Ms -Descending | Select-Object -First 10)
    foreach ($r in $slow) {
      Emit ([string]::Format($inv, 'cold-read-slow {0:F2} {1}', [double]$r.Ms, [string]$r.Path))
    }
    if ($pass1Count -eq 0) { $exitCode = 1 }
  }

  Emit ''
  Emit '### defender-status (Get-MpComputerStatus)'
  try {
    $st = Get-MpComputerStatus -ErrorAction Stop
    Emit ("RealTimeProtectionEnabled={0}" -f $st.RealTimeProtectionEnabled)
    Emit ("AntivirusEnabled={0}" -f $st.AntivirusEnabled)
    Emit ("BehaviorMonitorEnabled={0}" -f $st.BehaviorMonitorEnabled)
    Emit ("AMEngineVersion={0}" -f $st.AMEngineVersion)
    Emit ("AntivirusSignatureLastUpdated={0}" -f $st.AntivirusSignatureLastUpdated)
    if ($st.RealTimeProtectionEnabled) {
      Emit 'real_time_protection=ON'
    } else {
      Emit 'real_time_protection=OFF'
    }
  } catch {
    Emit ("<error: {0}>" -f $_.Exception.Message)
    Emit 'real_time_protection=unknown'
  }

  Emit ''
  Emit '### defender-performance-report (Get-MpPerformanceReport -TopFiles 20 -TopFilesPerCache 20)'
  try {
    $cmd = Get-Command Get-MpPerformanceReport -ErrorAction SilentlyContinue
    if (-not $cmd) {
      Emit '(cmdlet not available)'
    } else {
      $rep = & Get-MpPerformanceReport -TopFiles 20 -TopFilesPerCache 20 -ErrorAction Stop 2>&1 | Out-String -Width 240
      $lines = @($rep -split "`r?`n")
      while ($lines.Count -gt 0 -and $lines[-1] -eq '') {
        $lines = @($lines[0..($lines.Count - 2)])
      }
      if ($lines.Count -eq 0) {
        Emit '(no output)'
      } else {
        $take = [Math]::Min(30, $lines.Count)
        for ($i = 0; $i -lt $take; $i++) { Emit $lines[$i] }
        if ($lines.Count -gt 30) { Emit ("... ({0} more lines)" -f ($lines.Count - 30)) }
      }
    }
  } catch {
    Emit ("<error: {0}>" -f $_.Exception.Message)
  }

  Emit ''
  Emit '### defender-events (Microsoft-Windows-Windows Defender/Operational, last 15 minutes)'
  try {
    $since = (Get-Date).AddMinutes(-15)
    $events = @(Get-WinEvent -LogName 'Microsoft-Windows-Windows Defender/Operational' -MaxEvents 15 -ErrorAction Stop)
    $recent = @($events | Where-Object { $_.TimeCreated -ge $since })
    if ($recent.Count -eq 0) {
      Emit '(none in last 15 minutes)'
    } else {
      foreach ($ev in $recent) {
        Emit ([string]::Format($inv, '{0:o} id={1} level={2}', $ev.TimeCreated, $ev.Id, $ev.LevelDisplayName))
        $msg = $ev.Message
        if ($msg) {
          foreach ($ml in ($msg -split "`r?`n")) { Emit ('  ' + $ml.TrimEnd()) }
        }
      }
    }
  } catch {
    Emit ("<error: {0}>" -f $_.Exception.Message)
  }
} finally {
  if ($null -ne $script:logWriter) {
    $script:logWriter.Flush()
    $script:logWriter.Dispose()
    $script:logWriter = $null
  }
}

exit $exitCode
