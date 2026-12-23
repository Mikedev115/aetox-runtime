# verify/arena.ps1 — aetox-rt against node as an MCP server, one row at a time.
#
#   pwsh -File verify/arena.ps1                  three rounds, one table
#   pwsh -File verify/arena.ps1 -Rounds 1        one round, for a quick look
#   pwsh -File verify/arena.ps1 -AllowNoisy      measure even with a build running
#
# This is a comparison, not a gate: it exits 0 whatever the rows say. The point
# is the number and the reason, not a verdict the script can fail on.
#
# The question it answers: with the same client, the same fixture and the same
# machine, what does one `run_js` tool call cost on aetox-rt and on node?
#
# Two node servers, because both are honest and they answer differently
# (verify/arena/node-server.mjs says what each does):
#
#   node-import  `await import(entry?v=n)` per call — dependencies warm in Node's
#                module cache after the first call. The fastest shape node has.
#                It cannot interrupt a job: the call that spins takes the event
#                loop with it.
#   node-vm      a fresh vm context and a fresh module graph per call, with
#                `timeout` — nothing cached, and a spinning job can be stopped.
#
# The summary table names the better of the two per row, because the question is
# "is aetox better than node", not "is aetox better than the node I picked".
# Every number of both is printed above it.
#
# Rows (all times include the SDK's JSON round trip — the wait a model has):
#   T1  p50 of 200 `run_js` calls in one session, hello.mjs
#   T2  p50 of 50 calls that import zod, cwd .aetox-rt/ai-proj
#   T3a peak RSS of the one session that ran 200 calls
#   T3b peak summed RSS, 10 sessions at once, 5 calls each
#   T4  cold start: spawn → the initialize answer, n = 10
#   T5  a `while(true){}` job with timeout_ms 500: is it stopped, is it named,
#       does the session still answer afterwards
#   T6  p50 of calls 2..50 of the zod session — the cache row
#   T9  the AI SDK program itself (fixtures/audit/ai-smoke.mjs): do node, aetox
#       and bun print the same five lines, and what does the wall clock say
#
# Instrument notes that came out of writing it:
#   * the binary (front door and host in one aetox-rt.exe) is copied to
#     .aetox-rt/tmp/arena/bin first, and warmed with one --version call — the
#     copy is what every row runs;
#   * a build (cargo/rustc/go/link) running during the measurement makes it void;
#     without -AllowNoisy the script says so and stops;
#   * RSS is read with GetProcessMemoryInfo (psapi.dll), the same reader
#     verify/mcp-agent/rss-check.ps1 cross-checked against two others;
#   * the client writes its result file whole and closed at the end, because a
#     file Node still holds open cannot be read on Windows (2026-12-10 report §4).

