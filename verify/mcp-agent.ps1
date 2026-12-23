# verify/mcp-agent.ps1 — the MCP surface, measured (steps 6 and 8 of the agent lane).
#
#   pwsh -File verify/mcp-agent.ps1              two rounds, one table, exit 1 on any FAIL
#   pwsh -File verify/mcp-agent.ps1 -Rounds 1    one round (a quick look; the gate runs two)
#
# One verdict per line, each with the number it stands on and the command that
# produced it. The lines are M1–M7 plus R1 (the two rounds must land within
# 20%, or within 0.2 ms absolute for a row measured in milliseconds), because
# step 6 asks for two runs and a re-run that moves is not a number:
#
#   M1  p50 of 200 run_js calls in one session, against 30 fresh spawns   <= 5 ms
#   M2  p50 of 50 calls that import zod                                  <= 25 ms
#   M3  ten sessions at once, peak summed RSS of the tree                <= 1024 MB
#   M4  peak RSS of the session that ran the 200 calls         <= 102.4 MB (1 GB / 10)
#   M5  audit parity: 3 allow + 2 deny = exactly 5 decision lines        = 5
#   M6  replay: stdout, exit code and failure identical                       yes
#   M7  timeout kill: killed, reason timeout, a source frame in the failure   yes
#   R1  round 1 and round 2 within 20%, or <= 0.2 ms on a ms row             yes
#
# R1's floor is not the 20% rule relaxed, it is the resolution of the
# instrument: the ms rows land at 0.33–0.76 ms, where 20% of the mean is
# 0.07–0.15 ms and this box's own jitter is ±0.2 ms — a two-round gate tighter
# than one tick of what measured it goes red on noise and says nothing about a
# regression. So a ms row passes at <= 20% or at an absolute difference <= 0.2,
# and a row that uses the floor says so on its own line ('PASS floor'). A move
# larger than 0.2 ms is still red. The MB rows (M3, M4) keep the percentage
# alone: 20% of a gigabyte is a difference worth failing on, and their values
# are far from the noise.
#
# M4's target is derived, not invented: M3's budget is one gigabyte for ten
# sessions, so a session that cannot stay under a tenth of it cannot be one of
# those ten. M7's requirement (a source frame inside `failure`) is step 6's, and
# the line is red when the failure carries no source frame: `job.killed` gained
# an optional `loc` in 4284de2 and docs/RUN-01.md §4 documents it — optional
# because a kill between statements has no frame to name.
#
# How the numbers are taken, so they can be argued with:
#   * every MCP number comes from the SDK's own client (mode "session" in
#     verify/mcp-agent/session.mjs), timed around `callTool` — the round trip a
#     model waits for, not the host's internal counter;
#   * RSS is GetProcessMemoryInfo (psapi.dll) on the pids the driver reports,
#     sampled every ~5 ms while the run is live; PeakWorkingSetSize is read too,
#     so the single-session number is the OS high-water mark, not a sample;
#   * the baseline in M1 is the same file run by a fresh `aetox-rt run --json`
#     process, timed by the same clock in the same driver.
#
# Nothing here reads rust/: the lines are what
# docs/A1-TOOL-CONTRACT.md and docs/RUN-01.md §4 promise, plus this gate's own
# six measurements. Fixtures live in verify/mcp-agent/jobs/; the work directory
# .aetox-rt/tmp/mcp-agent/r<n>/ keeps every config, event log and output of the
# run that produced the table.

param(
  [int]$Rounds = 2
)

$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$root = $PWD.Path
$bin = Join-Path $root 'bin\aetox-rt.exe'
$tool = Join-Path $root 'bin\aetox-rt.exe'
$aiProj = Join-Path $root '.aetox-rt\ai-proj'
$runDir = Join-Path $aiProj '.mcp-agent-run'
$driver = Join-Path $runDir 'session.mjs'
$baseDir = Join-Path $root '.aetox-rt\tmp\mcp-agent'
$fixtures = Join-Path $root 'verify\mcp-agent'
$sdkJson = Join-Path $aiProj 'node_modules\@modelcontextprotocol\sdk\package.json'
$zodJson = Join-Path $aiProj 'node_modules\zod\package.json'
$node = (Get-Command node -ErrorAction SilentlyContinue).Source
$work = $null

# ---------------------------------------------------------------- print helpers
function Row($line, $ok, $target, $got, $detail, $cmd) {
  # Write-Host on purpose: this text is the report, not data. A caller that
  # assigns the function's return value must not swallow the verdicts.
  $tag = if ($ok) { 'PASS' } else { 'FAIL' }
  Write-Host ("{0} {1} {2} (target {3}) | {4}" -f $tag, $line, $got, $target, $detail)
  Write-Host ("     cmd: $cmd")
}

function Pct([double[]]$a, [double]$q) {
  # Nearest-rank percentile: with 200 samples p50 is the 100th smallest, which is
  # what a person means by "half the calls were faster than this".
  if ($null -eq $a -or $a.Count -eq 0) { return [double]::NaN }
  $s = @($a | Sort-Object)
  $i = [int][Math]::Ceiling($q / 100 * $s.Count) - 1
  if ($i -lt 0) { $i = 0 }
  if ($i -ge $s.Count) { $i = $s.Count - 1 }
  return [math]::Round($s[$i], 2)
}

