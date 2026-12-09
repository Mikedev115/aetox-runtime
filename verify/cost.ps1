# Per-file cost on code this project did not write: `aetox-rt test` runs every
# file in one host with a fresh isolate, `node` runs one process per file. Same
# files, same cwd, same machine; the report says what each side spent.
#
#   pwsh -File verify/cost.ps1            # corpus A, 2 runs, writes verify/cost-windows.txt
#   pwsh -File verify/cost.ps1 -Check     # + the floor corpus, + F13, then C1-C5/T1-T3
#
# -Check is the budget in docs/RUN-02.md §5: it prints one PASS/BREAK line per
# criterion and exits 1 when a hold line (C1-C5) breaks. Targets (T1-T3) are
# printed with today's number and never fail the run.
#
# The default corpora are the harness frontend's own packages: svelte's compiler
# source (227 pure-ESM files that import acorn, esrap, zimmerframe) and
# aria-query (154 CommonJS files with no imports, the floor).
#
# Phases come from AETOX_TIMING=1, which prints cumulative checkpoints per job:
# job-new, isolate, context, then (inside the job) bridge, prelude, load,
# instantiate, evaluate, execute. The report subtracts them into:
#   setup  = job-new + isolate + context + bridge   the isolate, before any code
#   env    = prelude                               the runtime's own surface
#   import = load + instantiate                    resolve, read, compile
#   body   = evaluate                              the file's own top level
param(
  [string]$Corpus = 'D:\Aetox\Aetox\desktop\frontend\node_modules\svelte\src\compiler',
  [string]$Floor = 'D:\Aetox\Aetox\desktop\frontend\node_modules\aria-query',
  [string]$Cwd = 'D:\Aetox\Aetox\desktop\frontend',
  [int]$Limit = 0,   # 0 = every file in the corpus; node runs one process per file
  [int]$Runs = 2,
  [string]$Out = 'verify\cost-windows.txt',
  [string]$Aetox = '',
  [string]$Node = 'node',
  [switch]$Check
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$Repo = (Get-Location).Path
if (-not $Aetox) { $Aetox = Join-Path $Repo 'bin\aetox-rt.exe' }
if (-not (Test-Path $Aetox)) { throw "$Aetox is missing: run verify/build-windows.ps1 first" }
$Aetox = (Resolve-Path $Aetox).Path
$Out = Join-Path $Repo $Out
$tmp = Join-Path $Repo '.aetox-rt\tmp\cost'
New-Item -ItemType Directory -Force $tmp | Out-Null

# ---- small maths --------------------------------------------------------
function Median($xs) {
  $s = @($xs | Sort-Object)
  if ($s.Count -eq 0) { return 0 }
  $m = [int][Math]::Floor($s.Count / 2)
  if ($s.Count % 2) { return $s[$m] }
  return ($s[$m - 1] + $s[$m]) / 2
}
function Pct($xs, $p) {
  $s = @($xs | Sort-Object)
  if ($s.Count -eq 0) { return 0 }
  $i = [int][Math]::Ceiling($p / 100 * $s.Count) - 1
  if ($i -lt 0) { $i = 0 }
  return $s[$i]
}
function Round1($x) { [Math]::Round([double]$x, 1) }

# ---- one corpus list, sorted so two runs see the same files -------------
function Get-CorpusFiles([string]$Path, [int]$Limit) {
  $files = @(Get-ChildItem -LiteralPath $Path -Recurse -File |
    Where-Object { $_.Extension -in '.js', '.mjs', '.ts', '.mts' -and $_.Name -notlike '*.d.ts' -and $_.Name -notlike '*.d.mts' } |
    ForEach-Object { $_.FullName } |
    Sort-Object)
  if ($Limit -gt 0) { $files = @($files[0..([Math]::Min($Limit, $files.Count) - 1)]) }
  return $files
}

# ---- AETOX_TIMING checkpoints, one ordered map per job ------------------
function Read-Timing([string]$Path) {
  $jobs = @()
  $cur = $null
  foreach ($line in (Get-Content -LiteralPath $Path)) {
    if ($line -match '^timing modules\s+([0-9.]+) ms compile,\s+([0-9.]+) ms read,\s+([0-9.]+) ms resolve,\s+([0-9.]+) ms load over (\d+) modules \(cache (\d+) hits, (\d+) misses\)') {
      if ($null -ne $cur) {
        $cur['compile'] = [double]$Matches[1]
        $cur['read'] = [double]$Matches[2]
        $cur['resolve'] = [double]$Matches[3]
        $cur['loadone'] = [double]$Matches[4]
        $cur['modules'] = [int]$Matches[5]
        $cur['hits'] = [int]$Matches[6]
        $cur['misses'] = [int]$Matches[7]
      }
      continue
    }
    if ($line -match '^timing (\S+)\s+([0-9.]+) ms') {
      if ($Matches[1] -eq 'job-new') { $cur = [ordered]@{}; $jobs += , $cur }
      if ($null -ne $cur) { $cur[$Matches[1]] = [double]$Matches[2] }
    }
  }
  return $jobs
}

# ---- subtract the checkpoints into the four parts -----------------------
function Read-Phases($jobs) {
  $jobs = @($jobs)   # a one-job corpus unrolls to a dictionary; keep it a list
  $per = @()
  foreach ($j in $jobs) {
    foreach ($k in 'job-new', 'isolate', 'context', 'bridge', 'prelude', 'load', 'instantiate', 'evaluate') {
      if (-not $j.Contains($k)) { $j[$k] = 0.0 }
    }
    $per += [pscustomobject]@{
      jobs     = [double]$j['job-new']
      isolate  = [double]($j['isolate'] - $j['job-new'])
      context  = [double]($j['context'] - $j['isolate'])
      bridge   = [double]$j['bridge']
      prelude  = [double]($j['prelude'] - $j['bridge'])
      load     = [double]($j['load'] - $j['prelude'])
      import   = [double]($j['instantiate'] - $j['load'])
      body     = [double]($j['evaluate'] - $j['instantiate'])
      compile  = [double]($j['compile'])
      read     = [double]($j['read'])
      resolve  = [double]($j['resolve'])
      modules  = [int]$j['modules']
    }
  }
  $n = [Math]::Max(1, $per.Count)
  $m = @{ n = $per.Count }
  foreach ($k in 'jobs', 'isolate', 'context', 'bridge', 'prelude', 'load', 'import', 'body', 'compile', 'read', 'resolve', 'modules') {
    $m[$k] = (($per | ForEach-Object { $_.$k } | Measure-Object -Sum).Sum) / $n
  }
  $m['per'] = $per
  return $m
}

# ---- measure one corpus -------------------------------------------------
function Measure-Corpus([string]$Path, [int]$Limit, [int]$Runs, [bool]$WithNode, [string]$Tag) {
  $files = Get-CorpusFiles $Path $Limit
  if ($files.Count -eq 0) { throw "no .js/.mjs/.ts under $Path" }
  $rounds = @()
  for ($run = 1; $run -le $Runs; $run++) {
    $stdout = Join-Path $tmp "$Tag-$run.jsonl"
    $stderr = Join-Path $tmp "$Tag-$run.timing.txt"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $env:AETOX_TIMING = '1'
    # A job's cwd is the CLI's cwd, and the fs gate lets it read modules under
    # that root only: the corpus lives inside the frontend, so the run happens
    # there or every shared import is a named denial.
    Push-Location $Cwd
    try { & $Aetox test --timeout=60s $Path > $stdout 2> $stderr } finally { Pop-Location }
    $sw.Stop()
    if ($LASTEXITCODE -ne 0) { throw "aetox-rt test exit $LASTEXITCODE (see $stdout)" }
    $events = @()
    foreach ($line in (Get-Content -LiteralPath $stdout)) {
      if ($line.Trim()) { $events += ($line | ConvertFrom-Json) }
    }
    $report = $events | Where-Object { $_.ev -eq 'report' } | Select-Object -Last 1
    $tests = @($events | Where-Object { $_.ev -eq 'test' })
    $phases = Read-Phases @(Read-Timing $stderr)
    $ms = @(); $ok = 0
    for ($i = 0; $i -lt $tests.Count; $i++) {
      $ms += [double]$tests[$i].ms
      if ($tests[$i].ok) { $ok++ }
    }
    if ($phases['per'].Count -ne $tests.Count) {
      throw "$Path run ${run}: $($phases['per'].Count) timing blocks for $($tests.Count) files"
    }
    $rounds += [pscustomobject]@{
      run = $run; wall = $sw.ElapsedMilliseconds; peak = [int]$report.peak_rss_mb
      passed = $ok; failed = $tests.Count - $ok; total = $tests.Count
      median = (Median $ms); p90 = (Pct $ms 90); p99 = (Pct $ms 99); max = (Pct $ms 100)
      phases = $phases
    }
  }
  $nodeRows = @()
  if ($WithNode) {
    foreach ($f in $files) {
      $sw = [Diagnostics.Stopwatch]::StartNew()
      $p = Start-Process -FilePath $Node -ArgumentList @('"' + $f + '"') -WorkingDirectory $Cwd -PassThru -WindowStyle Hidden
      $peak = 0
      while (-not $p.HasExited) {
        try {
          $p.Refresh()
          if ($p.WorkingSet64 -gt $peak) { $peak = $p.WorkingSet64 }
        } catch { }
        Start-Sleep -Milliseconds 5
      }
      $p.WaitForExit()
      $sw.Stop()
      $nodeRows += [pscustomobject]@{
        file = $f; ok = ($p.ExitCode -eq 0); ms = $sw.Elapsed.TotalMilliseconds
        peak = [Math]::Round($peak / 1MB, 1)
      }
    }
  }
  return [pscustomobject]@{ path = $Path; files = $files; rounds = $rounds; node = $nodeRows }
}

# ---- node warm: one process imports every file, module cache kept -------
# This is the control that limits the claim: it is cheaper per file than the
# runtime, and the only thing it does not give is isolation.
function Measure-NodeWarm($files) {
  $list = Join-Path $tmp 'warm.json'
  $js = Join-Path $tmp 'warm.mjs'
  ConvertTo-Json -InputObject @($files) -Compress | Set-Content -LiteralPath $list -Encoding utf8
  @'
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
const list = JSON.parse(readFileSync(process.argv[2], "utf8"));
for (const f of list) await import(pathToFileURL(f).href);
'@ | Set-Content -LiteralPath $js -Encoding utf8
  $sw = [Diagnostics.Stopwatch]::StartNew()
  Push-Location $Cwd
  try { & $Node $js $list | Out-Null } finally { Pop-Location }
  $sw.Stop()
  $wall = $sw.Elapsed.TotalMilliseconds
  $sw2 = [Diagnostics.Stopwatch]::StartNew()
  & $Node -e '' | Out-Null
  $sw2.Stop()
  $startup = $sw2.Elapsed.TotalMilliseconds
  return [pscustomobject]@{ wall = $wall; startup = $startup; perFile = (($wall - $startup) / [Math]::Max(1, $files.Count)) }
}

# ---- F13: one body-heavy job (20 components, 258 modules) ---------------
function Measure-F13 {
  $stdout = Join-Path $tmp 'f13.jsonl'
  $stderr = Join-Path $tmp 'f13.timing.txt'
  $env:AETOX_TIMING = '1'
  Push-Location $Repo
  try {
    & $Aetox run --json "--allow-fs=$Repo" --timeout=120s 'fixtures/svelte/compile.mjs' > $stdout 2> $stderr
  } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0) { throw "F13 fixture exit $LASTEXITCODE (see $stdout)" }
  $jobs = @(Read-Timing $stderr)
  if ($jobs.Count -ne 1) { throw "F13: expected one job, got $($jobs.Count)" }
  return (Read-Phases $jobs)
}

