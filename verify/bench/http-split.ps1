# HTTP split: where does aetox-rt's node:http throughput cost live?
# Same fixture served through node:http (server.mjs) and through a plain
# node:net keep-alive responder (echo-net.mjs), per runtime (aetox-rt, node,
# bun). Measures req/s and the server process's CPU time during the load run:
#
#   pwsh -File verify/bench/http-split.ps1                    # 50 conns, 10 s, 3 runtimes x 2 fixtures
#   pwsh -File verify/bench/http-split.ps1 -Runs 3 -Seconds 5
#   pwsh -File verify/bench/http-split.ps1 -Only aetox-rt,net
#   pwsh -File verify/bench/http-split.ps1 -AllowNoisy        # a build is running: direction only
#
# Cores are split as in http.ps1: the server on 0-7, the load generator on
# 8-15. Every run line is printed and appended to .aetox-rt/tmp/http-split.log.
# Exit 1 if a server will not start, a load run errors, or a cargo/rustc/go/link
# process is alive when the measurement starts. -AllowNoisy turns that last one
# into a labelled, direction-only measurement; no gate passes it.
param(
  [string]$Rtd = "",
  [int]$Connections = 50,
  [int]$Seconds = 10,
  [int]$Runs = 1,
  [string]$Only = "",
  [switch]$AllowNoisy,
  [string]$NoisyNote = ""
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
# D1: the one flag every aetox-rt run below carries.
$Json = @('--json')
$bench = Join-Path $root '.aetox-rt\bench'
$logs = Join-Path $bench 'http-split'
$tmpDir = Join-Path $root '.aetox-rt\tmp'
$logFile = Join-Path $tmpDir 'http-split.log'
$loadExe = Join-Path $bench 'load.exe'
$loadSrc = Join-Path $root 'tools\src\bin\load.rs'
$httpFixture = Join-Path $root 'verify\fixtures\http\server.mjs'
$netFixture = Join-Path $root 'verify\fixtures\http\echo-net.mjs'
$bun = Join-Path $root '.tools\bun\bun-windows-x64\bun.exe'

New-Item -ItemType Directory -Force $bench, $logs, $tmpDir | Out-Null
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
if ($alive) {
  Write-Host 'WARNING: noisy — direction only; a build was running during this measurement'
  $note = if ($NoisyNote) { $NoisyNote } else { 'builders alive: ' + (($alive | ForEach-Object { $_.Name } | Sort-Object -Unique) -join ',') }
  Log "# NOISY (-AllowNoisy): $note"
}
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }

# -- Core split: server on the low half, load generator on the high half. ---
$cores = [Environment]::ProcessorCount
$half = [int][Math]::Floor($cores / 2)
$serverMask = [int64]([Math]::Pow(2, $half) - 1)
$loadMask = ([int64]([Math]::Pow(2, $cores) - 1)) - $serverMask
Write-Host ("cores {0}  server mask 0x{1:X} (0-{2})  load mask 0x{3:X} ({4}-{5})" -f $cores, $serverMask, ($half - 1), $loadMask, $half, ($cores - 1))
$serverCores = [double]$half

function Get-FreePort {
  $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $l.Start(); $p = ([System.Net.IPEndPoint]$l.LocalEndpoint).Port; $l.Stop(); $p
}