function MB([double]$bytes) { return [math]::Round($bytes / 1MB, 1) }

# ---------------------------------------------------------------- memory API
# PROCESS_MEMORY_COUNTERS: cb and PageFaultCount are DWORD, the rest SIZE_T.
# Getting that wrong shifts every field by four bytes and returns a plausible
# number from the wrong slot, so this struct is checked against .NET's
# Process.WorkingSet64 when first used (the gate prints both in its header).
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AetoxMem {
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
    public uint cb;
    public uint PageFaultCount;
    public UIntPtr PeakWorkingSetSize;
    public UIntPtr WorkingSetSize;
    public UIntPtr QuotaPeakPagedPoolUsage;
    public UIntPtr QuotaPagedPoolUsage;
    public UIntPtr QuotaPeakNonPagedPoolUsage;
    public UIntPtr QuotaNonPagedPoolUsage;
    public UIntPtr PagefileUsage;
    public UIntPtr PeakPagefileUsage;
  }
  [DllImport("psapi.dll", SetLastError = true)]
  static extern bool GetProcessMemoryInfo(IntPtr hProcess, ref PMC counters, uint cb);
  public static long[] Of(int pid) {
    try {
      using (var p = System.Diagnostics.Process.GetProcessById(pid)) {
        var c = new PMC();
        c.cb = (uint)Marshal.SizeOf(typeof(PMC));
        if (!GetProcessMemoryInfo(p.Handle, ref c, c.cb)) return new long[] { -1, -1 };
        return new long[] { (long)c.WorkingSetSize, (long)c.PeakWorkingSetSize };
      }
    } catch { return new long[] { -1, -1 }; }
  }
}
'@ -ErrorAction SilentlyContinue
$haveMem = [bool]($null -ne ('AetoxMem' -as [type]))

function Get-Ws([int]$id) {
  # @(working set, peak working set) in bytes, or @(-1,-1) when the process is gone.
  if ($haveMem) { return @([AetoxMem]::Of($id)) }
  try {
    $p = [System.Diagnostics.Process]::GetProcessById($id)
    return @($p.WorkingSet64, $p.PeakWorkingSet64)
  } catch { return @(-1, -1) }
}

