# AI SDK smoke (K8) — the seven-dependency project the audit measured, run on
# node, aetox-rt and bun, with the three output blocks compared line for line.
#
#   pwsh -File verify/ai-smoke.ps1                # install if needed, then measure
#   pwsh -File verify/ai-smoke.ps1 -InstallOnly   # only fill .aetox-rt/ai-proj
#   pwsh -File verify/ai-smoke.ps1 -Runs 1
#
# The project is installed once, with npm, into .aetox-rt/ai-proj (gitignored):
# the subject here is what the SDKs do at run time, not how fast they arrived —
# that is K7, verify/bench/install.ps1. Every runtime runs the same file from the
# same directory, so the single node_modules is visible to all three.
#
# K8 counts the second run (the audit's first run after install was a 7,201 ms
# cold-disk outlier, §2.4), so one warmup is discarded and the median of -Runs
# follows it. Prints:
#
#   ai-smoke node      first  705 ms  median 690 ms  N=3
#   RATIO ai-smoke aetox-rt/bun 1.35
#
# Every aetox-rt invocation passes --json (decision D1): today it is the event
# stream, once raw stdout lands it is the only flag that still gives it, and it
# reproduces today's bytes exactly — right on both sides of the merge. $Json is
# that flag, set once below.
#
# Exit 1 if any runtime fails, if the blocks differ, or if the block is empty.
# -AllowNoisy turns a live cargo/rustc/go/link process from a refusal into a
# labelled, direction-only measurement; no gate passes it.
param(
  [switch]$InstallOnly,
  [int]$Runs = 3,
  [string]$Rtd = "",
  [switch]$AllowNoisy
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# D1: the one flag every aetox-rt run below carries.
$Json = @('--json')
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$proj = Join-Path $root '.aetox-rt\ai-proj'
$fixture = Join-Path $root 'fixtures\audit\ai-smoke.mjs'
$bun = Join-Path $root '.tools\bun\bun-windows-x64\bun.exe'
$logs = Join-Path $root '.aetox-rt\bench\ai-smoke'
New-Item -ItemType Directory -Force $logs | Out-Null

$deps = [ordered]@{
  '@anthropic-ai/sdk'         = '*'
  'openai'                    = '*'
  '@modelcontextprotocol/sdk' = '*'
  'zod'                       = '*'
  'vite'                      = '*'
  'typescript'                = '*'
  'svelte'                    = '*'
}

function Ensure-Project() {
  if (Test-Path (Join-Path $proj 'node_modules\@modelcontextprotocol\sdk')) { return $true }
  Write-Host '== installing 7 deps into .aetox-rt\ai-proj (once)'
  if (Test-Path $proj) { Remove-Item -Recurse -Force $proj }
  New-Item -ItemType Directory -Force $proj | Out-Null
  $manifest = [ordered]@{ name = 'aetox-ai-proj'; version = '1.0.0'; private = $true; dependencies = $deps }
  Set-Content -Path (Join-Path $proj 'package.json') -Value ($manifest | ConvertTo-Json -Depth 4) -Encoding utf8
  $npm = (Get-Command npm -ErrorAction SilentlyContinue).Source
  if (-not $npm) { Write-Host 'FAIL: npm is not on PATH'; return $false }
  Push-Location $proj
  try { & $npm install --ignore-scripts --no-audit --no-fund --loglevel=error 2>&1 | Out-Host } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path (Join-Path $proj 'node_modules\@modelcontextprotocol\sdk'))) {
    Write-Host 'FAIL: the 7-dep project did not install'
    return $false
  }
  return $true
}

# aetox-rt's job events become the program's stdout as of lane S (D1: raw bytes).
# Until then every line is a JSON event, so normalise both shapes to text here —
# this is a reader of either output, not a special case for one runtime.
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

function Invoke-Timed([string]$file, [string[]]$argv, [string]$tag) {
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $file
  $psi.WorkingDirectory = $proj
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
  $so.Result | Set-Content (Join-Path $logs "$tag.out") -Encoding utf8
  $se.Result | Set-Content (Join-Path $logs "$tag.err") -Encoding utf8
  @{ ms = $sw.Elapsed.TotalMilliseconds; exit = $p.ExitCode; stdout = $so.Result; stderr = $se.Result }
}

if (-not (Ensure-Project)) { exit 1 }
if ($InstallOnly) { Write-Host 'PASS: .aetox-rt\ai-proj is ready'; exit 0 }
if (-not (Test-Path $fixture)) { Write-Host "FAIL: missing $fixture"; exit 1 }
if (-not (Test-Path $Rtd)) { Write-Host 'FAIL: build first (verify/build-windows.ps1)'; exit 1 }
if (-not (Test-Path $bun)) { Write-Host "FAIL: bun is missing at $bun"; exit 1 }
Copy-Item $fixture (Join-Path $proj 'ai-smoke.mjs') -Force