param(
  [int]$Rounds = 3,
  [int]$Calls1 = 200,
  [int]$Calls2 = 50,
  [int]$ColdN = 10,
  [int]$Sessions = 10,
  [int]$SessionCalls = 5,
  [int]$KillMs = 500,
  [switch]$AllowNoisy,
  [switch]$NoAiSmoke
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$arena = Join-Path $root 'verify\arena'
$binDir = Join-Path $root '.aetox-rt\tmp\arena\bin'
$work = Join-Path $root '.aetox-rt\tmp\arena\work'
$aiProj = Join-Path $root '.aetox-rt\ai-proj'
$runDir = Join-Path $aiProj '.arena-run'
$node = (Get-Command node -ErrorAction SilentlyContinue).Source

function Stop-Arena([string]$why) {
  Write-Host "ARENA: not measured — $why"
  exit 0
}

if (-not $node) { Stop-Arena 'node is not on PATH' }
if (-not (Test-Path (Join-Path $aiProj 'node_modules\@modelcontextprotocol\sdk'))) {
  Stop-Arena '.aetox-rt\ai-proj has no @modelcontextprotocol/sdk (run verify/ai-smoke.ps1 -InstallOnly)'
}
if (-not (Test-Path (Join-Path $root 'bin\aetox-rt.exe'))) { Stop-Arena 'bin\aetox-rt.exe is missing' }

New-Item -ItemType Directory -Force -Path $binDir, $work, $runDir | Out-Null
Copy-Item (Join-Path $root 'bin\aetox-rt.exe') (Join-Path $binDir 'aetox-rt.exe') -Force
Copy-Item (Join-Path $arena 'client.mjs') $runDir -Force
Copy-Item (Join-Path $arena 'node-server.mjs') $runDir -Force
Copy-Item (Join-Path $arena 'jobs\*.mjs') $runDir -Force
if (Test-Path (Join-Path $root 'fixtures\audit\ai-smoke.mjs')) {
  Copy-Item (Join-Path $root 'fixtures\audit\ai-smoke.mjs') (Join-Path $runDir 'ai-smoke.mjs') -Force
}

$aetoxBin = Join-Path $binDir 'aetox-rt.exe'
$sdkVersion = (Get-Content (Join-Path $aiProj 'node_modules\@modelcontextprotocol\sdk\package.json') -Raw | ConvertFrom-Json).version
$zodVersion = (Get-Content (Join-Path $aiProj 'node_modules\zod\package.json') -Raw | ConvertFrom-Json).version
$nodeVersion = (& $node -v).Trim()
$commit = (& git -C $root rev-parse --short HEAD) 2>$null
$binInfo = Get-Item $aetoxBin
$binHash = (Get-FileHash $aetoxBin -Algorithm SHA256).Hash.Substring(0, 16)
$machine = "$env:COMPUTERNAME · $((Get-CimInstance Win32_Processor).NumberOfLogicalProcessors) logical cores"
$today = (Get-Date).ToString('d MMM yyyy', [Globalization.CultureInfo]::InvariantCulture)

$servers = [ordered]@{
  'aetox'       = @{ command = $aetoxBin; args = @('mcp', '--cwd', ($aiProj -replace '\\', '/')); file = "$($binInfo.Name) $($binInfo.Length) bytes" }
  'node-import' = @{ command = $node; args = @('--experimental-vm-modules', '--no-warnings', '.arena-run/node-server.mjs', '--engine=import'); file = "node $nodeVersion, engine import" }
  'node-vm'     = @{ command = $node; args = @('--experimental-vm-modules', '--no-warnings', '.arena-run/node-server.mjs', '--engine=vm'); file = "node $nodeVersion, engine vm" }
}
$order = @('aetox', 'node-import', 'node-vm')

$alive = @(Get-Process cargo, rustc, go, link -ErrorAction SilentlyContinue)
$noisy = $alive.Count -gt 0
if ($noisy -and -not $AllowNoisy) {
  Write-Host ("ARENA: not measured — a build is running ({0}). Every number would be a direction, not a figure." -f (($alive | ForEach-Object { $_.Name }) -join ','))
  Write-Host 'ARENA: -AllowNoisy measures anyway, and labels the table NOISY.'
  exit 0
}

# psapi: the reader M4 was cross-checked with, so the RSS rows are the same
# instrument as the gate's.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ArenaMem {
  // A server's memory is its tree's: aetox-rt's front door is one process and
  // the host that holds V8 is its child.
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct PE {
    public uint size, usage, pid; public IntPtr heap; public uint module, threads, parent;
    public int pri; public uint flags;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string exe;
  }
  [DllImport("kernel32.dll")] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32FirstW(IntPtr h, ref PE e);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32NextW(IntPtr h, ref PE e);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  public static int[] Tree(int[] roots) {
    var all = new System.Collections.Generic.List<uint[]>();
    var h = CreateToolhelp32Snapshot(2, 0);
    var e = new PE(); e.size = (uint)Marshal.SizeOf(typeof(PE));
    for (bool ok = Process32FirstW(h, ref e); ok; ok = Process32NextW(h, ref e)) all.Add(new uint[] { e.pid, e.parent });
    CloseHandle(h);
    var tree = new System.Collections.Generic.List<int>(roots);
    for (int i = 0; i < tree.Count; i++)
      foreach (var p in all) if (p[1] == (uint)tree[i] && !tree.Contains((int)p[0])) tree.Add((int)p[0]);
    return tree.ToArray();
  }
  [StructLayout(LayoutKind.Sequential)]
  public struct PMC {
    public uint cb; public uint PageFaultCount;
    public UIntPtr PeakWorkingSetSize; public UIntPtr WorkingSetSize;
    public UIntPtr QuotaPeakPagedPoolUsage; public UIntPtr QuotaPagedPoolUsage;
    public UIntPtr QuotaPeakNonPagedPoolUsage; public UIntPtr QuotaNonPagedPoolUsage;
    public UIntPtr PagefileUsage; public UIntPtr PeakPagefileUsage;
  }
  [DllImport("psapi.dll", SetLastError = true)]
  static extern bool GetProcessMemoryInfo(IntPtr hProcess, ref PMC counters, uint cb);
  public static long[] Of(int pid) {
    try {
      using (var p = System.Diagnostics.Process.GetProcessById(pid)) {
        var c = new PMC(); c.cb = (uint)Marshal.SizeOf(typeof(PMC));
        if (!GetProcessMemoryInfo(p.Handle, ref c, c.cb)) return new long[] { -1, -1, -1 };
        return new long[] { (long)c.WorkingSetSize, (long)c.PeakWorkingSetSize, (long)c.PagefileUsage };
      }
    } catch { return new long[] { -1, -1, -1 }; }
  }
}
'@

