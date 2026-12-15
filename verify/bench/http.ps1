# node:http hello — requests per second per runtime, one machine, one quiet window.
#
#   pwsh -File verify/bench/http.ps1                  # 50 conns, 3 runs x 8 s, 4 runtimes
#   pwsh -File verify/bench/http.ps1 -Runs 2 -Seconds 5
#   pwsh -File verify/bench/http.ps1 -AllowNoisy       # a build is running: direction only
#
# The load generator is the keep-alive GET loop the 2026-12-09 audit used (then
# a Go module, fixtures/audit/load), now tools/src/bin/load.rs, built to
# .aetox-rt/bench/load.exe. tools/src/bin/bench.rs is a different instrument
# (corpora wall clock), not this one — recorded in
# docs/reports/2026-12-10-overnight.md §Baseline.
#
# Cores are split per brief §3: the server on 0–7, the load generator on 8–15
# ((Get-Process -Id $pid).ProcessorAffinity), so neither steals the other's
# hyperthread. Prints one line per runtime per run, the median per runtime, and
# the two ratios the scoreboard reads (K6):
#
#   RATIO http aetox-rt/node 0.55
#   RATIO http aetox-rt/bun  0.84
#
# Every aetox-rt invocation passes --json (decision D1): today it is the event
# stream, once raw stdout lands it is the only flag that still gives it, and it
# reproduces today's bytes exactly — right on both sides of the merge. $Json is
# that flag, set once below.
#
# Exit 1 if a server will not start, a load run errors, or a cargo/rustc/go/link
# process is alive when the measurement starts. -AllowNoisy turns that last one
# into a labelled, direction-only measurement; no gate passes it.
param(
  [string]$Rtd = "",
  [int]$Connections = 50,
  [int]$Runs = 3,
  [int]$Seconds = 8,
  [string]$Only = "",
  [switch]$AllowNoisy
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
# D1: the one flag every aetox-rt run below carries.
$Json = @('--json')
$bench = Join-Path $root '.aetox-rt\bench'
$logs = Join-Path $bench 'http'
$loadExe = Join-Path $bench 'load.exe'
$loadSrc = Join-Path $root 'tools\src\bin\load.rs'
$server = Join-Path $root 'verify\fixtures\http\server.mjs'
$bun = Join-Path $root '.tools\bun\bun-windows-x64\bun.exe'
$deno = Join-Path $root '.tools\deno\deno.exe'

New-Item -ItemType Directory -Force $bench, $logs | Out-Null

function Head() {
  $sha = (& git -C $root rev-parse HEAD) 2>$null
  Write-Host "commit $sha"
  if (Test-Path $Rtd) { Write-Host "aetox-rt $((Get-Item $Rtd).LastWriteTime.ToString('u')) $Rtd" }
  else { Write-Host "aetox-rt MISSING $Rtd" }
  Write-Host "load generator: tools/src/bin/load.rs (the audit's keep-alive GET loop)"
  # Compilers, not programs written in Go: `go run` is a server, and only a
  # build verb on go.exe's own command line makes it a compiler.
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

# -- Build the load generator once, from its own source. --------------------
$rebuild = -not (Test-Path $loadExe)
if (-not $rebuild) { $rebuild = (Get-Item $loadSrc).LastWriteTime -gt (Get-Item $loadExe).LastWriteTime }
if ($rebuild) {
  Write-Host '== cargo build --bin load'
  Push-Location $root
  try { & cargo build --release -p aetox-dev-tools --bin load } finally { Pop-Location }
  if ($LASTEXITCODE -eq 0) { Copy-Item (Join-Path $root 'target\release\load.exe') $loadExe -Force }
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path $loadExe)) { Write-Host "FAIL: load generator did not build (exit $LASTEXITCODE)"; exit 1 }
}

