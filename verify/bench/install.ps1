# Cold and warm install of the audit's 7-dependency AI project, three package
# managers, one machine, interleaved so neither the network nor the disk drifts
# in one manager's favour.
#
#   pwsh -File verify/bench/install.ps1                 # 3 runs each, cold + warm
#   pwsh -File verify/bench/install.ps1 -Runs 1          # the overnight budget run
#
# THE QUIET WINDOW IS THE ONLY VALID TIME TO RUN THIS. Brief §3: a benchmark run
# while any cargo, rustc, go or link process is alive is invalid, and a number
# taken beside a build is not a number. The script prints the builder check and
# exits 1 when one is alive; run it in step 9, after every lane has stopped
# building, and capture the whole session's output:
#
#   pwsh -File verify/bench/install.ps1 -Runs 3 *> .aetox-rt/overnight/K7-install.log
#
# $root below is the repository root: $PSScriptRoot here is <repo>\verify\bench,
# and two Split-Path -Parent calls up is <repo>. Moving this file to another
# depth means fixing those two calls.
#
# The project is audit §2.3: @anthropic-ai/sdk openai @modelcontextprotocol/sdk
# zod vite typescript svelte, all with --ignore-scripts. Every run gets a fresh
# project directory and a fresh cache directory, so "cold" means cold for all
# three managers:
#
#   npm      --cache <dir>
#   bun      BUN_INSTALL_CACHE_DIR=<dir>
#   aetox-rt the store at <project>/.aetox-rt/store, freshly created
#
# "warm" is the same project with node_modules deleted and the cache kept. Cold
# is the phase K7's tonight target is read from; warm guards against a change
# that helps cold and hurts warm (the audit's warm figures were aetox 8.75 s
# against npm 10.0 s, §2.3 — the audit's, not this script's).
#
# Prints one line per tool per run and per phase, the median per phase, and the
# cold and warm ratios the scoreboard reads (K7):
#
#   RATIO install cold aetox-rt/npm 3.10
#
# That line is the shape of the output, not a result: 3.10 is the audit's
# 98.4 s / 31.7 s. This script has not produced a number of its own yet.
#
# Exit 1 if any install fails.
param(
  [int]$Runs = 3,
  [string]$Rtd = "",
  [string]$Only = "npm,aetox-rt,bun"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$work = Join-Path $root '.aetox-rt\bench\install'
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

function Head() {
  $sha = (& git -C $root rev-parse HEAD) 2>$null
  Write-Host "commit $sha"
  Write-Host ("project: 7 deps (audit §2.3) " + ($deps.Keys -join ' '))
  Write-Host 'flags: --ignore-scripts'
  $alive = @(Get-Process cargo, rustc, go, link -ErrorAction SilentlyContinue)
  if ($alive) { Write-Host ('builders alive: ' + (($alive | ForEach-Object { $_.Name }) -join ',')) }
  else { Write-Host 'builders alive: (none)' }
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
  @(Get-ChildItem -Recurse -File $nm -ErrorAction SilentlyContinue).Count
}

$alive = Head
if ($alive) { Write-Host 'FAIL: cargo/rustc/go/link is running; this run is not a number'; exit 1 }
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }
if (-not (Test-Path $bun)) { Write-Host "FAIL: bun is missing at $bun"; exit 1 }
$npm = (Get-Command npm -ErrorAction SilentlyContinue).Source
if (-not $npm) { Write-Host 'FAIL: npm is not on PATH'; exit 1 }
# PowerShell resolves npm to npm.ps1 on Windows, and Process.Start cannot launch a
# .ps1 (it is a shim, not an executable): every cold npm install failed at line 95
# with "The specified executable is not a valid application for this OS platform".
# npm.cmd beside it is the same npm CLI with the same arguments — prefer it. This
# is the launcher, not the measurement: same binary, same flags, same timing.
if ($npm -like '*.ps1') {
  $cmd = [System.IO.Path]::ChangeExtension($npm, '.cmd')
  if (Test-Path $cmd) { $npm = $cmd }
}
Write-Host "npm $npm"
Write-Host "bun $bun"
Write-Host "aetox-rt $Rtd"