# ---- the report text ----------------------------------------------------
function Report-Corpus($m, $title) {
  $lines = @()
  $lines += $title
  $lines += $m.path
  $lines += ''
  $lines += 'run  wall_ms  host_peak_mb  passed/failed  files  median_ms  p90_ms  p99_ms  max_ms'
  foreach ($r in $m.rounds) {
    $lines += ('{0,3}  {1,7}  {2,12}  {3,13}  {4,5}  {5,9:N1}  {6,6:N1}  {7,6:N1}  {8,6:N1}' -f $r.run, $r.wall, $r.peak,
      "$($r.passed)/$($r.failed)", $r.total, $r.median, $r.p90, $r.p99, $r.max)
  }
  $ph = $m.rounds[-1].phases
  $lines += ''
  $lines += 'per-file phases (mean over every job of the last run, ms)'
  $lines += ('  setup   {0,7:N1}   job-new {1:N1} · isolate {2:N1} · context {3:N1} · bridge {4:N2}' -f
    ($ph['jobs'] + $ph['isolate'] + $ph['context'] + $ph['bridge']), $ph['jobs'], $ph['isolate'], $ph['context'], $ph['bridge'])
  $lines += ('  env     {0,7:N1}   prelude' -f $ph['prelude'])
  $lines += ('  import  {0,7:N1}   load {1:N1} before it; inside: resolve {2:N1} · read {3:N1} · compile {4:N1} (overlapping timers)' -f
    $ph['import'], $ph['load'], $ph['resolve'], $ph['read'], $ph['compile'])
  $lines += ('  body    {0,7:N1}   evaluate' -f $ph['body'])
  $lines += ('  modules per file: mean {0:N1}, max {1}' -f $ph['modules'], ($ph['per'] | ForEach-Object { $_.modules } | Measure-Object -Maximum).Maximum)
  if ($m.node.Count) {
    $nms = @($m.node | ForEach-Object { $_.ms })
    $npeak = @($m.node | ForEach-Object { $_.peak })
    $lines += ''
    $lines += ('node — one process per file: {0} files, {1}/{0} passed, median {2:N1} ms, p90 {3:N1}, p99 {4:N1}, max {5:N1}' -f
      $m.node.Count, @($m.node | Where-Object { $_.ok }).Count, (Median $nms), (Pct $nms 90), (Pct $nms 99), (Pct $nms 100))
    $lines += ('  peak RSS per process: median {0:N1} MB, max {1:N1} MB' -f (Median $npeak), (Pct $npeak 100))
    $lines += ('  per file, median: aetox {0:N1} ms vs node {1:N1} ms = {2:N0}% of node' -f $m.rounds[-1].median, (Median $nms), (100 * $m.rounds[-1].median / (Median $nms)))
    $lines += ('  host peak: aetox {0} MB (one host) vs node {1:N1} MB (one process)' -f $m.rounds[-1].peak, (Pct $npeak 100))
  }
  return $lines
}

