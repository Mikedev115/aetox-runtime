# The Node test-suite floor: every test aetox has ever passed must keep passing.
#
#   pwsh -File verify\node-suite.ps1                     # the whole floor
#   pwsh -File verify\node-suite.ps1 --only="test-fs-*"  # one module's slice
#   pwsh -File verify\node-suite.ps1 -Runtime node       # the same set on node
#
# `verify\node-suite-floor.json` is the aetox passing set at the time it was
# recorded (docs/reports/2026-12-10-node-suite.md). A test leaves the floor only
# by adding its name to the file's "removals" map with a reason string, and that
# edit is reviewed — the gate itself never edits the floor.
#
# Exit code 0 when every floor test passes, 1 when any fails or any floor test
# was not run at all.
param(
  [string]$Only = '',
  [string]$Runtime = 'aetox',
  [string]$Suite = '',
  [string]$Floor = '',
  [int]$Concurrency = 0,
  [int]$TimeoutSeconds = 60,
  [switch]$Rebuild
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

if (-not $Suite) { $Suite = Join-Path $repo '.aetox-rt\node-src' }
if (-not $Floor) { $Floor = Join-Path $PSScriptRoot 'node-suite-floor.json' }

if (-not (Test-Path $Suite)) {
  Write-Host "FAIL  the Node checkout is missing: $Suite"
  Write-Host "      git clone --depth 1 --branch v22.23.2 --filter=blob:none --sparse https://github.com/nodejs/node .aetox-rt/node-src"
  Write-Host "      git -C .aetox-rt/node-src sparse-checkout set test/common test/parallel test/fixtures"
  exit 1
}
if (-not (Test-Path $Floor)) {
  Write-Host "FAIL  no floor file: $Floor"
  exit 1
}

# Build the runner on first use, or when -Rebuild is asked for.
$bin = Join-Path $repo '.aetox-rt\bin\aetox-nodesuite.exe'
$needBuild = $Rebuild -or -not (Test-Path $bin)
if (-not $needBuild) {
  $built = (Get-Item $bin).LastWriteTimeUtc
  $newer = Get-ChildItem -Path (Join-Path $repo 'internal\nodesuite'), (Join-Path $repo 'cmd\aetox-nodesuite') -Recurse -File -Filter '*.go' |
    Where-Object { $_.LastWriteTimeUtc -gt $built }
  $needBuild = [bool]$newer
}
if ($needBuild) {
  Write-Host "build aetox-nodesuite"
  & go build -o $bin ./cmd/aetox-nodesuite
  if ($LASTEXITCODE -ne 0) { Write-Host "FAIL  go build exited $LASTEXITCODE"; exit 1 }
}

$out = Join-Path $repo ".aetox-rt\node-suite\gate-$Runtime"
$cliArgs = @('run', "--runtime=$Runtime", "--suite=$Suite", "--out=$out",
  "--tests-from=$Floor", "--timeout=${TimeoutSeconds}s")
if ($Only) { $cliArgs += "--only=$Only" }
if ($Concurrency -gt 0) { $cliArgs += "--concurrency=$Concurrency" }

Write-Host "node-suite floor: $Runtime over $([System.IO.Path]::GetFileName($Floor))"
& $bin @cliArgs
$runExit = $LASTEXITCODE

$jsonl = Join-Path $out "$Runtime.jsonl"
if (-not (Test-Path $jsonl)) {
  Write-Host "FAIL  the run wrote no $jsonl (exit $runExit)"
  exit 1
}

$rows = Get-Content $jsonl | ForEach-Object { $_ | ConvertFrom-Json }
$floorDoc = Get-Content $Floor -Raw | ConvertFrom-Json
$floorNames = @($floorDoc.floor)
if ($Only) { $floorNames = @($floorNames | Where-Object { $_ -like $Only }) }

$byName = @{}
foreach ($r in $rows) { $byName[$r.test] = $r }

$failed = @()
$missing = @()
foreach ($name in $floorNames) {
  if (-not $byName.ContainsKey($name)) { $missing += $name; continue }
  $r = $byName[$name]
  if ($r.status -ne 'pass') { $failed += $r }
}

foreach ($r in $failed) {
  $detail = if ($r.detail) { $r.detail } else { $r.stderr }
  Write-Host ("FAIL  {0}  exit={1} {2}" -f $r.test, $r.exit, $detail)
}
foreach ($name in $missing) {
  Write-Host "FAIL  $name  was in the floor but the run did not produce a row for it"
}

$total = $floorNames.Count
Write-Host ""
Write-Host ("floor {0}/{1} pass on {2} ({3} failed, {4} missing)" -f ($total - $failed.Count - $missing.Count), $total, $Runtime, $failed.Count, $missing.Count)
if ($failed.Count -gt 0 -or $missing.Count -gt 0) {
  Write-Host "node-suite floor: FAIL"
  exit 1
}
Write-Host "node-suite floor: PASS"
exit 0