$tools = @($Only -split ',')
$times = @{}
foreach ($t in $tools) { $times["$t/cold"] = @(); $times["$t/warm"] = @() }
$failed = @()

function Install-Cmd([string]$tool, [string]$dir, [string]$cache) {
  switch ($tool) {
    'npm' { @{ file = $npm; argv = @('install', '--ignore-scripts', '--no-audit', '--no-fund', '--loglevel=error', '--cache', $cache); env = @{} } }
    'bun' { @{ file = $bun; argv = @('install', '--ignore-scripts'); env = @{ BUN_INSTALL_CACHE_DIR = $cache } } }
    'aetox-rt' { @{ file = $Rtd; argv = @('install', '--ignore-scripts'); env = @{} } }
    default { throw "unknown tool $tool" }
  }
}

for ($r = 1; $r -le $Runs; $r++) {
  $order = @()
  for ($i = 0; $i -lt $tools.Count; $i++) { $order += $tools[($r - 1 + $i) % $tools.Count] }
  foreach ($phase in @('cold', 'warm')) {
    foreach ($tool in $order) {
      $dir = Join-Path $work "proj-$tool-$r"
      $cache = Join-Path $work "cache-$tool-$r"
      if ($phase -eq 'cold') {
        if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
        if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
      } else {
        $nm = Join-Path $dir 'node_modules'
        if (Test-Path $nm) { Remove-Item -Recurse -Force $nm }
      }
      New-Item -ItemType Directory -Force $dir, $cache | Out-Null
      Set-Content -Path (Join-Path $dir 'package.json') -Value $manifestJson -Encoding utf8
      $c = Install-Cmd $tool $dir $cache
      $tag = "install-$tool-$r-$phase"
      $got = Invoke-Timed $c.file $c.argv $dir $c.env $tag
      $files = NodeModuleFiles $dir
      $ok = ($got.exit -eq 0) -and $files -gt 0
      if (-not $ok) { $failed += "$tool/$phase/run$r" }
      $times["$tool/$phase"] += [double]$got.ms
      Write-Host ("install {0,-4} {1,-9} run {2} {3,8:N0} ms  files {4,6}  exit {5}" -f $phase, $tool, $r, $got.ms, $files, $got.exit)
      if (-not $ok -and $got.err) { Write-Host (($got.err -split "`r?`n" | Select-Object -First 5) -join "`n") }
    }
  }
}

Write-Host '---'
$medians = @{}
foreach ($tool in $tools) {
  foreach ($phase in @('cold', 'warm')) {
    $xs = @($times["$tool/$phase"])
    if (-not $xs.Count) { continue }
    if ($Runs -gt 1) {
      $sorted = @($xs | Sort-Object)
      $med = if ($sorted.Count % 2) { $sorted[[int][Math]::Floor($sorted.Count / 2)] } else { ($sorted[$sorted.Count / 2 - 1] + $sorted[$sorted.Count / 2]) / 2 }
    } else { $med = $xs[0] }
    $medians["$tool/$phase"] = $med
    Write-Host ("install {0,-4} {1,-9} median {2,8:N0} ms  N={3}  runs {4}" -f $phase, $tool, $med, $xs.Count, (($xs | ForEach-Object { '{0:N0}' -f $_ }) -join ' '))
  }
}
foreach ($phase in @('cold', 'warm')) {
  foreach ($other in @('npm', 'bun')) {
    if ($medians.ContainsKey("aetox-rt/$phase") -and $medians.ContainsKey("$other/$phase") -and $medians["$other/$phase"] -gt 0) {
      Write-Host ("RATIO install {0} aetox-rt/{1} {2:N2}" -f $phase, $other, ($medians["aetox-rt/$phase"] / $medians["$other/$phase"]))
    }
  }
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