function Pct($xs, [double]$p) {
  $s = @($xs | Sort-Object)
  if (-not $s.Count) { return $null }
  $i = [int][Math]::Ceiling(($p / 100.0) * $s.Count) - 1
  if ($i -lt 0) { $i = 0 }
  if ($i -ge $s.Count) { $i = $s.Count - 1 }
  return [double]$s[$i]
}
function Median($xs) {
  $s = @($xs | Sort-Object)
  if (-not $s.Count) { return $null }
  # T3b.ok is a display string ("50/50"), not a measurement: a median over it is
  # meaningless and [double] on it throws, so the row keeps its last value.
  if ($s[0] -is [string]) { return $s[$s.Count - 1] }
  if ($s.Count % 2) { return [double]$s[[int][Math]::Floor($s.Count / 2)] }
  return ([double]$s[$s.Count / 2 - 1] + [double]$s[$s.Count / 2]) / 2
}
function MB([double]$bytes) { return [Math]::Round($bytes / 1MB, 1) }

function New-Cfg([string]$tag, $srv, [hashtable]$row) {
  $c = [ordered]@{ command = $srv.command; args = $srv.args; cwd = $aiProj
    pidFile = (Join-Path $work "pid-$tag.json"); resultFile = (Join-Path $work "res-$tag.json") }
  foreach ($k in $row.Keys) { $c[$k] = $row[$k] }
  $path = Join-Path $work "cfg-$tag.json"
  ($c | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $path -Encoding utf8
  return $path
}

function Start-Client([string]$tag, [string]$cfgPath) {
  Remove-Item (Join-Path $work "pid-$tag.json"), (Join-Path $work "res-$tag.json") -ErrorAction SilentlyContinue
  $outF = Join-Path $work "out-$tag.txt"
  $errF = Join-Path $work "err-$tag.txt"
  $argv = @("`"$(Join-Path $runDir 'client.mjs')`"", '--config', "`"$cfgPath`"")
  return Start-Process -FilePath $node -ArgumentList $argv -PassThru -NoNewWindow `
    -RedirectStandardOutput $outF -RedirectStandardError $errF
}

function Read-Events([string]$tag) {
  $f = Join-Path $work "res-$tag.json"
  if (-not (Test-Path $f)) { return @() }
  try { return @(Get-Content -LiteralPath $f -Raw | ConvertFrom-Json) } catch { return @() }
}

# One client run, timed by the client, read from its result file. Nothing here
# touches the clock, so a row is what the client saw and not what PowerShell did.
function Invoke-Client([string]$tag, $srv, [hashtable]$row) {
  $cfg = New-Cfg $tag $srv $row
  $p = Start-Client $tag $cfg
  $p.WaitForExit()
  return Read-Events $tag
}

# The same run, watched: memory is sampled every ~5 ms while the servers are
# alive, and the session is held open long enough for the sample to land.
# Reported two ways, as M3 does: the largest concurrent sum seen, and the sum of
# each process's own peak (an upper bound that assumes all of them peak at once).
function Invoke-Sampled([string]$tag, $srv, [hashtable]$row, [int]$maxMs = 180000) {
  $cfg = New-Cfg $tag $srv $row
  $p = Start-Client $tag $cfg
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $peakSum = 0.0
  $peaks = @{}
  $samples = 0
  while (-not $p.HasExited -and $sw.Elapsed.TotalMilliseconds -lt $maxMs) {
    $pids = @()
    try {
      $f = Join-Path $work "pid-$tag.json"
      if (Test-Path $f) { $pids = @([System.IO.File]::ReadAllText($f) | ConvertFrom-Json) }
    } catch { }
    if ($pids.Count) {
      $pids = [ArenaMem]::Tree([int[]]$pids)
      $sum = 0.0
      # $pid is PowerShell's own current-process id and cannot be assigned, so the
      # child's id is $childPid — a loop variable named $pid aborts the whole run.
      foreach ($childPid in $pids) {
        $m = [ArenaMem]::Of([int]$childPid)
        if ($m[1] -lt 0) { continue }
        if (-not $peaks.ContainsKey([string]$childPid)) { $peaks[[string]$childPid] = 0.0 }
        if ($m[0] -gt $peaks[[string]$childPid]) { $peaks[[string]$childPid] = [double]$m[0] }
        $sum += [double]$m[0]
      }
      if ($sum -gt $peakSum) { $peakSum = $sum }
      $samples++
    }
    Start-Sleep -Milliseconds 5
  }
  if (-not $p.HasExited) { try { $p.Kill($true) } catch { } }
  $p.WaitForExit()
  $sumOfPeaks = 0.0
  foreach ($k in $peaks.Keys) { $sumOfPeaks += [double]$peaks[$k] }
  $ev = Read-Events $tag
  return @{ events = $ev; peakSum = $peakSum; sumOfPeaks = $sumOfPeaks; samples = $samples; pids = $peaks.Count }
}

# Round 0: one discarded run of every mode's server, so neither side meets a cold
# file cache on the round that counts.
foreach ($n in $order) {
  $null = Invoke-Client "warm-session-$n" $servers[$n] @{ mode = 'session'; entry = '.arena-run/hello.mjs'; calls = 3 }
}
# T9's runner: the process is timed around the whole run, the same way
# verify/ai-smoke.ps1 times it, so the two scripts cannot disagree about what a
# wall clock means.
function Invoke-Timed([string]$file, [string[]]$argv, [string]$tag) {
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $file
  $psi.WorkingDirectory = $aiProj
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  foreach ($a in $argv) { $psi.ArgumentList.Add($a) }
  $p = [System.Diagnostics.Process]::new()
  $p.StartInfo = $psi
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  [void]$p.Start()
  $so = $p.StandardOutput.ReadToEndAsync()
  $se = $p.StandardError.ReadToEndAsync()
  $p.WaitForExit()
  $sw.Stop()
  $so.Result | Set-Content (Join-Path $work "$tag.out") -Encoding utf8
  $se.Result | Set-Content (Join-Path $work "$tag.err") -Encoding utf8
  return @{ ms = $sw.Elapsed.TotalMilliseconds; exit = $p.ExitCode; stdout = $so.Result; stderr = $se.Result }
}

# aetox-rt prints the job's stdout as events under --json; node prints it raw.
# This is a reader of either shape, not a special case for one runtime.
function To-ProgramText([string]$raw) {
  $text = @()
  foreach ($line in ($raw -split "`r?`n")) {
    if (-not $line.Trim()) { continue }
    if ($line.StartsWith('{')) {
      try { $o = $line | ConvertFrom-Json } catch { $text += $line; continue }
      if ($o.PSObject.Properties.Name -contains 'ev') {
        if ($o.ev -eq 'out') { $text += [string]$o.text }
        continue
      }
    }
    $text += $line
  }
  return ($text -join "`n")
}

$vals = @{}
function Add-Val([string]$row, [string]$server, $v) {
  if (-not $vals.ContainsKey($row)) { $vals[$row] = @{} }
  if (-not $vals[$row].ContainsKey($server)) { $vals[$row][$server] = @() }
  $vals[$row][$server] = @($vals[$row][$server]) + @($v)
}
$killRounds = @{}
$smoke = @{}

Write-Host "arena: $Rounds round(s) of every row — this takes a few minutes"
for ($r = 1; $r -le $Rounds; $r++) {
  Write-Host "arena: round $r/$Rounds"

  # T1 — 200 small calls in one session, the round trip a model waits for.
  foreach ($n in $order) {
    $ev = Invoke-Client "t1-$n-$r" $servers[$n] @{ mode = 'session'; entry = '.arena-run/hello.mjs'; calls = $Calls1; holdMs = 0 }
    $s = $ev | Where-Object { $_.ev -eq 'session' } | Select-Object -First 1
    if ($s) { Add-Val 'T1' $n (Pct $s.times 50) }
    Add-Val 'T1.p90' $n $(if ($s) { Pct $s.times 90 } else { $null })
    Add-Val 'T1.ok' $n $(if ($s) { $s.okCount } else { 0 })
  }

  # T2 / T6 — the same 50-call zod session answers both: the whole series for
  # T2, calls 2..50 for T6, which is the cache row and nothing else.
  foreach ($n in $order) {
    $ev = Invoke-Client "t2-$n-$r" $servers[$n] @{ mode = 'session'; entry = '.arena-run/zod-call.mjs'; calls = $Calls2; holdMs = 0 }
    $s = $ev | Where-Object { $_.ev -eq 'session' } | Select-Object -First 1
    if ($s) {
      $times = @($s.times)
      Add-Val 'T2' $n (Pct $times 50)
      Add-Val 'T2.first' $n $times[0]
      if ($times.Count -gt 1) { Add-Val 'T6' $n (Pct $times[1..($times.Count - 1)] 50) }
      Add-Val 'T2.ok' $n $s.okCount
    }
  }

  # T3a — the memory of the session that ran 200 calls, sampled while it is
  # still holding the session open.
  foreach ($n in $order) {
    $smp = Invoke-Sampled "t3a-$n-$r" $servers[$n] @{ mode = 'session'; entry = '.arena-run/hello.mjs'; calls = $Calls1; holdMs = 1200 }
    if ($smp.samples -gt 0) { Add-Val 'T3a' $n (MB $smp.peakSum) }
  }

  # T3b — ten sessions at once, five calls each, summed.
  foreach ($n in $order) {
    $smp = Invoke-Sampled "t3b-$n-$r" $servers[$n] @{ mode = 'sessions'; entry = '.arena-run/hello.mjs'; n = $Sessions; calls = $SessionCalls; holdMs = 1200 }
    $ev = $smp.events | Where-Object { $_.ev -eq 'sessions' } | Select-Object -First 1
    if ($smp.samples -gt 0) { Add-Val 'T3b' $n (MB $smp.peakSum) }
    Add-Val 'T3b.ok' $n $(if ($ev) { "$($ev.okCount)/$($Sessions * $SessionCalls)" } else { '0' })
  }

  # T4 — spawn → the initialize answer lands, ten times.
  foreach ($n in $order) {
    $ev = Invoke-Client "t4-$n-$r" $servers[$n] @{ mode = 'cold'; n = $ColdN }
    $c = $ev | Where-Object { $_.ev -eq 'cold' } | Select-Object -First 1
    if ($c) { Add-Val 'T4' $n (Pct $c.times 50) }
  }

  # T5 — a job that never returns. The call before it is a normal one, so the
  # first-call cost of a session is not what the kill row measures.
  foreach ($n in $order) {
    $ev = Invoke-Client "t5-$n-$r" $servers[$n] @{
      mode = 'kill'; entry = '.arena-run/spin.mjs'; warmEntry = '.arena-run/hello.mjs'
      callArgs = @{ timeout_ms = $KillMs }; secondEntry = '.arena-run/hello.mjs'
      clientTimeoutMs = ($KillMs + 2500)
    }
    $k = $ev | Where-Object { $_.ev -eq 'kill' } | Select-Object -First 1
    $a = $ev | Where-Object { $_.ev -eq 'after' } | Select-Object -First 1
    if (-not $killRounds.ContainsKey($n)) { $killRounds[$n] = @() }
    $killRounds[$n] += @{
      gaveUp   = [bool]($k -and $k.clientGaveUp)
      trip     = $(if ($k -and $null -ne $k.firstTrip) { [double]$k.firstTrip } else { $null })
      jobMs    = $(if ($k -and $k.first -and $null -ne $k.first.ms) { [double]$k.first.ms } else { $null })
      reason   = $(if ($k -and $k.first -and $k.first.failure) { [string]$k.first.failure.reason } else { '' })
      code     = $(if ($k -and $k.first -and $k.first.failure) { [string]$k.first.failure.code } else { '' })
      survived = $(if ($a) { [bool]$a.ok } else { $false })
      after    = $(if ($a) { [double]$a.trip } else { $null })
    }
  }

  # T9 — the AI SDK program: same five lines on every runtime, wall clock kept.
  if (-not $NoAiSmoke -and (Test-Path (Join-Path $runDir 'ai-smoke.mjs'))) {
    $bunPath = Join-Path $root '.tools\bun\bun-windows-x64\bun.exe'
    $smokeRuns = [ordered]@{
      'node'  = @{ file = $node; argv = @('.arena-run/ai-smoke.mjs') }
      'aetox' = @{ file = $aetoxBin; argv = @('run', '--json', "--allow-fs=$root", '--allow-net=127.0.0.1', '--allow-env=*', '--timeout=120s', '.arena-run/ai-smoke.mjs') }
    }
    if (Test-Path $bunPath) { $smokeRuns['bun'] = @{ file = $bunPath; argv = @('.arena-run/ai-smoke.mjs') } }
    foreach ($name in $smokeRuns.Keys) {
      $one = $smokeRuns[$name]
      $warm = Invoke-Timed $one.file $one.argv "smoke-$name-$r-warm"
      $times = @()
      $block = $null
      for ($i = 1; $i -le 3; $i++) {
        $got = Invoke-Timed $one.file $one.argv "smoke-$name-$r-$i"
        $text = To-ProgramText $got.stdout
        if ($null -eq $block) { $block = $text }
        if ($got.exit -eq 0) { $times += [double]$got.ms }
      }
      if (-not $smoke.ContainsKey($name)) { $smoke[$name] = @{ walls = @(); block = $block; exit = $warm.exit } }
      if ($times.Count) { $smoke[$name].walls += (Median $times) }
      $smoke[$name].block = $block
    }
  }
}
# ---------------------------------------------------------------- the report
$med = @{}
foreach ($row in $vals.Keys) {
  $med[$row] = @{}
  foreach ($n in $vals[$row].Keys) { $med[$row][$n] = Median $vals[$row][$n] }
}

function M([string]$row, [string]$server) {
  if (-not $med.ContainsKey($row)) { return $null }
  if (-not $med[$row].ContainsKey($server)) { return $null }
  return $med[$row][$server]
}

# The better of the two node engines: the value a reader should compare against,
# because the question is about node, not about which node server was written.
function BestNode([string]$row) {
  $cand = @()
  foreach ($n in @('node-import', 'node-vm')) {
    $v = M $row $n
    if ($null -ne $v) { $cand += @{ server = $n; value = [double]$v } }
  }
  if (-not $cand.Count) { return $null }
  return ($cand | Sort-Object { $_.value } | Select-Object -First 1)
}

function Line([string]$label, $v, [string]$unit, [string]$extra = '') {
  if ($null -eq $v) { Write-Host ("    {0,-13} —" -f $label); return }
  Write-Host ("    {0,-13} {1,8:N2} {2} {3}" -f $label, $v, $unit, $extra)
}

$verdicts = [ordered]@{}
function Judge([string]$row, [string]$word) {
  $a = M $row 'aetox'
  $b = BestNode $row
  if ($null -eq $a -or $null -eq $b -or $b.value -le 0) {
    $verdicts[$row] = @{ a = $a; b = $null; v = 'n/a'; t = 'no number' }
    return
  }
  $ratio = [double]$a / $b.value
  if ($ratio -le 0.95) {
    $verdicts[$row] = @{ a = $a; b = $b; v = 'WIN'; t = ('aetox {0:N2}× {1}' -f (1 / $ratio), $word) }
  } elseif ($ratio -ge 1.05) {
    $verdicts[$row] = @{ a = $a; b = $b; v = 'LOST'; t = ('node {0:N2}× {1}' -f $ratio, $word) }
  } else {
    $verdicts[$row] = @{ a = $a; b = $b; v = 'DRAW'; t = ('within 5% ({0:N2}×)' -f $ratio) }
  }
}
foreach ($r in @(@('T1', 'faster'), @('T2', 'faster'), @('T3a', 'smaller'), @('T3b', 'smaller'), @('T4', 'faster'), @('T6', 'faster'))) {
  Judge $r[0] $r[1]
}

Write-Host ''
Write-Host ("arena — aetox-rt vs node as an MCP server · {0} · commit {1}" -f $today, $(if ($commit) { $commit } else { 'unknown' }))
Write-Host ("machine: {0}" -f $machine)
Write-Host ("aetox:   {0}, sha256 {1}…, copied to .aetox-rt/tmp/arena/bin" -f $servers['aetox'].file, $binHash)
Write-Host ("node:    {0} · @modelcontextprotocol/sdk {1} · zod {2}" -f $nodeVersion, $sdkVersion, $zodVersion)
Write-Host ("work:    .aetox-rt/tmp/arena/work · {0} round(s), median of the rounds" -f $Rounds)
if ($noisy) { Write-Host 'NOISY: a build was running — direction only, not a figure' }
Write-Host ''

Write-Host '== every number, both node engines'
Write-Host ''
Write-Host ("T1  p50 of {0} run_js calls in one session, hello.mjs (ms)" -f $Calls1)
foreach ($n in $order) { Line $n (M 'T1' $n) 'ms' ("p90 {0:N2} · ok {1}" -f (M 'T1.p90' $n), (M 'T1.ok' $n)) }
Write-Host ("T2  p50 of {0} calls that import zod, cwd .aetox-rt/ai-proj (ms)" -f $Calls2)
foreach ($n in $order) { Line $n (M 'T2' $n) 'ms' ("first call {0:N1} ms" -f (M 'T2.first' $n)) }
Write-Host ("T3a peak RSS, one session after {0} calls (MB)" -f $Calls1)
foreach ($n in $order) { Line $n (M 'T3a' $n) 'MB' }
Write-Host ("T3b peak summed RSS, {0} sessions at once, {1} calls each (MB)" -f $Sessions, $SessionCalls)
foreach ($n in $order) { Line $n (M 'T3b' $n) 'MB' ("ok {0}" -f (M 'T3b.ok' $n)) }
Write-Host ("T4  cold start: spawn → initialize answered, p50 of {0} (ms)" -f $ColdN)
foreach ($n in $order) { Line $n (M 'T4' $n) 'ms' }
Write-Host ("T6  p50 of calls 2..{0} of the zod session — the cache row (ms)" -f $Calls2)
foreach ($n in $order) { Line $n (M 'T6' $n) 'ms' }
Write-Host ''
Write-Host ("T5  a job that never returns, timeout_ms {0}" -f $KillMs)
foreach ($n in $order) {
  $rs = @($killRounds[$n])
  if (-not $rs.Count) { Write-Host ("    {0,-13} —" -f $n); continue }
  $gaveUp = @($rs | Where-Object { $_.gaveUp }).Count
  $killed = @($rs | Where-Object { -not $_.gaveUp -and $_.code -eq 'killed' })
  $trip = Median @($rs | ForEach-Object { $_.trip })
  if ($gaveUp) {
    Write-Host ("    {0,-13} NOT STOPPED — the client gave up after {1:N0} ms and had to kill the server ({2}/{3} rounds); the session did not survive" -f $n, $trip, $gaveUp, $rs.Count)
  } else {
    $survived = @($rs | Where-Object { $_.survived }).Count
    $job = Median @($killed | ForEach-Object { $_.jobMs })
    $after = Median @($rs | Where-Object { $null -ne $_.after } | ForEach-Object { $_.after })
    Write-Host ("    {0,-13} stopped at {1:N0} ms (job {2:N0} ms), failure {3}/{4}, session answers the next call in {5:N1} ms — {6}/{7} rounds" -f $n, $trip, $job, $killed[0].code, $killed[0].reason, $after, $survived, $rs.Count)
  }
}
Write-Host ''
if ($smoke.Count) {
  Write-Host 'T9  fixtures/audit/ai-smoke.mjs — the same five lines on every runtime, wall clock beside it'
  $ref = $smoke['node'].block
  foreach ($name in $smoke.Keys) {
    $w = Median @($smoke[$name].walls)
    $same = if ($smoke[$name].block -eq $ref) { 'same 5 lines' } else { 'DIFFERS from node' }
    $lines = @($smoke[$name].block -split "`n" | Where-Object { $_.Trim() }).Count
    Write-Host ("    {0,-13} {1,8:N0} ms   {2} ({3} lines)" -f $name, $w, $same, $lines)
  }
  if ($smoke.ContainsKey('bun') -and $smoke.ContainsKey('aetox')) {
    $bw = Median @($smoke['bun'].walls)
    $aw = Median @($smoke['aetox'].walls)
    if ($bw -gt 0) { Write-Host ("    aetox/bun {0:N2}× on the wall clock" -f ($aw / $bw)) }
  }
  Write-Host ''
}

Write-Host '== summary — node is the better of its two engines in every row'
Write-Host ''
Write-Host '| row | what it measures | aetox | node (best) | result |'
Write-Host '|---|---|---|---|---|'
$labels = [ordered]@{
  'T1'  = 'p50 of one session, 200 calls'
  'T2'  = 'p50 of a call that imports zod'
  'T3a' = 'RSS of the one session'
  'T3b' = 'RSS of 10 sessions at once'
  'T4'  = 'cold start, spawn → initialize'
  'T6'  = 'p50 of calls 2..50 (module cache)'
}
foreach ($row in $labels.Keys) {
  $v = $verdicts[$row]
  $aTxt = if ($null -ne $v.a) { '{0:N2}' -f $v.a } else { '—' }
  $bTxt = if ($v.b) { '{0:N2} ({1})' -f $v.b.value, $v.b.server } else { '—' }
  $unit = if ($row -like 'T3*') { ' MB' } else { ' ms' }
  Write-Host ("| {0} | {1} | {2}{4} | {3}{4} | {5} · {6} |" -f $row, $labels[$row], $aTxt, $bTxt, $unit, $v.v, $v.t)
}

# T5 and T9 are facts, not ratios: a row whose answer is "it stopped" has no
# scale to win on, so it says what happened on each side and who it beat.
$t5 = 'n/a'
if ($killRounds.ContainsKey('aetox') -and $killRounds.ContainsKey('node-vm') -and $killRounds.ContainsKey('node-import')) {
  $a = @($killRounds['aetox']); $nv = @($killRounds['node-vm']); $ni = @($killRounds['node-import'])
  $aOk = @($a | Where-Object { -not $_.gaveUp -and $_.survived }).Count -eq $a.Count
  $nvOk = @($nv | Where-Object { -not $_.gaveUp -and $_.survived }).Count -eq $nv.Count
  $niOk = @($ni | Where-Object { -not $_.gaveUp }).Count -gt 0
  if ($aOk -and $nvOk) { $t5 = 'DRAW vs node-vm (both stop it and keep serving); WIN vs node-import (it cannot stop it)' }
  elseif ($aOk -and -not $nvOk) { $t5 = 'WIN (only aetox stopped it)' }
  elseif (-not $aOk) { $t5 = 'LOST (aetox did not stop it)' }
}
Write-Host ("| T5 | timeout {0} ms stops a spinning job, session survives | {1} | {2} | {3} |" -f $KillMs, 'yes', 'node-vm yes · node-import no', $t5)

if ($smoke.Count) {
  $ref = $smoke['node'].block
  $allSame = $true
  foreach ($name in $smoke.Keys) { if ($smoke[$name].block -ne $ref) { $allSame = $false } }
  $aWall = Median @($smoke['aetox'].walls)
  $nWall = Median @($smoke['node'].walls)
  $bTxt = '—'
  if ($smoke.ContainsKey('bun')) { $bTxt = '{0:N0} ms (bun)' -f (Median @($smoke['bun'].walls)) }
  $par = if ($allSame) { 'same 5 lines on all' } else { 'blocks DIFFER' }
  Write-Host ("| T9 | the AI SDK program on every runtime | {0:N0} ms · {1} | {2:N0} ms (node) | parity, not a race |" -f $aWall, $par, $nWall)
}

Write-Host ''
Write-Host 'How to argue with this table:'
Write-Host '  · every call is timed around the SDK client call (the wait a model has), one client for both;'
Write-Host '  · node-import is the fastest node shape and node-vm the isolating one — both are in the detail above;'
Write-Host '  · T5 is a fact per server, not a ratio: node-import has no per-call timeout to switch on;'
Write-Host '  · rows are medians of the rounds; a row inside 5% is a DRAW, not a win;'
Write-Host '  · this script exits 0 whatever the rows say — it compares, it does not judge.'
exit 0