# ---- the run ------------------------------------------------------------
$a = Measure-Corpus $Corpus $Limit $Runs $true 'a'
$b = $null
$f13 = $null
$warm = $null
if ($Check) {
  $b = Measure-Corpus $Floor $Limit 1 $true 'b'
  $f13 = Measure-F13
  $warm = Measure-NodeWarm $a.files
}

$stamp = [DateTime]::Now.ToString('yyyy-MM-dd HH:mm', [Globalization.CultureInfo]::InvariantCulture)
$lines = @()
$lines += "per-file cost — $stamp"
$lines += "cwd:    $Cwd"
$lines += "node:   $(& $Node --version)   aetox: $(& $Aetox version 2>&1 | Select-Object -Last 1)"
$lines += ''
$lines += Report-Corpus $a 'aetox-rt test — corpus A'
if ($b) {
  $lines += ''
  $lines += Report-Corpus $b 'aetox-rt test — corpus B (floor)'
}
if ($f13) {
  $lines += ''
  $lines += 'corpus C — F13 compile.mjs, one job, 258 modules'
  $lines += ('  total {0:N1} ms   setup {1:N1} · env {2:N1} · load {3:N1} · instantiate {4:N1} (resolve {5:N1} · compile {6:N1} · read {7:N1}) · body {8:N1}' -f
    ($f13['jobs'] + $f13['isolate'] + $f13['context'] + $f13['bridge'] + $f13['prelude'] + $f13['load'] + $f13['import'] + $f13['body']),
    ($f13['jobs'] + $f13['isolate'] + $f13['context'] + $f13['bridge']), $f13['prelude'], $f13['load'], $f13['import'], $f13['resolve'], $f13['compile'], $f13['read'], $f13['body'])
}

