# verify/node-suite.ps1 — K1 gate.
#
# Runs every test listed in verify/node-suite-floor.json against aetox and fails
# if any of them stops passing. The floor is the set aetox passed when it was
# written; a test may leave it only through a reason string a reviewer approves,
# never by editing this script or the test.
#
#   pwsh -File verify/node-suite.ps1
#   pwsh -File verify/node-suite.ps1 --only=test-fs-*
#   pwsh -File verify/node-suite.ps1 -Aetox bin\aetox-rt.exe -Concurrency 8
#
# Exit 0  every floor test passed
# Exit 1  at least one floor test failed (the failing names are printed)
# Exit 2  the gate could not run: no Node checkout, no floor file, no binary
#
# Written for Windows PowerShell 5.1 as well as pwsh 7: no ternaries, no ??.

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

# --- argument parsing -------------------------------------------------------
# -File passes the arguments through verbatim, so "--only=GLOB" reaches us as a
# bare word. Bind both spellings by hand rather than through param().

$opt = [ordered]@{
  only        = ''
  suite       = '.aetox-rt/node-src'
  floor       = 'verify/node-suite-floor.json'
  aetox       = ''
  exe         = 'bin/aetox-nodesuite.exe'
  concurrency = 0
}

$argv = @($args)
for ($i = 0; $i -lt $argv.Count; $i++) {
  $a = [string]$argv[$i]
  if ($a -match '^--?([A-Za-z][A-Za-z0-9]*)=(.*)$') {
    $key = $Matches[1].ToLowerInvariant()
    $val = $Matches[2]
  } elseif ($a -match '^--?([A-Za-z][A-Za-z0-9]*)$') {
    $key = $Matches[1].ToLowerInvariant()
    $val = ''
    if ($i + 1 -lt $argv.Count -and ([string]$argv[$i + 1]) -notmatch '^--?[A-Za-z]') {
      $i++
      $val = [string]$argv[$i]
    }
  } else {
    Write-Host "node-suite: unrecognised argument '$a'"
    exit 2
  }
  if (-not $opt.Contains($key)) {
    Write-Host "node-suite: unknown option --$key (known: --only --suite --floor --aetox --exe --concurrency)"
    exit 2
  }
  $opt[$key] = $val
}

# --- resolve paths relative to the repo root --------------------------------

$root = Split-Path -Parent $PSScriptRoot
if (-not $root) { $root = (Get-Location).Path }

function Resolve-RepoPath([string]$p) {
  if ([System.IO.Path]::IsPathRooted($p)) { return $p }
  return [System.IO.Path]::GetFullPath((Join-Path $root $p))
}

$suiteDir = Resolve-RepoPath $opt.suite
$floorPath = Resolve-RepoPath $opt.floor
$exePath = Resolve-RepoPath $opt.exe

if ($opt.aetox -ne '') {
  $aetoxPath = Resolve-RepoPath $opt.aetox
} else {
  $aetoxPath = Resolve-RepoPath 'bin/aetox-rt.exe'
}

# --- inputs the gate cannot invent ------------------------------------------

if (-not (Test-Path (Join-Path $suiteDir 'test/parallel'))) {
  Write-Host "node-suite: SKIP-EXIT2 - no Node checkout at $suiteDir"
  Write-Host '  fetch it with (brief T1):'
  Write-Host '    git clone --depth 1 --branch v22.23.2 --filter=blob:none --sparse https://github.com/nodejs/node .aetox-rt/node-src'
  Write-Host '    git -C .aetox-rt/node-src sparse-checkout set test/common test/parallel test/fixtures'
  exit 2
}

if (-not (Test-Path $floorPath)) {
  Write-Host "node-suite: SKIP-EXIT2 - no floor file at $floorPath"
  Write-Host '  produce it with:'
  Write-Host '    bin\aetox-nodesuite.exe baseline --suite=.aetox-rt/node-src --out=.aetox-rt/node-suite --emit-floor=verify/node-suite-floor.json'
  exit 2
}

if (-not (Test-Path $exePath)) {
  Write-Host "node-suite: SKIP-EXIT2 - no runner at $exePath"
  Write-Host '  build it with: go build -o bin/aetox-nodesuite.exe ./cmd/aetox-nodesuite'
  exit 2
}

if (-not (Test-Path $aetoxPath)) {
  Write-Host "node-suite: SKIP-EXIT2 - no aetox binary at $aetoxPath"
  Write-Host '  pass one with -Aetox <path>, or build bin\aetox-rt.exe'
  exit 2
}

