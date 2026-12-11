# Cold and warm install of the audit's 7-dependency AI project, three package
# managers, one machine, interleaved so neither the network nor the disk drifts
# in one manager's favour.
#
#   pwsh -File verify/bench/install.ps1                    # 3 runs each, cold + warm
#   pwsh -File verify/bench/install.ps1 -Runs 1 -Only aetox-rt -Phase cold
#   pwsh -File verify/bench/install.ps1 -Tag p2-prefetch   # names the log dir
#
# The project is audit §2.3: @anthropic-ai/sdk openai @modelcontextprotocol/sdk
# zod vite typescript svelte, all with --ignore-scripts. Every run gets a fresh
# project directory and a fresh cache directory, so "cold" means cold for all
# three managers:
#
#   npm      --cache <dir>
#   bun      BUN_INSTALL_CACHE_DIR=<dir>
#   aetox-rt the store at <project>/.aetox-rt/store, in a project dir created
#            for that run only
#
# "warm" is the same project with node_modules deleted and the cache kept, which
# is the number K7 also compares (baseline: aetox 8.75 s vs npm 10.0 s).
#
# Prints one line per tool per run, a median/p10/p90 line per phase, and the
# ratios the scoreboard reads:
#
#   RATIO install cold aetox-rt/npm 3.10
#
# With AETOX_INSTALL_REPORT=1 in the child environment, aetox-rt also prints one
# `install.report {...}` line per run; those are echoed under "--- report" so a
# step's own breakdown sits beside its wall time.
#
# Exit 1 if any install fails or a builder is running (a run under a compiler is
# not a number).
param(
  [int]$Runs = 3,
  [string]$Rtd = "",
  [string]$Only = "npm,aetox-rt,bun",
  [string]$Phase = "cold,warm",
  [string]$Tag = "",
  [switch]$AllowBusy
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
if (-not $Tag) { $Tag = 'run' }
$work = Join-Path $root ('.aetox-rt\bench\install\' + $Tag)
$bun = Join-Path $root '.tools\bun\bun-windows-x64\bun.exe'
New-Item -ItemType Directory -Force $work | Out-Null

$deps = [ordered]@{
  '@anthropic-ai/sdk'         = '*'
  'openai'                    = '*'
  '@modelcontextprotocol/sdk' = '*'
  'zod'                       = '*'
  'vite'                      = '*'
  'typescript'                = '*'
  'svelte'                    = '*'
}
$manifest = [ordered]@{
  name         = 'aetox-install-bench'
  version      = '1.0.0'
  private      = $true
  dependencies = $deps
}
$manifestJson = ($manifest | ConvertTo-Json -Depth 4)

function Head {
  $sha = (& git -C $root rev-parse HEAD) 2>$null
  Write-Host "commit $sha"
  Write-Host "tag $Tag"
  Write-Host ("project: 7 deps (audit §2.3) " + ($deps.Keys -join ' '))
  Write-Host "flags: --ignore-scripts  phases: $Phase  runs: $Runs"
  Write-Host ("aetox-rt {0} sha256 {1}" -f $Rtd, (Get-FileHash $Rtd -Algorithm SHA256).Hash.ToLower())
  $tools = Join-Path (Split-Path -Parent $Rtd) 'aetox-rt-tools.exe'
  if (Test-Path $tools) { Write-Host ("aetox-rt-tools {0} sha256 {1}" -f $tools, (Get-FileHash $tools -Algorithm SHA256).Hash.ToLower()) }
  # A benchmark run while a compiler is alive is invalid (brief §3). A
  # long-lived `go run ./cmd/modelmux` is a server written in Go, not a compiler,
  # so go.exe counts only when its own command line carries a build verb.
  $alive = @(
    Get-Process cargo, rustc, link -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process -Filter "Name='go.exe'" -ErrorAction SilentlyContinue |
      Where-Object { $_.CommandLine -and $_.CommandLine -match '(?i)\bgo(\.exe)?"?\s+(build|test|vet|install|generate)(\s|$)' } |
      ForEach-Object { [pscustomobject]@{ Name = 'go'; Id = $_.ProcessId } }
  )
  if ($alive.Count) {
    Write-Host ('builders alive: ' + (($alive | ForEach-Object { "$($_.Name)#$($_.Id)" }) -join ','))
  } else {
    Write-Host 'builders alive: (none)'
  }
  return $alive
}

function Invoke-Timed([string]$file, [string[]]$argv, [string]$cwd, [hashtable]$env, [string]$tag) {
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $file
  $psi.WorkingDirectory = $cwd
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  foreach ($a in $argv) { $psi.ArgumentList.Add($a) }
  if ($env) { foreach ($k in $env.Keys) { $psi.Environment[$k] = [string]$env[$k] } }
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
  @{ ms = $sw.Elapsed.TotalMilliseconds; exit = $p.ExitCode; out = $so.Result; err = $se.Result }
}

function NodeModuleFiles([string]$dir) {
  $nm = Join-Path $dir 'node_modules'
  if (-not (Test-Path $nm)) { return 0 }
  @(Get-ChildItem -Recurse -File -Force $nm -ErrorAction SilentlyContinue).Count
}

# Pct returns the percentile q of a sorted array (linear interpolation), and the
# median is Pct 50: with N=3 p10/p90 sit near min/max, which is why N is printed
# beside them.
function Pct([double[]]$xs, [double]$q) {
  if (-not $xs -or $xs.Count -eq 0) { return [double]::NaN }
  $s = @($xs | Sort-Object)
  if ($s.Count -eq 1) { return $s[0] }
  $pos = ($s.Count - 1) * $q / 100.0
  $lo = [int][Math]::Floor($pos)
  $hi = [int][Math]::Ceiling($pos)
  if ($lo -eq $hi) { return $s[$lo] }
  return $s[$lo] + ($s[$hi] - $s[$lo]) * ($pos - $lo)
}

$alive = Head
if ($alive.Count -and -not $AllowBusy) { Write-Host 'FAIL: cargo/rustc/go/link is running; this run is not a number (label it noisy with -AllowBusy)'; exit 1 }
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }
if (-not (Test-Path $bun)) { Write-Host "FAIL: bun is missing at $bun"; exit 1 }
# npm on PATH is a .ps1 shim on Windows, and a shim is not a process: the
# .cmd beside it is what a non-shell caller can start.
$npmCmd = Get-Command npm -ErrorAction SilentlyContinue
if (-not $npmCmd) { Write-Host 'FAIL: npm is not on PATH'; exit 1 }
$npm = $npmCmd.Source
if ($npm -like '*.ps1') {
  $candidate = Join-Path (Split-Path -Parent $npm) 'npm.cmd'
  if (Test-Path $candidate) { $npm = $candidate }
}
if ($npm -like '*.ps1') { Write-Host "FAIL: npm resolves to $npm, which is not a startable process"; exit 1 }
Write-Host "npm $npm"
Write-Host "bun $bun"
Write-Host "aetox-rt $Rtd"
Write-Host "work $work"

$tools = @($Only -split ',')
$phases = @($Phase -split ',')
$times = @{}
foreach ($t in $tools) { foreach ($ph in $phases) { $times["$t/$ph"] = @() } }
$failed = @()
$reports = @()
$locks = @()

function Install-Cmd([string]$tool, [string]$dir, [string]$cache) {
  switch ($tool) {
    'npm' { @{ file = $npm; argv = @('install', '--ignore-scripts', '--no-audit', '--no-fund', '--loglevel=error', '--cache', $cache); env = @{} } }
    'bun' { @{ file = $bun; argv = @('install', '--ignore-scripts'); env = @{ BUN_INSTALL_CACHE_DIR = $cache } } }
    'aetox-rt' { @{ file = $Rtd; argv = @('install', '--ignore-scripts'); env = @{ AETOX_INSTALL_REPORT = '1' } } }
    default { throw "unknown tool $tool" }
  }
}

for ($r = 1; $r -le $Runs; $r++) {
  $order = @()
  for ($i = 0; $i -lt $tools.Count; $i++) { $order += $tools[($r - 1 + $i) % $tools.Count] }
  foreach ($ph in $phases) {
    foreach ($tool in $order) {
      $dir = Join-Path $work "proj-$tool-$r"
      $cache = Join-Path $work "cache-$tool-$r"
      if ($ph -eq 'cold') {
        if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
        if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
      } else {
        $nm = Join-Path $dir 'node_modules'
        if (Test-Path $nm) { Remove-Item -Recurse -Force $nm }
        # aetox keeps its store beside the project; a warm run keeps it, as
        # "delete node_modules, keep the cache" says.
      }
      New-Item -ItemType Directory -Force $dir, $cache | Out-Null
      Set-Content -Path (Join-Path $dir 'package.json') -Value $manifestJson -Encoding utf8
      $c = Install-Cmd $tool $dir $cache
      $tag = "install-$tool-$r-$ph"
      $got = Invoke-Timed $c.file $c.argv $dir $c.env $tag
      $files = NodeModuleFiles $dir
      $ok = ($got.exit -eq 0) -and $files -gt 0
      if (-not $ok) { $failed += "$tool/$ph/run$r" }
      $times["$tool/$ph"] += [double]$got.ms
      Write-Host ("install {0,-4} {1,-9} run {2} {3,8:N0} ms  files {4,6}  exit {5}" -f $ph, $tool, $r, $got.ms, $files, $got.exit)
      if (-not $ok -and $got.err) { Write-Host (($got.err -split "`r?`n" | Select-Object -First 5) -join "`n") }
      if ($tool -eq 'aetox-rt') {
        $rep = @($got.out -split "`r?`n" | Where-Object { $_ -like 'install.report *' })
        if ($rep.Count) { $reports += "[$tag] " + $rep[-1] } else { $reports += "[$tag] (no install.report line)" }
        $lk = Join-Path $dir 'aetox-packages.lock.json'
        if (Test-Path $lk) {
          $h = (Get-FileHash $lk -Algorithm SHA256).Hash.ToLower()
          $locks += "[$tag] sha256 $h $((Get-Item $lk).Length) bytes"
          Copy-Item $lk (Join-Path $work "lock-$tag.json") -Force
        }
      }
    }
  }
}

Write-Host '---'
$medians = @{}
foreach ($tool in $tools) {
  foreach ($ph in $phases) {
    $xs = @($times["$tool/$ph"])
    if (-not $xs.Count) { continue }
    $med = Pct $xs 50
    $medians["$tool/$ph"] = $med
    Write-Host ("install {0,-4} {1,-9} median {2,8:N0} ms  p10 {3,7:N0}  p90 {4,7:N0}  N={5}" -f $ph, $tool, $med, (Pct $xs 10), (Pct $xs 90), $xs.Count)
  }
}
foreach ($ph in $phases) {
  foreach ($other in @('npm', 'bun')) {
    if ($medians.ContainsKey("aetox-rt/$ph") -and $medians.ContainsKey("$other/$ph") -and $medians["$other/$ph"] -gt 0) {
      Write-Host ("RATIO install {0} aetox-rt/{1} {2:N2}" -f $ph, $other, ($medians["aetox-rt/$ph"] / $medians["$other/$ph"]))
    }
  }
}

if ($reports.Count) {
  Write-Host '--- report'
  foreach ($line in $reports) { Write-Host $line }
}
if ($locks.Count) {
  Write-Host '--- lockfile'
  foreach ($line in $locks) { Write-Host $line }
}

# What was actually installed, so a later run can be compared (# versions).
$ref = Join-Path $work "proj-$($tools[0])-1\node_modules"
if (Test-Path $ref) {
  foreach ($d in $deps.Keys) {
    $pj = Join-Path $ref "$d\package.json"
    if (Test-Path $pj) { Write-Host ("dep {0} {1}" -f $d, ((Get-Content $pj -Raw | ConvertFrom-Json).version)) }
  }
}

if ($failed.Count) { Write-Host ("FAIL: {0}" -f ($failed -join ' ')); exit 1 }
Write-Host 'PASS: every install completed'
exit 0
