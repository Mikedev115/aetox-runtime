# HTTP hello memory breakdown: where does the node:http hello server's peak
# working set come from? Same handler as verify/fixtures/http/server.mjs,
# instrumented to print process.memoryUsage()/v8 heap figures every 500 ms on
# stderr. Starts one aetox-rt server on cores 0-7, runs load.exe on cores 8-15,
# samples server WorkingSet64/PrivateMemorySize64/Threads every 200 ms during
# the load, and writes the numbers to .aetox-rt/tmp/http-mem.log.
param(
  [string]$Rtd = "",
  [int]$Connections = 50,
  [int]$Seconds = 10
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$Json = @('--json')
$bench = Join-Path $root '.aetox-rt\bench'
$logs = Join-Path $bench 'http-mem'
$tmpDir = Join-Path $root '.aetox-rt\tmp'
$logFile = Join-Path $tmpDir 'http-mem.log'
$loadExe = Join-Path $bench 'load.exe'
$fixture = Join-Path $root 'verify\fixtures\http\hello-mem.mjs'
$srvOut = Join-Path $logs 'srv.out'
$srvErr = Join-Path $logs 'srv.err'
$lout = Join-Path $logs 'load.out'
$lerr = Join-Path $logs 'load.err'

New-Item -ItemType Directory -Force $bench, $logs, $tmpDir | Out-Null
Remove-Item $lout, $lerr, $srvOut, $srvErr -ErrorAction SilentlyContinue
Set-Content -Path $logFile -Value '' -NoNewline

function Log([string]$text) {
  Write-Host $text
  Add-Content -Path $logFile -Value $text
}

function Head() {
  $sha = (& git -C $root rev-parse HEAD) 2>$null
  Write-Host "commit $sha"
  if (Test-Path $Rtd) { Write-Host "aetox-rt $((Get-Item $Rtd).LastWriteTime.ToString('u')) $Rtd" }
  else { Write-Host "aetox-rt MISSING $Rtd" }
  Write-Host "load generator: tools/src/bin/load.rs (the audit's keep-alive GET loop)"
  $alive = @(
    Get-Process cargo, rustc, link -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process -Filter "Name='go.exe'" -ErrorAction SilentlyContinue |
      Where-Object { $_.CommandLine -and $_.CommandLine -match '(?i)\bgo(\.exe)?"?\s+(build|test|vet|install|generate)(\s|$)' } |
      ForEach-Object { [pscustomobject]@{ Name = 'go'; Id = $_.ProcessId } }
  )
  if ($alive) { Write-Host ('builders alive: ' + (($alive | ForEach-Object { $_.Name }) -join ',')) }
  else { Write-Host 'builders alive: (none)' }
  return $alive
}

$alive = Head
if ($alive) {
  $warning = 'WARNING: noisy — builders alive: ' + (($alive | ForEach-Object { $_.Name } | Sort-Object -Unique) -join ',')
  Write-Host $warning
  Log "# $warning"
}
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }
if (-not (Test-Path $loadExe)) { Write-Host "FAIL: load generator missing at $loadExe"; exit 1 }

$cores = [Environment]::ProcessorCount
$half = [int][Math]::Floor($cores / 2)
$serverMask = [int64]([Math]::Pow(2, $half) - 1)
$loadMask = ([int64]([Math]::Pow(2, $cores) - 1)) - $serverMask
Write-Host ("cores {0}  server mask 0x{1:X} (0-{2})  load mask 0x{3:X} ({4}-{5})" -f $cores, $serverMask, ($half - 1), $loadMask, $half, ($cores - 1))

function Get-FreePort {
  $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $l.Start(); $p = ([System.Net.IPEndPoint]$l.LocalEndpoint).Port; $l.Stop(); $p
}

function Wait-Port([int]$port, $proc, [int]$timeoutSec = 40) {
  $until = (Get-Date).AddSeconds($timeoutSec)
  while ((Get-Date) -lt $until) {
    if ($proc.HasExited) { return $false }
    try {
      $c = [System.Net.Sockets.TcpClient]::new()
      $t = $c.ConnectAsync('127.0.0.1', $port)
      $ok = $t.Wait(300)
      $c.Close()
      if ($ok) { return $true }
    } catch { }
    Start-Sleep -Milliseconds 50
  }
  return $false
}

function Mb([double]$bytes) { return ('{0:F1}' -f ($bytes / 1MB)) }