# ---------------------------------------------------------------- the driver
function Invoke-Driver {
  param(
    [string]$Tag,
    [hashtable]$Cfg,
    [int]$MaxSec = 240,
    [switch]$Sample
  )
  $cfgPath = Join-Path $work "cfg-$Tag.json"
  $pidPath = Join-Path $work "pid-$Tag.txt"
  $resPath = Join-Path $work "res-$Tag.json"
  $outPath = Join-Path $work "out-$Tag.txt"
  $errPath = Join-Path $work "err-$Tag.txt"
  $Cfg['pidFile'] = $pidPath
  $Cfg['resultFile'] = $resPath
  ($Cfg | ConvertTo-Json -Depth 8) | Set-Content -LiteralPath $cfgPath -Encoding utf8
  Remove-Item -LiteralPath $pidPath, $resPath, $outPath, $errPath -ErrorAction SilentlyContinue
  $cmd = 'node "{0}" "{1}"' -f $driver, $cfgPath
  $proc = Start-Process -FilePath $node -ArgumentList @("`"$driver`"", "`"$cfgPath`"") -PassThru `
    -NoNewWindow -RedirectStandardOutput $outPath -RedirectStandardError $errPath

  # The driver rewrites the pid file (a JSON array of the servers it connected) as
  # each one starts, so this loop knows which processes to measure. It is written
  # whole and closed at once: Node holds an appended log open in a way Windows
  # will not let a reader open, which is why there is no append here.
  # From then on every ~5 ms the loop reads the tree's working set and keeps the
  # largest. PeakWorkingSetSize per pid is kept too: it is the OS high-water mark,
  # so the single-session number does not depend on catching the right millisecond.
  $watch = @{}
  $samples = 0
  $sumPeak = [long]0
  $peaks = @{}
  $deadline = (Get-Date).AddSeconds($MaxSec)
  $killed = $false
  $readErr = ''

  while ($true) {
    try {
      if (Test-Path -LiteralPath $pidPath) {
        $pidJson = [System.IO.File]::ReadAllText($pidPath)
        if ($pidJson) { foreach ($q in [AetoxMem]::Tree([int[]]@($pidJson | ConvertFrom-Json))) { if ($q) { $watch[[int]$q] = $true } } }
      }
    } catch { if (-not $readErr) { $readErr = $_.Exception.Message } }

    if ($Sample -and $watch.Count -gt 0) {
      $sum = [long]0
      $live = 0
      foreach ($id in @($watch.Keys)) {
        $m = Get-Ws $id
        if ($m[0] -ge 0) {
          $sum += [long]$m[0]
          $live++
          $pk = [long]$m[1]
          if (-not $peaks.ContainsKey($id) -or $pk -gt $peaks[$id]) { $peaks[$id] = $pk }
        }
      }
      if ($live -gt 0) {
        $samples++
        if ($sum -gt $sumPeak) { $sumPeak = $sum }
      }
    }

    if ($proc.HasExited) { break }
    if ((Get-Date) -gt $deadline) {
      try { $proc.Kill($true) } catch { }
      $killed = $true
      break
    }
    Start-Sleep -Milliseconds 5
  }
  try { $proc.WaitForExit() } catch { }
  $sumOfPeaks = [long]0
  foreach ($k in $peaks.Keys) { $sumOfPeaks += [long]$peaks[$k] }
  $events = @()
  if (Test-Path -LiteralPath $resPath) {
    try { $events = @(Get-Content -LiteralPath $resPath -Raw | ConvertFrom-Json) } catch { }
  }
  Write-Host ("     driver {0}: exit {1}, {2} event(s), {3} pid(s) watched, {4} RSS sample(s){5}" -f `
    $Tag, $(try { $proc.ExitCode } catch { -1 }), $events.Count, $watch.Count, $samples,
    $(if ($readErr) { ', read error: ' + $readErr } else { '' }))

  return [pscustomobject]@{
    Tag       = $Tag
    Cmd       = $cmd
    CfgPath   = $cfgPath
    Events    = @($events)
    Rc        = $(try { $proc.ExitCode } catch { -1 })
    TimedOut  = $killed
    Samples   = $samples
    SumPeak   = $sumPeak
    SumPeaks  = $sumOfPeaks
    Stdout    = $(if (Test-Path -LiteralPath $outPath) { [System.IO.File]::ReadAllText($outPath) } else { '' })
    Stderr    = $(if (Test-Path -LiteralPath $errPath) { [System.IO.File]::ReadAllText($errPath) } else { '' })
  }
}

function Ev($d, $name) { return @($d.Events | Where-Object { $_.ev -eq $name }) | Select-Object -First 1 }

# ---------------------------------------------------------------- replay helpers
function Get-OutLines([string]$file) {
  @(Get-Content -LiteralPath $file -ErrorAction SilentlyContinue | Where-Object { $_ -match '"ev":"out"' })
}

function Get-OutText([string]$file) {
  $texts = @(Get-OutLines $file | ForEach-Object { ($_ | ConvertFrom-Json).text })
  return ($texts -join "`n")
}

function Get-Terminal([string]$file, [string]$ev) {
  $l = Get-Content -LiteralPath $file -ErrorAction SilentlyContinue |
    Where-Object { $_ -match ('"ev":"' + $ev + '"') } | Select-Object -First 1
  if ($null -eq $l) { return '' }
  # `ms` is a duration, not a result: it is the one field a replay cannot copy
  # and the one field nothing here reads. Everything else must match byte for byte.
  return ($l -replace '"ms":\d+', '"ms":0')
}

# ---------------------------------------------------------------- one round
function Invoke-Round {
  param([int]$r)

  $script:work = Join-Path $baseDir "r$r"
  Remove-Item -LiteralPath $script:work -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force -Path $script:work | Out-Null
  Copy-Item -Path (Join-Path $fixtures 'jobs\*.mjs') -Destination $script:work -Force
  $jobs = $script:work
  $res = [ordered]@{}
  $F2 = { param($x) ([math]::Round([double]$x, 2)).ToString([System.Globalization.CultureInfo]::InvariantCulture) }

  Write-Host "--- round $r   (work: $jobs)"

  # ---- M1: 200 calls in one session, against 30 fresh spawns ---------------
  $m1cfg = @{
    mode = 'session'; bin = $bin; serverCwd = $jobs
    serverArgs = @('mcp', '--cwd', $jobs)
    entry = 'hello.mjs'; calls = 200; holdMs = 400
  }
  $d1 = Invoke-Driver -Tag 'm1' -Cfg $m1cfg -Sample -MaxSec 240
  $c1 = Ev $d1 'calls'
  $m1times = if ($c1) { [double[]]$c1.times } else { @() }
  $p50 = Pct $m1times 50
  $p90 = Pct $m1times 90
  $hostp50 = if ($c1) { Pct ([double[]]$c1.reported) 50 } else { [double]::NaN }
  $okCount = if ($c1) { [int]$c1.okCount } else { 0 }

  $m1bcfg = @{ mode = 'baseline'; bin = $bin; serverCwd = $jobs; entry = 'hello.mjs'; calls = 30 }
  $db = Invoke-Driver -Tag 'm1-baseline' -Cfg $m1bcfg -MaxSec 240
  $b = Ev $db 'baseline'
  $spawnP50 = if ($b) { Pct ([double[]]$b.times) 50 } else { [double]::NaN }
  $spawnBad = if ($b) { [int]$b.bad } else { -1 }
  $ratio = if ($spawnP50 -gt 0 -and $p50 -gt 0) { [math]::Round($spawnP50 / $p50, 1) } else { 0 }
  $m1ok = ($p50 -le 5) -and ($okCount -eq 200) -and ($spawnBad -eq 0) -and ($d1.Rc -eq 0)
  $m1detail = 'p90 {0} ms; host reports p50 {1} ms; fresh spawn p50 {2} ms (n={3}, bad {4}) -> {5}x; session exit {6}' -f `
    (& $F2 $p90), (& $F2 $hostp50), (& $F2 $spawnP50), $(if ($b) { $b.n } else { 0 }), $spawnBad, $ratio, $d1.Rc
  $m1got = '{0} ms' -f (& $F2 $p50)
  Row 'M1' $m1ok '<= 5 ms' $m1got $m1detail $d1.Cmd
  "     cmd: $($db.Cmd)"
  $res['M1'] = [pscustomobject]@{ got = $m1got; target = '<= 5 ms'; ok = $m1ok; num = $p50; aux = $spawnP50; unit = 'ms' }

  # ---- M4 rides on the same session: its own peak working set --------------
  $m4mb = MB $d1.SumPeaks
  $m4ok = ($m4mb -le 102.4) -and ($d1.Samples -gt 0)
  $m4detail = 'one session, 200 calls; samples {0}, sampled peak {1} MB, OS peak per process {2} MB' -f `
    $d1.Samples, (MB $d1.SumPeak), $m4mb
  $m4got = '{0} MB' -f (& $F2 $m4mb)
  Row 'M4' $m4ok '<= 102.4 MB' $m4got $m4detail "$($d1.CfgPath) (same run as M1)"
  $res['M4'] = [pscustomobject]@{ got = $m4got; target = '<= 102.4 MB'; ok = $m4ok; num = $m4mb; aux = $null; unit = 'MB' }

  # ---- M2: 50 calls that import zod from the project's node_modules --------
  $m2cfg = @{
    mode = 'session'; bin = $bin; serverCwd = $aiProj
    serverArgs = @('mcp', '--cwd', $aiProj)
    entry = '.mcp-agent-run/zod-call.mjs'; calls = 50; holdMs = 200
  }
  $d2 = Invoke-Driver -Tag 'm2' -Cfg $m2cfg -Sample -MaxSec 240
  $c2 = Ev $d2 'calls'
  $m2times = if ($c2) { [double[]]$c2.times } else { @() }
  $z50 = Pct $m2times 50
  $z90 = Pct $m2times 90
  $zok = if ($c2) { [int]$c2.okCount } else { 0 }
  $zout = if ($c2 -and $c2.first) { [string]$c2.first.stdout } else { '' }
  $m2ok = ($z50 -le 25) -and ($zok -eq 50) -and ($zout.Trim() -eq '1') -and ($d2.Rc -eq 0)
  # The same package imported and not used: the gap between this number and the
  # line's says whether the time is the module graph or zod's own parse.
  $m2icfg = @{
    mode = 'session'; bin = $bin; serverCwd = $aiProj
    serverArgs = @('mcp', '--cwd', $aiProj)
    entry = '.mcp-agent-run/zod-import.mjs'; calls = 20; holdMs = 100
  }
  $d2i = Invoke-Driver -Tag 'm2-import' -Cfg $m2icfg -MaxSec 240
  $c2i = Ev $d2i 'calls'
  $zi50 = if ($c2i) { Pct ([double[]]$c2i.times) 50 } else { [double]::NaN }
  $m2detail = 'p90 {0} ms; first call {1} ms (module graph load); {2}/50 ok, stdout "{3}", exit {4}; import-only control (20 calls) p50 {5} ms' -f `
    (& $F2 $z90), (& $F2 $(if ($m2times.Count) { $m2times[0] } else { 0 })), $zok, $zout.Trim(), $d2.Rc, (& $F2 $zi50)
  $m2got = '{0} ms' -f (& $F2 $z50)
  Row 'M2' $m2ok '<= 25 ms' $m2got $m2detail $d2.Cmd
  $res['M2'] = [pscustomobject]@{ got = $m2got; target = '<= 25 ms'; ok = $m2ok; num = $z50; aux = $null; unit = 'ms' }

  # ---- M3: ten sessions at once, peak summed RSS ---------------------------
  $m3cfg = @{
    mode = 'sessions'; bin = $bin; serverCwd = $jobs
    serverArgs = @('mcp', '--cwd', $jobs)
    entry = 'hello.mjs'; n = 10; calls = 5; holdMs = 800
  }
  $d3 = Invoke-Driver -Tag 'm3' -Cfg $m3cfg -Sample -MaxSec 300
  $c3 = Ev $d3 'calls'
  $pids3 = Ev $d3 'pids'
  $m3sum = MB $d3.SumPeak
  $m3peaks = MB $d3.SumPeaks
  $ok3 = if ($c3) { [int]$c3.okCount } else { 0 }
  $npids = if ($pids3) { @($pids3.pids).Count } else { 0 }
  $m3ok = ($m3sum -le 1024) -and ($ok3 -eq 50) -and ($npids -eq 10) -and ($d3.Rc -eq 0)
  $m3detail = '{0} servers, 5 calls each, {1}/50 ok; samples {2}; sampled peak sum {3} MB; sum of per-process OS peaks {4} MB (upper bound)' -f `
    $npids, $ok3, $d3.Samples, $m3sum, $m3peaks
  $m3got = '{0} MB' -f (& $F2 $m3sum)
  Row 'M3' $m3ok '<= 1024 MB' $m3got $m3detail $d3.Cmd
  $res['M3'] = [pscustomobject]@{ got = $m3got; target = '<= 1024 MB'; ok = $m3ok; num = $m3sum; aux = $m3peaks; unit = 'MB' }

  # ---- M5: audit parity, through the session's own --audit -----------------
  $granted = Join-Path $jobs 'granted'
  New-Item -ItemType Directory -Force -Path $granted | Out-Null
  Set-Content -LiteralPath (Join-Path $granted 'in.txt') -Value 'hello audit' -Encoding utf8
  $outside = Join-Path $jobs 'outside.txt'
  Set-Content -LiteralPath $outside -Value 'not granted' -Encoding utf8
  $grantedU = $granted -replace '\\', '/'
  $outsideU = $outside -replace '\\', '/'
  $auditM5 = (Join-Path $jobs 'audit-mcp.jsonl') -replace '\\', '/'
  Remove-Item -LiteralPath $auditM5 -ErrorAction SilentlyContinue
  $m5cfg = @{
    mode = 'audit'; bin = $bin; serverCwd = $root
    serverArgs = @('mcp', '--cwd', $root, "--audit=$auditM5", "--allow-fs=$grantedU", '--allow-env=AETOX_AUDIT_SEED')
    entry = 'fixtures/audit/grants.mjs'
    callArgs = @{ args = @($grantedU, $outsideU) }
  }
  $d5 = Invoke-Driver -Tag 'm5' -Cfg $m5cfg -MaxSec 180
  $r5 = Ev $d5 'result'
  $m5result = $r5.result
  $auditLines = @(Get-Content -LiteralPath $auditM5 -ErrorAction SilentlyContinue)
  $decisions = New-Object System.Collections.ArrayList
  $badJson = 0
  foreach ($l in $auditLines) {
    if ($l.Trim() -eq '') { continue }
    try { $o = $l | ConvertFrom-Json } catch { $badJson++; continue }
    if ($o.decision) { [void]$decisions.Add($o) }
  }
  $allow = @($decisions | Where-Object { $_.decision -eq 'allow' }).Count
  $deny = @($decisions | Where-Object { $_.decision -eq 'deny' }).Count
  $order = (@($decisions | ForEach-Object { $_.decision }) -join ',')
  $kinds = (@($decisions | ForEach-Object { $_.kind }) -join ',')
  $m5out = if ($m5result) { [string]$m5result.stdout } else { '' }
  $m5ok = ($decisions.Count -eq 5) -and ($allow -eq 3) -and ($deny -eq 2) -and ($badJson -eq 0) -and
    ($order -eq 'allow,allow,allow,deny,deny') -and ($kinds -eq 'fs,fs,env,fs,net') -and
    ($m5out -match 'fs-deny: named') -and ($m5out -match 'net-deny: named') -and ($m5result.ok -eq $true)
  $m5got = '{0} decisions' -f $decisions.Count
  $m5detail = 'allow {0} deny {1}, order {2}, kinds {3}, file {4} lines (1 job record + {5}), job exit {6}, both denials named in stdout' -f `
    $allow, $deny, $order, $kinds, $auditLines.Count, $decisions.Count, $d5.Rc
  Row 'M5' $m5ok '= 5' $m5got $m5detail $d5.Cmd
  $res['M5'] = [pscustomobject]@{ got = $m5got; target = '= 5'; ok = $m5ok; num = $null; aux = $null; unit = '' }

  # ---- M6: replay, three records -----------------------------------------
  $rp = Join-Path $jobs 'replay-pass.mjs'
  $rf = Join-Path $jobs 'replay-fail.mjs'
  $auditA = (Join-Path $jobs 'audit-pass.jsonl') -replace '\\', '/'
  $auditB = (Join-Path $jobs 'audit-fail.jsonl') -replace '\\', '/'
  $runA = Join-Path $jobs 'run-pass.jsonl'
  $repA = Join-Path $jobs 'rep-pass.jsonl'
  $runB = Join-Path $jobs 'run-fail.jsonl'
  $repB = Join-Path $jobs 'rep-fail.jsonl'
  $repC = Join-Path $jobs 'rep-mcp.jsonl'
  Remove-Item -LiteralPath $auditA, $auditB -ErrorAction SilentlyContinue

  & $tool run --json --deterministic "--audit=$auditA" $rp alpha beta > $runA 2> (Join-Path $jobs 'err-pass.txt')
  $rcA1 = $LASTEXITCODE
  # ${...} because "$auditA:1" would be read as a variable in a scope named
  # $auditA and interpolate to nothing.
  & $tool replay "${auditA}:1" > $repA 2> (Join-Path $jobs 'err-rep-pass.txt')
  $rcA2 = $LASTEXITCODE
  $outA1 = Get-OutLines $runA
  $outA2 = Get-OutLines $repA
  $sameA = (($outA1 -join "`n") -ceq ($outA2 -join "`n")) -and ($outA1.Count -gt 0)
  $uuidTxt = @($outA1 | Where-Object { $_ -match 'uuid ' } | ForEach-Object { ($_ | ConvertFrom-Json).text })
  $uuidV4 = '(?m)^uuid [0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$'
  $uuidOk = ($uuidTxt.Count -eq 1) -and ($uuidTxt[0] -match $uuidV4)
  $passOk = ($rcA1 -eq 0) -and ($rcA2 -eq 0) -and $sameA -and $uuidOk

  & $tool run --json --deterministic "--audit=$auditB" $rf > $runB 2> (Join-Path $jobs 'err-fail.txt')
  $rcB1 = $LASTEXITCODE
  & $tool replay "${auditB}:1" > $repB 2> (Join-Path $jobs 'err-rep-fail.txt')
  $rcB2 = $LASTEXITCODE
  $tB1 = Get-Terminal $runB 'job.error'
  $tB2 = Get-Terminal $repB 'job.error'
  $failOk = ($rcB1 -eq 1) -and ($rcB2 -eq 1) -and ($tB1 -ne '') -and ($tB1 -ceq $tB2)

  & $bin replay "${auditM5}:1" > $repC 2> (Join-Path $jobs 'err-mcp.txt')
  $rcC = $LASTEXITCODE
  $textC = Get-OutText $repC
  $joinedC = if ($textC -eq '') { '' } else { $textC + "`n" }
  $mcpOk = ($rcC -eq 0) -and ($joinedC -ceq $m5out)
  $m6ok = $passOk -and $failOk -and $mcpOk
  $m6got = 'pass {0} | fail {1} | mcp {2}' -f $(if ($passOk) { 'same' } else { 'DIFFERS' }), `
    $(if ($failOk) { 'same' } else { 'DIFFERS' }), $(if ($mcpOk) { 'same' } else { 'DIFFERS' })
  $m6detail = 'pass: {0} out lines identical, exit {1}/{2}, uuid v4 {3} | fail: exit {4}/{5}, job.error identical {6} | mcp record: exit {7}, job stdout identical {8}' -f `
    $outA1.Count, $rcA1, $rcA2, $uuidOk, $rcB1, $rcB2, ($tB1 -ceq $tB2), $rcC, ($joinedC -ceq $m5out)
  Row 'M6' $m6ok 'identical' $m6got $m6detail "aetox-rt run --json --deterministic --audit=$auditA <entry> ; aetox-rt replay ${auditA}:1 ; aetox-rt replay ${auditM5}:1"
  $res['M6'] = [pscustomobject]@{ got = $m6got; target = 'identical'; ok = $m6ok; num = $null; aux = $null; unit = '' }

  # ---- M7: timeout kill --------------------------------------------------
  $m7cfg = @{
    mode = 'kill'; bin = $bin; serverCwd = $jobs
    serverArgs = @('mcp', '--cwd', $jobs)
    entry = 'spin.mjs'; callArgs = @{ timeout_ms = 500 }
  }
  $d7 = Invoke-Driver -Tag 'm7' -Cfg $m7cfg -MaxSec 120
  $r7 = Ev $d7 'result'
  $k = $r7.result
  $kms = if ($k) { [double]$k.ms } else { -1 }
  $f = if ($k) { $k.failure } else { $null }
  $killedOk = [bool]($k -and $k.ok -eq $false -and $f.code -eq 'killed' -and $f.reason -eq 'timeout' -and $kms -ge 450 -and $kms -le 2000)
  $hasLoc = $false
  if ($f) {
    foreach ($n in @('loc', 'stack', 'frames', 'trace', 'at', 'where')) {
      $v = $f.PSObject.Properties[$n]
      if ($null -eq $v -or $null -eq $v.Value) { continue }
      if ($n -eq 'loc') { if ($v.Value.file) { $hasLoc = $true } } else { $hasLoc = $true }
    }
    if ([string]$f.message -match ':\d+:\d+') { $hasLoc = $true }
  }
  $frame = ''
  if ($d7.Stderr -match '(?m)^\s+at .*:\d+:\d+') { $frame = $matches[0].Trim() }
  $m7ok = $killedOk -and $hasLoc
  $m7got = '{0} {1} ms, frame in failure: {2}' -f $(if ($k) { 'killed' } else { 'no result' }), (& $F2 $kms), $(if ($hasLoc) { 'yes' } else { 'no' })
  $failJson = if ($f) { $f | ConvertTo-Json -Compress -Depth 5 } else { 'missing' }
  $frameNote = if (-not $hasLoc -and $frame) { "; the only frame is on the server's stderr: $frame" } else { '' }
  $m7detail = 'failure {0}{1} — loc on job.killed is optional (docs/RUN-01.md §4): a kill between statements has none' -f $failJson, $frameNote
  Row 'M7' $m7ok 'killed+timeout+frame' $m7got $m7detail $d7.Cmd
  $res['M7'] = [pscustomobject]@{ got = $m7got; target = 'killed+timeout+frame'; ok = $m7ok; num = $kms; aux = $null; unit = 'ms' }

  return @{ res = $res; d1 = $d1; d5 = $d5; m5 = $m5result }
}

# ---------------------------------------------------------------- preflight
function FailAll([string]$why) {
  foreach ($n in 'M1', 'M2', 'M3', 'M4', 'M5', 'M6', 'M7') { "FAIL $n not measured: $why" }
  '---'
  "RESULT: RED — $why"
  exit 1
}

"verify/mcp-agent.ps1 — the MCP surface, measured"
$os = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue
"host: {0} {1}" -f $os.Caption, $os.Version.Trim()
if (-not $node) { FailAll 'node is not on PATH (the SDK client and the fixtures are Node programs)' }
"node: {0} ({1})" -f (& $node --version), $node
if (-not (Test-Path -LiteralPath $bin)) { FailAll "$bin is missing (pwsh -File verify/build-windows.ps1)" }
if (-not (Test-Path -LiteralPath $tool)) { FailAll "$tool is missing (pwsh -File verify/build-windows.ps1)" }
if (-not (Test-Path -LiteralPath $sdkJson)) {
  FailAll "the MCP SDK is not installed in .aetox-rt\ai-proj (pwsh -File verify/ai-smoke.ps1 -InstallOnly)"
}
if (-not (Test-Path -LiteralPath $zodJson)) {
  FailAll 'zod is not installed in .aetox-rt\ai-proj (pwsh -File verify/ai-smoke.ps1 -InstallOnly)'
}
$binInfo = Get-Item -LiteralPath $bin
$binHash = (Get-FileHash -LiteralPath $bin -Algorithm SHA256).Hash.Substring(0, 16)
"bin:  {0}  {1} bytes  sha256 {2}…  {3}" -f $bin, $binInfo.Length, $binHash, $binInfo.LastWriteTime.ToString('yyyy-MM-dd HH:mm')
$sdkVersion = (Get-Content -LiteralPath $sdkJson -Raw | ConvertFrom-Json).version
"mcp sdk: @modelcontextprotocol/sdk {0}   zod {1}" -f $sdkVersion, (Get-Content -LiteralPath $zodJson -Raw | ConvertFrom-Json).version
$memNote = 'System.Diagnostics.Process (psapi is unavailable)'
if ($haveMem) {
  # Cross-check the struct against .NET on a peak value (monotonic, so it cannot
  # drift between the two reads). A whole-field offset would land megabytes away.
  $me = [System.Diagnostics.Process]::GetCurrentProcess()
  $pair = Get-Ws $me.Id
  $memNote = 'GetProcessMemoryInfo (psapi.dll)'
  $diff = [math]::Abs([double]$pair[1] - [double]$me.PeakWorkingSet64)
  if ($diff -gt [double]$me.PeakWorkingSet64 * 0.05) {
    $memNote = "GetProcessMemoryInfo (psapi) DISAGREES with .NET on peak ($($pair[1]) vs $($me.PeakWorkingSet64)); measured with .NET instead"
    $haveMem = $false
  }
}
"rss:  {0}; sampled every ~5 ms while a session runs" -f $memNote
"rounds: $Rounds   work: $baseDir\r1..r$Rounds"
''

# The driver imports @modelcontextprotocol/sdk, so it has to sit under the node
# project that has it — the same trick verify/mcp-server.ps1 uses, one folder
# deeper so the project root stays clean.
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
Copy-Item -Path (Join-Path $fixtures 'session.mjs') -Destination $driver -Force
Copy-Item -Path (Join-Path $fixtures 'jobs\zod-call.mjs') -Destination (Join-Path $runDir 'zod-call.mjs') -Force
Copy-Item -Path (Join-Path $fixtures 'jobs\zod-import.mjs') -Destination (Join-Path $runDir 'zod-import.mjs') -Force
New-Item -ItemType Directory -Force -Path $baseDir | Out-Null

# ---------------------------------------------------------------- rounds
$all = @{}
for ($r = 1; $r -le $Rounds; $r++) {
  $all[$r] = Invoke-Round -r $r
  Write-Host ''
}

# ---------------------------------------------------------------- scoreboard
$metrics = @(
  @{ line = 'M1'; what = 'p50 of 200 run_js calls in one session'; target = '<= 5 ms' },
  @{ line = 'M2'; what = 'p50 of 50 calls that import zod'; target = '<= 25 ms' },
  @{ line = 'M3'; what = 'peak summed RSS, 10 sessions at once'; target = '<= 1024 MB' },
  @{ line = 'M4'; what = 'peak RSS of the 200-call session'; target = '<= 102.4 MB' },
  @{ line = 'M5'; what = 'audit parity: decisions recorded'; target = '= 5' },
  @{ line = 'M6'; what = 'replay: stdout / exit / failure'; target = 'identical' },
  @{ line = 'M7'; what = 'timeout kill: reason + source frame'; target = 'killed+timeout+frame' }
)
"--- scoreboard (a line passes only when every round met its target)"
'{0,-4} {1,-42} {2,-20} {3,-14} {4,-14} {5}' -f 'line', 'what it measures', 'target', 'round 1', 'round 2', 'verdict'
$pending = 0
foreach ($m in $metrics) {
  $cells = @()
  $ok = $true
  for ($r = 1; $r -le $Rounds; $r++) {
    $row = $all[$r].res[$m.line]
    $cells += $row.got
    if (-not $row.ok) { $ok = $false }
  }
  while ($cells.Count -lt 2) { $cells += '-' }
  if (-not $ok) { $pending++ }
  '{0,-4} {1,-42} {2,-20} {3,-14} {4,-14} {5}' -f $m.line, $m.what, $m.target, $cells[0], $cells[1],
    $(if ($ok) { 'PASS' } else { 'FAIL' })
}

# ---------------------------------------------------------------- repeat
$r1pass = $true
if ($Rounds -ge 2) {
  # Each row names its unit, the same tag the row model sets when the measure is
  # taken: only a ms row gets the 0.2 absolute floor, because 0.2 MB against an
  # RSS target of 1024 MB is a rounding error while 0.2 ms against a p50 of
  # 0.5 ms is most of the value itself.
  $numRows = @(
    @{ id = 'M1'; unit = 'ms'; what = 'p50, one session (ms)'; v = @($all[1].res['M1'].num, $all[2].res['M1'].num) },
    @{ id = 'M1'; unit = 'ms'; what = 'p50, fresh spawn baseline (ms)'; v = @($all[1].res['M1'].aux, $all[2].res['M1'].aux) },
    @{ id = 'M2'; unit = 'ms'; what = 'p50, zod session (ms)'; v = @($all[1].res['M2'].num, $all[2].res['M2'].num) },
    @{ id = 'M3'; unit = 'MB'; what = 'peak summed RSS, 10 sessions (MB)'; v = @($all[1].res['M3'].num, $all[2].res['M3'].num) },
    @{ id = 'M4'; unit = 'MB'; what = 'peak RSS, 200-call session (MB)'; v = @($all[1].res['M4'].num, $all[2].res['M4'].num) },
    @{ id = 'M7'; unit = 'ms'; what = 'kill latency (ms)'; v = @($all[1].res['M7'].num, $all[2].res['M7'].num) }
  )
  ''
  '--- repeat (round 1 against round 2, the same measure; a run that moves is not a number)'
  '{0,-4} {1,-40} {2,-12} {3,-12} {4,-9} {5}' -f 'line', 'measure', 'round 1', 'round 2', 'spread', 'verdict'
  # The floor is the difference this box can resolve. A ms row at 0.33–0.76 ms
  # cannot carry a 20% gate — that is 0.07–0.15 ms, less than the clock's own
  # jitter — so it also passes at an absolute difference <= 0.2, and says so.
  # MB rows are judged by the percentage alone.
  $msFloor = 0.2
  $within = 0
  $floored = 0
  foreach ($n in $numRows) {
    $a = [double]$n.v[0]
    $b = [double]$n.v[1]
    $mean = ($a + $b) / 2
    $delta = [math]::Abs($a - $b)
    $spread = if ($mean -eq 0) { 0 } else { $delta / $mean * 100 }
    $onFloor = ($n.unit -eq 'ms') -and ($delta -le $msFloor)
    $ok = ($spread -le 20) -or $onFloor
    if ($ok) { $within++ } else { $r1pass = $false }
    if ($onFloor -and ($spread -gt 20)) { $floored++ }
    $fmt = { param($x) ([math]::Round([double]$x, 2)).ToString([System.Globalization.CultureInfo]::InvariantCulture) }
    $verdict = if (-not $ok) { 'FAIL' } elseif ($onFloor -and ($spread -gt 20)) { 'PASS floor' } else { 'PASS' }
    '{0,-4} {1,-40} {2,-12} {3,-12} {4,-9} {5}' -f $n.id, $n.what, (& $fmt $a), (& $fmt $b),
      (('{0:0.0}%' -f $spread)), $verdict
  }
  $rline = 'PASS R1'
  if (-not $r1pass) { $rline = 'FAIL R1' }
  '{0} two rounds within 20%, or within 0.2 ms on a ms row: {1}/{2}' -f $rline, $within, $numRows.Count
  if ($floored -gt 0) {
    '      {0} row(s) met the gate on the 0.2 ms floor (marked PASS floor), not on the 20%' -f $floored
  }
  if (-not $r1pass) { $pending++ }
}

# ---------------------------------------------------------------- verdict
''
"--- evidence: $baseDir\r1 .. r$Rounds (cfg-*.json, ev-*.jsonl, out-*.txt per line)"
if ($pending -eq 0) {
  "RESULT: GREEN — every line met its target in every round"
  exit 0
}
"RESULT: RED — $pending line(s) failed; see the FAIL lines above"
exit 1