$alive = Head
if ($alive -and -not $AllowNoisy) {
  Write-Host 'FAIL: cargo/rustc/go/link is running; this run is not a number (use -AllowNoisy for a direction-only number)'
  exit 1
}
if ($alive) { Write-Host 'WARNING: noisy — direction only; a build was running during this measurement' }
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }

# -- Core split: server on the low half, load generator on the high half. ---
$cores = [Environment]::ProcessorCount
$half = [int][Math]::Floor($cores / 2)
$serverMask = [int64]([Math]::Pow(2, $half) - 1)
$loadMask = ([int64]([Math]::Pow(2, $cores) - 1)) - $serverMask
Write-Host ("cores {0}  server mask 0x{1:X} (0-{2})  load mask 0x{3:X} ({4}-{5})" -f $cores, $serverMask, ($half - 1), $loadMask, $half, ($cores - 1))

function Get-FreePort {
  $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $l.Start(); $p = ([System.Net.IPEndPoint]$l.LocalEndpoint).Port; $l.Stop(); $p
}

function Start-Server([string]$name, [int]$port) {
  switch ($name) {
    'aetox-rt' { $file = $Rtd; $argv = @('run') + $Json + @('--allow-net=127.0.0.1', '--allow-fs=.', '--timeout=120s', $server, "$port") }
    'node' { $file = 'node'; $argv = @($server, "$port") }
    'bun' { $file = $bun; $argv = @($server, "$port") }
    'deno' { $file = $deno; $argv = @('run', '-q', '--allow-net=127.0.0.1', $server, "$port") }
    default { throw "unknown runtime $name" }
  }
  if (-not (Test-Path $file) -and $file -ne 'node') { throw "$name is missing at $file" }
  $out = Join-Path $logs "srv-$name.out"
  $err = Join-Path $logs "srv-$name.err"
  Remove-Item $out, $err -ErrorAction SilentlyContinue
  $p = Start-Process -FilePath $file -ArgumentList $argv -WorkingDirectory $root -PassThru -NoNewWindow `
    -RedirectStandardOutput $out -RedirectStandardError $err
  $p.ProcessorAffinity = [IntPtr]$serverMask
  return $p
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

$names = @('aetox-rt', 'node', 'bun', 'deno')
if ($Only) { $names = @($Only -split ',') }

$results = @{}
$peaks = @{}
$failed = @()

# A runtime whose binary is absent is a named FAIL, not an exception thrown in
# the middle of a run.
$present = @()
foreach ($n in $names) {
  $path = switch ($n) { 'aetox-rt' { $Rtd } 'bun' { $bun } 'deno' { $deno } default { 'node' } }
  if ($n -ne 'node' -and -not (Test-Path $path)) { Write-Host "FAIL $n : missing $path"; $failed += $n }
  else { $present += $n }
}
$names = $present
if (-not $names.Count) { Write-Host 'FAIL: no runtime left to measure'; exit 1 }
foreach ($n in $names) { $results[$n] = @(); $peaks[$n] = @() }

for ($r = 1; $r -le $Runs; $r++) {
  $order = @()
  for ($i = 0; $i -lt $names.Count; $i++) { $order += $names[($r - 1 + $i) % $names.Count] }
  foreach ($name in $order) {
    $port = Get-FreePort
    $srv = $null
    try {
      $srv = Start-Server $name $port
      if (-not (Wait-Port $port $srv)) {
        $tail = (Get-Content (Join-Path $logs "srv-$name.err") -Raw -ErrorAction SilentlyContinue)
        Write-Host "FAIL $name run ${r}: server never listened on $port"
        if ($tail) { Write-Host $tail }
        $failed += $name
        continue
      }
      $lout = Join-Path $logs "load-$name-$r.out"
      $lerr = Join-Path $logs "load-$name-$r.err"
      $lp = Start-Process -FilePath $loadExe -ArgumentList @("http://127.0.0.1:$port/", "$Connections", "$($Seconds)s") `
        -PassThru -NoNewWindow -RedirectStandardOutput $lout -RedirectStandardError $lerr
      $lp.ProcessorAffinity = [IntPtr]$loadMask
      $peak = 0
      $until = (Get-Date).AddSeconds($Seconds + 30)
      while (-not $lp.HasExited -and (Get-Date) -lt $until) {
        $srv.Refresh()
        if (-not $srv.HasExited -and $srv.WorkingSet64 -gt $peak) { $peak = $srv.WorkingSet64 }
        Start-Sleep -Milliseconds 200
      }
      if (-not $lp.HasExited) { $lp.Kill(); $lp.WaitForExit() }
      $lines = @(Get-Content $lout -ErrorAction SilentlyContinue | Where-Object { $_ -match 'req/s' })
      if (-not $lines.Count) {
        Write-Host "FAIL $name run ${r}: load generator printed nothing"
        $failed += $name
        continue
      }
      $line = $lines[-1]
      $rps = [double]([regex]::Match($line, '(\d+) req/s').Groups[1].Value)
      $errs = [int]([regex]::Match($line, 'errors=(\d+)').Groups[1].Value)
      $results[$name] += $rps
      $peaks[$name] += $peak
      Write-Host ("http {0,-9} run {1} {2,9:N0} req/s  errors={3}  peak {4,6:N1} MB" -f $name, $r, $rps, $errs, ($peak / 1MB))
      if ($errs -gt 0) { Write-Host "FAIL $name run ${r}: $errs request errors" }
    } finally {
      if ($srv -and -not $srv.HasExited) { $srv.Kill(); $srv.WaitForExit() }
    }
  }
}