$port = Get-FreePort
$srv = $null
try {
  $argv = @('run') + $Json + @('--allow-net=127.0.0.1', '--allow-fs=.', '--timeout=120s', $fixture, "$port")
  $srv = Start-Process -FilePath $Rtd -ArgumentList $argv -WorkingDirectory $root -PassThru -NoNewWindow `
    -RedirectStandardOutput $srvOut -RedirectStandardError $srvErr
  $srv.ProcessorAffinity = [IntPtr]$serverMask
  if (-not (Wait-Port $port $srv)) {
    $tail = (Get-Content $srvErr -Raw -ErrorAction SilentlyContinue)
    Write-Host "FAIL: server never listened on $port"
    if ($tail) { Write-Host $tail }
    exit 1
  }

  # -- Baseline: after listen, before load --------------------------------
  $srv.Refresh()
  if ($srv.HasExited) { Write-Host 'FAIL: server exited before load'; exit 1 }
  $baseWs = $srv.WorkingSet64
  $basePriv = $srv.PrivateMemorySize64
  $baseThreads = $srv.Threads.Count

  # -- Load run with 200 ms sampling --------------------------------------
  $lp = Start-Process -FilePath $loadExe -ArgumentList @("http://127.0.0.1:$port/", "$Connections", "$($Seconds)s") `
    -PassThru -NoNewWindow -RedirectStandardOutput $lout -RedirectStandardError $lerr
  $lp.ProcessorAffinity = [IntPtr]$loadMask
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $peakWs = 0; $peakPriv = 0; $peakThreads = 0
  $until = (Get-Date).AddSeconds($Seconds + 30)
  while (-not $lp.HasExited -and (Get-Date) -lt $until) {
    $srv.Refresh()
    if (-not $srv.HasExited) {
      if ($srv.WorkingSet64 -gt $peakWs) { $peakWs = $srv.WorkingSet64 }
      if ($srv.PrivateMemorySize64 -gt $peakPriv) { $peakPriv = $srv.PrivateMemorySize64 }
      $tc = $srv.Threads.Count
      if ($tc -gt $peakThreads) { $peakThreads = $tc }
    }
    Start-Sleep -Milliseconds 200
  }
  if (-not $lp.HasExited) { $lp.Kill(); $lp.WaitForExit() }
  $sw.Stop()
  $wall = $sw.Elapsed.TotalSeconds

  # -- Idle after load ----------------------------------------------------
  Start-Sleep -Seconds 1
  $srv.Refresh()
  $idleWs = $srv.WorkingSet64
  $idlePriv = $srv.PrivateMemorySize64
  $idleThreads = $srv.Threads.Count

  # -- Load result --------------------------------------------------------
  $lines = @(Get-Content $lout -ErrorAction SilentlyContinue | Where-Object { $_ -match 'req/s' })
  $rps = 0; $errs = 0
  if ($lines.Count) {
    $line = $lines[-1]
    $rps = [double]([regex]::Match($line, '(\d+) req/s').Groups[1].Value)
    $errs = [int]([regex]::Match($line, 'errors=(\d+)').Groups[1].Value)
  } else {
    Write-Host 'FAIL: load generator printed nothing'
  }

  # -- Parse every mem line from srv.err (and the --json event stream on
  # stdout, where process.stderr.write lands when --json is passed) ---------
  $errMem = @(Get-Content $srvErr -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_ -match '^\s*(mem .*)$') { $Matches[1] }
  })
  $outMem = @(Get-Content $srvOut -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_ -match '"ev":"err".*"text":"(mem [^"]*)"') { $Matches[1] }
  })
  $memLines = @($errMem) + @($outMem)
  $maxHeapUsed = 0.0; $maxHeapTotal = 0.0; $maxRss = 0.0
  $maxExternal = 0.0; $maxArrayBuf = 0.0; $maxTotalHeap = 0.0
  foreach ($ml in $memLines) {
    $v = [double]([regex]::Match($ml, 'heapUsed=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxHeapUsed) { $maxHeapUsed = $v }
    $v = [double]([regex]::Match($ml, 'heapTotal=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxHeapTotal) { $maxHeapTotal = $v }
    $v = [double]([regex]::Match($ml, 'rss=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxRss) { $maxRss = $v }
    $v = [double]([regex]::Match($ml, 'external=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxExternal) { $maxExternal = $v }
    $v = [double]([regex]::Match($ml, 'arrayBuffers=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxArrayBuf) { $maxArrayBuf = $v }
    $v = [double]([regex]::Match($ml, 'totalHeap=([\d.]+)').Groups[1].Value)
    if ($v -gt $maxTotalHeap) { $maxTotalHeap = $v }
  }
  $lastMem = if ($outMem.Count) { $outMem[-1] } elseif ($errMem.Count) { $errMem[-1] } else { '(none)' }

  Log ("mem-run req/s={0:F0} errors={1} wall={2:F2}s" -f $rps, $errs, $wall)
  Log ("mem-baseline ws_mb={0} private_mb={1} threads={2}" -f (Mb $baseWs), (Mb $basePriv), $baseThreads)
  Log ("mem-peak ws_mb={0} private_mb={1} threads={2}" -f (Mb $peakWs), (Mb $peakPriv), $peakThreads)
  Log ("mem-heap max_heapUsed_mb={0:F1} max_heapTotal_mb={1:F1} max_rss_mb={2:F1} max_external_mb={3:F1} max_arrayBuffers_mb={4:F1} max_totalHeap_mb={5:F1}" -f $maxHeapUsed, $maxHeapTotal, $maxRss, $maxExternal, $maxArrayBuf, $maxTotalHeap)
  Log ("mem-idle ws_mb={0} private_mb={1} threads={2}" -f (Mb $idleWs), (Mb $idlePriv), $idleThreads)
  Log ("mem-last {0}" -f $lastMem)
  Log ("mem-lines parsed={0}" -f $memLines.Count)
} finally {
  if ($srv -and -not $srv.HasExited) { $srv.Kill(); $srv.WaitForExit() }
}
if ($errs -gt 0) { Write-Host "FAIL: $errs request errors"; exit 1 }
exit 0