$sha = (& git -C $root rev-parse HEAD) 2>$null
Write-Host "commit $sha"
Write-Host "project $proj"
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
if ($alive -and -not $AllowNoisy) {
  Write-Host 'FAIL: cargo/rustc/go/link is running; this run is not a number (use -AllowNoisy for a direction-only number)'
  exit 1
}
if ($alive) { Write-Host 'WARNING: noisy — direction only; a build was running during this measurement' }

$runtimes = [ordered]@{
  'node'     = @{ file = 'node'; argv = @('ai-smoke.mjs') }
  'aetox-rt' = @{ file = $Rtd; argv = @('run') + $Json + @("--allow-fs=$root", '--allow-net=127.0.0.1', '--allow-env=*', '--timeout=120s', 'ai-smoke.mjs') }
  'bun'      = @{ file = $bun; argv = @('ai-smoke.mjs') }
}

$blocks = @{}
$medians = @{}
$firsts = @{}
$failed = 0
foreach ($name in $runtimes.Keys) {
  $r = $runtimes[$name]
  $warm = Invoke-Timed $r.file $r.argv "ai-smoke-$name-warmup"
  if ($warm.exit -ne 0) {
    Write-Host "FAIL $name warmup exit $($warm.exit)"
    Write-Host (($warm.stderr -split "`r?`n" | Select-Object -First 8) -join "`n")
    $failed++
    continue
  }
  $blocks[$name] = To-ProgramText $warm.stdout
  $firsts[$name] = $warm.ms
  $xs = @()
  for ($i = 1; $i -le $Runs; $i++) {
    $got = Invoke-Timed $r.file $r.argv "ai-smoke-$name-$i"
    if ($got.exit -ne 0) { Write-Host "FAIL $name run $i exit $($got.exit)"; $failed++; continue }
    $xs += [double]$got.ms
    if ((To-ProgramText $got.stdout) -ne $blocks[$name]) { Write-Host "FAIL $name run $i printed a different block than its warmup" }
  }
  if (-not $xs.Count) { $failed++; continue }
  $sorted = @($xs | Sort-Object)
  $med = if ($sorted.Count % 2) { $sorted[[int][Math]::Floor($sorted.Count / 2)] } else { ($sorted[$sorted.Count / 2 - 1] + $sorted[$sorted.Count / 2]) / 2 }
  $medians[$name] = $med
  Write-Host ("ai-smoke {0,-9} first {1,7:N0} ms  median {2,7:N0} ms  N={3}  runs {4}" -f $name, $warm.ms, $med, $xs.Count, (($xs | ForEach-Object { '{0:N0}' -f $_ }) -join ' '))
  Write-Host ("ai-smoke {0,-9} sha256 {1}" -f $name, (([System.BitConverter]::ToString([System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($blocks[$name]))) -replace '-', '').ToLower()))
}

if ($failed) { Write-Host "FAIL: $failed runtime(s) did not complete"; exit 1 }

$ref = $blocks['node']
$same = $true
foreach ($name in $blocks.Keys) {
  if ($blocks[$name] -ne $ref) {
    $same = $false
    Write-Host "DIFF $name vs node:"
    $a = $ref -split "`n"; $b = $blocks[$name] -split "`n"
    for ($i = 0; $i -lt [Math]::Max($a.Count, $b.Count); $i++) {
      if ($a[$i] -ne $b[$i]) { Write-Host ("  line {0}: node={1} | {2}={3}" -f ($i + 1), $a[$i], $name, $b[$i]) }
    }
  }
}
Write-Host '--- node block ---'
Write-Host $ref
Write-Host '--- end ---'
if (-not $ref.Trim()) { Write-Host 'FAIL: the node block is empty'; exit 1 }
$lines = @($ref -split "`n")
if ($lines.Count -ne 5) { Write-Host "FAIL: expected 5 output lines, got $($lines.Count)" ; exit 1 }
if (-not $same) { Write-Host 'FAIL: the three output blocks differ'; exit 1 }

foreach ($other in @('bun', 'node')) {
  if ($medians.ContainsKey('aetox-rt') -and $medians.ContainsKey($other) -and $medians[$other] -gt 0) {
    Write-Host ("RATIO ai-smoke aetox-rt/{0} {1:N2}" -f $other, ($medians['aetox-rt'] / $medians[$other]))
  }
}
Write-Host 'PASS: node, aetox-rt and bun printed the same 5 lines'
exit 0