$break = 0
if ($Check) {
  $pa = $a.rounds[-1].phases
  $envms = $pa['prelude']
  $nodeMedian = 0
  if ($a.node.Count) { $nodeMedian = Median @($a.node | ForEach-Object { $_.ms }) }
  $f13load = $f13['load'] + $f13['import']
  $lines += ''
  $lines += 'budget — docs/RUN-02.md §5 (hold: a capability that breaks one is not done)'
  function Line($id, $ok, $what) {
    if ($ok) { return "PASS $id $what" }
    $script:break++
    return "BREAK $id $what"
  }
  $lines += Line 'C1' (($a.rounds[-1].median -le 15) -and ($a.rounds[-1].p90 -le 30)) `
    ('corpus A per-file median {0:N1} ms (≤15), p90 {1:N1} ms (≤30)' -f $a.rounds[-1].median, $a.rounds[-1].p90)
  $lines += Line 'C2' ($a.rounds[-1].peak -le 40) `
    ('corpus A host peak {0} MB for {1} files (≤40)' -f $a.rounds[-1].peak, $a.rounds[-1].total)
  # 32, not the 21-22 the floor normally shows: one full -Check sequence peaked
  # at 28 MB, and a gate that flakes on its own noise teaches nobody anything.
  $lines += Line 'C3' (($b.rounds[-1].median -le 4) -and ($b.rounds[-1].peak -le 32)) `
    ('corpus B floor median {0:N1} ms (≤4), host peak {1} MB (≤32)' -f $b.rounds[-1].median, $b.rounds[-1].peak)
  $lines += Line 'C4' ($envms -le 5) ('env per file {0:N1} ms (≤5) — the room a DOM environment may take' -f $envms)
  $lines += Line 'C5' (($a.rounds[-1].failed -eq 0) -and ($b.rounds[-1].failed -eq 0)) `
    ('all files pass: A {0}/{1}, B {2}/{3}' -f $a.rounds[-1].passed, $a.rounds[-1].total, $b.rounds[-1].passed, $b.rounds[-1].total)
  $lines += ''
  $lines += 'targets (printed, never fail the run)'
  $lines += ('T1 resolve per file on corpus A: {0:N1} ms (target ≤3)' -f $pa['resolve'])
  $lines += ('T2 per-file median against node: {0:N0}% (target ≤10%)' -f (100 * $a.rounds[-1].median / [Math]::Max(1, $nodeMedian)))
  $lines += ('T3 corpus C module load against body: {0:N0} vs {1:N0} ms = {2:N1}x (target ≤2x)' -f $f13load, $f13['body'], ($f13load / [Math]::Max(0.1, $f13['body'])))
  $lines += ('T4 per-file median against node warm, no isolation: {0:N1}x (target ≤2x) — node {1:N2} ms/file, wall {2:N0} ms for {3} files' -f
    ($a.rounds[-1].median / [Math]::Max(0.01, $warm.perFile)), $warm.perFile, $warm.wall, $a.files.Count)

}

$text = $lines -join "`r`n"
$text | Set-Content -LiteralPath $Out -Encoding utf8
Write-Output $text
if ($break -gt 0) { exit 1 }