$floor = Get-Content -Raw -Path $floorPath | ConvertFrom-Json
if (-not ($floor.PSObject.Properties.Name -contains 'floor')) {
  Write-Host "node-suite: SKIP-EXIT2 - $floorPath has no 'floor' array"
  exit 2
}

$names = @($floor.floor)
if ($opt.only -ne '') {
  $names = @($names | Where-Object { $_ -like $opt.only })
}

if ($names.Count -eq 0) {
  if ($opt.only -ne '') {
    Write-Host "node-suite: no floor test matches --only=$($opt.only)"
    exit 2
  }
  Write-Host "node-suite: FAIL - the floor at $floorPath is empty, so this gate proves nothing"
  exit 1
}

Write-Host "node-suite: $($names.Count) floor tests from $floorPath"
Write-Host "  floor made $(if ($floor.PSObject.Properties.Name -contains 'generated') { $floor.generated } else { 'unknown' }) by $($floor.runtime)"
Write-Host "  suite $suiteDir"
Write-Host "  aetox $aetoxPath"

# The floor names the binary and its sha256 it was measured on. A different binary
# is not a failure -- the gate is about the tests -- but it is the first thing to
# look at when a case flips, so it is said out loud rather than left to the reader.
$binSha = (Get-FileHash -Algorithm SHA256 -Path $aetoxPath).Hash.ToLowerInvariant()
if (($floor.PSObject.Properties.Name -contains 'binary_sha256') -and $floor.binary_sha256) {
  if ($binSha -ne ([string]$floor.binary_sha256).ToLowerInvariant()) {
    Write-Host "  note: the floor was measured on a different binary"
    Write-Host "        floor  $($floor.binary_sha256)"
    Write-Host "        aetox  $binSha"
  } else {
    Write-Host "  binary sha256 matches the floor"
  }
}

# --- run --------------------------------------------------------------------

$outDir = Join-Path $root '.aetox-rt/node-suite/gate'
if (Test-Path $outDir) { Remove-Item -Recurse -Force $outDir }
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

$runArgs = @(
  'run',
  "--runtime=aetox",
  "--suite=$suiteDir",
  "--out=$outDir",
  "--aetox=$aetoxPath",
  "--tests-from=$floorPath",
  '--quiet'
)
if ($opt.only -ne '') { $runArgs += "--only=$($opt.only)" }
if ([int]$opt.concurrency -gt 0) { $runArgs += "--concurrency=$($opt.concurrency)" }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
& $exePath @runArgs 2>&1 | ForEach-Object { Write-Host "  $_" }
$runnerExit = $LASTEXITCODE
$sw.Stop()

$jsonl = Join-Path $outDir 'aetox.jsonl'
if (-not (Test-Path $jsonl)) {
  Write-Host "node-suite: FAIL - the runner wrote no rows ($jsonl); runner exit $runnerExit"
  exit 1
}

$rows = @{}
foreach ($line in [System.IO.File]::ReadAllLines($jsonl)) {
  if ([string]::IsNullOrWhiteSpace($line)) { continue }
  $r = $line | ConvertFrom-Json
  $rows[[string]$r.test] = $r
}

# --- verdict ----------------------------------------------------------------

$pass = 0
$fail = 0
$failLines = New-Object System.Collections.ArrayList

foreach ($name in $names) {
  $r = $null
  if ($rows.ContainsKey($name)) { $r = $rows[$name] }
  if ($null -eq $r) {
    Write-Host "FAIL $name - not enumerated (the suite no longer has it)"
    $fail++
    [void]$failLines.Add($name)
    continue
  }
  if ($r.status -eq 'pass') {
    Write-Host "PASS $name ($($r.ms) ms)"
    $pass++
    continue
  }
  $why = [string]$r.status
  if ($r.PSObject.Properties.Name -contains 'class' -and $r.class) { $why += " class=$($r.class)" }
  if ($r.PSObject.Properties.Name -contains 'exit') { $why += " exit=$($r.exit)" }
  $detail = ''
  if ($r.PSObject.Properties.Name -contains 'detail' -and $r.detail) { $detail = [string]$r.detail }
  if ($detail.Length -gt 160) { $detail = $detail.Substring(0, 160) + '...' }
  if ($detail -ne '') { $why += " - $detail" }
  Write-Host "FAIL $name $why"
  $fail++
  [void]$failLines.Add($name)
}

$secs = [math]::Round($sw.Elapsed.TotalSeconds, 1)
$total = $pass + $fail
if ($fail -gt 0) {
  Write-Host "node-suite: FAIL $pass/$total floor tests pass, $fail regressed, ${secs}s"
  exit 1
}
Write-Host "node-suite: PASS $pass/$total floor tests pass, ${secs}s"
exit 0