Write-Host '---'
$medians = @{}
foreach ($n in $names) {
  $xs = @($results[$n] | Sort-Object)
  if (-not $xs.Count) { Write-Host "FAIL ${n}: no completed run"; continue }
  $med = if ($xs.Count % 2) { $xs[[int][Math]::Floor($xs.Count / 2)] } else { ($xs[$xs.Count / 2 - 1] + $xs[$xs.Count / 2]) / 2 }
  $medians[$n] = $med
  Write-Host ("http {0,-9} median {1,9:N0} req/s  N={2}  runs {3}" -f $n, $med, $xs.Count, (($xs | ForEach-Object { '{0:N0}' -f $_ }) -join ' '))
}
$peakMedians = @{}
foreach ($n in $names) {
  $px = @($peaks[$n] | Sort-Object)
  if (-not $px.Count) { continue }
  $pmed = if ($px.Count % 2) { $px[[int][Math]::Floor($px.Count / 2)] } else { ($px[$px.Count / 2 - 1] + $px[$px.Count / 2]) / 2 }
  $peakMedians[$n] = $pmed
  Write-Host ("rss  {0,-9} peak median {1,9:N1} MB  N={2}  runs {3}" -f $n, ($pmed / 1MB), $px.Count, (($px | ForEach-Object { '{0:N1}' -f ($_ / 1MB) }) -join ' '))
}
foreach ($other in @('node', 'bun')) {
  if ($medians.ContainsKey('aetox-rt') -and $medians.ContainsKey($other) -and $medians[$other] -gt 0) {
    Write-Host ("RATIO http aetox-rt/{0} {1:N2}" -f $other, ($medians['aetox-rt'] / $medians[$other]))
  }
}
foreach ($other in @('node', 'bun')) {
  if ($peakMedians.ContainsKey('aetox-rt') -and $peakMedians.ContainsKey($other) -and $peakMedians[$other] -gt 0) {
    Write-Host ("RSS ratio aetox-rt/{0} {1:N2}" -f $other, ($peakMedians['aetox-rt'] / $peakMedians[$other]))
  }
}
if ($failed.Count) { Write-Host ("FAIL: {0}" -f (($failed | Sort-Object -Unique) -join ', ')); exit 1 }
Write-Host ('PASS: http measured for ' + ($names -join ', '))
exit 0