function Start-Server([string]$name, [string]$fixture, [int]$port) {
  switch ($name) {
    'aetox-rt' { $file = $Rtd; $argv = @('run') + $Json + @('--allow-net=127.0.0.1', '--allow-fs=.', '--timeout=120s', $fixture, "$port") }
    'node' { $file = 'node'; $argv = @($fixture, "$port") }
    'bun' { $file = $bun; $argv = @($fixture, "$port") }
    default { throw "unknown runtime $name" }
  }
  if (-not (Test-Path $file) -and $file -ne 'node') { throw "$name is missing at $file" }
  $tag = [System.IO.Path]::GetFileNameWithoutExtension($fixture)
  $out = Join-Path $logs "srv-$name-$tag.out"
  $err = Join-Path $logs "srv-$name-$tag.err"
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

$names = @('aetox-rt', 'node', 'bun')
$fixtures = @(
  [pscustomobject]@{ Name = 'http'; Path = $httpFixture }
  [pscustomobject]@{ Name = 'net'; Path = $netFixture }
)
if ($Only) {
  $tokens = @($Only -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
  $wantNames = @($tokens | Where-Object { $_ -in $names })
  $wantFixtures = @($tokens | Where-Object { $_ -in @('http', 'net') })
  $unknown = @($tokens | Where-Object { $_ -notin $names -and $_ -notin @('http', 'net') })
  if ($unknown.Count) { Write-Host ("FAIL: unknown -Only value(s): " + ($unknown -join ', ')); exit 1 }
  if ($wantNames.Count) { $names = @($names | Where-Object { $_ -in $wantNames }) }
  if ($wantFixtures.Count) { $fixtures = @($fixtures | Where-Object { $_.Name -in $wantFixtures }) }
}

$results = @{}
$failed = @()

# A runtime whose binary is absent is a named FAIL, not an exception thrown in
# the middle of a run.
$present = @()
foreach ($n in $names) {
  $path = switch ($n) { 'aetox-rt' { $Rtd } 'bun' { $bun } default { 'node' } }
  if ($n -ne 'node' -and -not (Test-Path $path)) { Write-Host "FAIL $n : missing $path"; $failed += $n }
  else { $present += $n }
}
$names = $present
if (-not $names.Count) { Write-Host 'FAIL: no runtime left to measure'; exit 1 }
foreach ($n in $names) {
  foreach ($fx in $fixtures) {
    $results["$n/$($fx.Name)"] = @{ rps = @(); pct = @(); cpu = @(); wall = @(); threads = @(); errors = @() }
  }
}

for ($r = 1; $r -le $Runs; $r++) {
  foreach ($fx in $fixtures) {
    $order = @()
    for ($i = 0; $i -lt $names.Count; $i++) { $order += $names[($r - 1 + $i) % $names.Count] }
    foreach ($name in $order) {
      $port = Get-FreePort
      $srv = $null
      $key = "$name/$($fx.Name)"
      $tag = $fx.Name
      try {
        $srv = Start-Server $name $fx.Path $port
        if (-not (Wait-Port $port $srv)) {
          $tail = (Get-Content (Join-Path $logs "srv-$name-$tag.err") -Raw -ErrorAction SilentlyContinue)
          Write-Host "FAIL $name $tag run ${r}: server never listened on $port"
          if ($tail) { Write-Host $tail }
          $failed += $name
          continue
        }
        $lout = Join-Path $logs "load-$name-$tag-$r.out"
        $lerr = Join-Path $logs "load-$name-$tag-$r.err"
        Remove-Item $lout, $lerr -ErrorAction SilentlyContinue
        $srv.Refresh()
        if ($srv.HasExited) {
          Write-Host "FAIL $name $tag run ${r}: server exited before load"
          $failed += $name
          continue
        }
        $cpuBefore = $srv.TotalProcessorTime.TotalSeconds
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $lp = Start-Process -FilePath $loadExe -ArgumentList @("http://127.0.0.1:$port/", "$Connections", "$($Seconds)s") `
          -PassThru -NoNewWindow -RedirectStandardOutput $lout -RedirectStandardError $lerr
        $lp.ProcessorAffinity = [IntPtr]$loadMask
        if (-not $lp.WaitForExit(($Seconds + 30) * 1000)) {
          $lp.Kill(); $lp.WaitForExit()
          $sw.Stop()
          Write-Host "FAIL $name $tag run ${r}: load generator timed out"
          $failed += $name
          continue
        }
        $sw.Stop()
        $wall = $sw.Elapsed.TotalSeconds
        $srv.Refresh()
        if ($srv.HasExited) {
          Write-Host "FAIL $name $tag run ${r}: server exited during load"
          $failed += $name
          continue
        }
        $cpuAfter = $srv.TotalProcessorTime.TotalSeconds
        $threads = $srv.Threads.Count
        $lines = @(Get-Content $lout -ErrorAction SilentlyContinue | Where-Object { $_ -match 'req/s' })
        if (-not $lines.Count) {
          Write-Host "FAIL $name $tag run ${r}: load generator printed nothing"
          $failed += $name
          continue
        }
        $line = $lines[-1]
        $rps = [double]([regex]::Match($line, '(\d+) req/s').Groups[1].Value)
        $errs = [int]([regex]::Match($line, 'errors=(\d+)').Groups[1].Value)
        $cpuSec = $cpuAfter - $cpuBefore
        $pct = if ($wall -gt 0) { $cpuSec / $wall / $serverCores * 100 } else { 0 }
        $results[$key].rps += $rps
        $results[$key].pct += $pct
        $results[$key].cpu += $cpuSec
        $results[$key].wall += $wall
        $results[$key].threads += $threads
        $results[$key].errors += $errs
        Log ("split {0} {1} run{2} req/s={3:F0} errors={4} cpu_sec={5:F3} wall={6:F2}s cpu_pct_8cores={7:F1}% threads={8}" -f $name, $tag, $r, $rps, $errs, $cpuSec, $wall, $pct, $threads)
        if ($errs -gt 0) { Write-Host "FAIL $name $tag run ${r}: $errs request errors"; $failed += $name }
      } finally {
        if ($srv -and -not $srv.HasExited) { $srv.Kill(); $srv.WaitForExit() }
      }
    }
  }
}

function Median($xs) {
  $s = @($xs | Sort-Object)
  if (-not $s.Count) { return $null }
  if ($s.Count % 2) { return $s[[int][Math]::Floor($s.Count / 2)] }
  return ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2
}

Log '---'
Log ("{0,-9} {1,-4} {2,10} {3,18} {4}" -f 'runtime', 'fx', 'req/s', 'cpu_pct_8cores', 'N')
foreach ($n in $names) {
  foreach ($fx in $fixtures) {
    $key = "$n/$($fx.Name)"
    $res = $results[$key]
    if (-not $res.rps.Count) { Log ("FAIL {0} {1}: no completed run" -f $n, $fx.Name); continue }
    $medRps = Median $res.rps
    $medPct = Median $res.pct
    Log ("{0,-9} {1,-4} {2,10:F0} {3,17:F1}% {4}" -f $n, $fx.Name, $medRps, $medPct, $res.rps.Count)
  }
}
if ($failed.Count) { Write-Host ("FAIL: {0}" -f (($failed | Sort-Object -Unique) -join ', ')); exit 1 }
Write-Host ('PASS: http split measured for ' + ($names -join ', '))
exit 0
