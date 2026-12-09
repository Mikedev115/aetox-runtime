# F4 of the report: does one session run one job at a time? Two calls that each
# run into a 500 ms timeout are sent together; if the session serialises them the
# pair costs one extra 500 ms over a single call. The fixture is jobs/spin.mjs.
#
#   pwsh -File verify/mcp-agent/concurrency.ps1
#
# Prints both wall times and the delta. A delta near 500 ms is "one job at a
# time"; a delta near 0 would be two jobs in flight in one session.
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$bin = Join-Path $root 'bin\aetox-rt.exe'
$node = (Get-Command node -ErrorAction SilentlyContinue).Source
$driver = Join-Path $root '.aetox-rt\ai-proj\.mcp-agent-run\session.mjs'
$dir = Join-Path $root '.aetox-rt\tmp\mcp-agent\concurrency'
if (-not $node) { 'FAIL concurrency: node is not on PATH'; exit 1 }
if (-not (Test-Path -LiteralPath $bin)) { 'FAIL concurrency: bin\aetox-rt.exe is missing'; exit 1 }
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $driver) | Out-Null
Copy-Item -Path (Join-Path $PSScriptRoot 'session.mjs') -Destination $driver -Force
Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item -Path (Join-Path $PSScriptRoot 'jobs\spin.mjs') -Destination (Join-Path $dir 'spin.mjs') -Force

function Config([int]$calls) {
  $cfg = @{
    mode = 'sessions'; bin = $bin; serverCwd = $dir; serverArgs = @('mcp', '--cwd', $dir)
    entry = 'spin.mjs'; n = 1; calls = $calls; callArgs = @{ timeout_ms = 500 }; holdMs = 0
    pidFile = (Join-Path $dir "pid-$calls.txt"); resultFile = (Join-Path $dir "res-$calls.json")
  }
  $path = Join-Path $dir "cfg-$calls.json"
  ($cfg | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $path -Encoding utf8
  return $path
}

foreach ($n in 1, 2) {
  # Twice each, so a cold page cache shows up as a difference between the two
  # readings of the same configuration and not as the concurrency effect.
  $c = Config $n
  foreach ($rep in 1, 2) {
    $t = Measure-Command { & $node $driver $c *> (Join-Path $dir "log-$n-$rep.txt") }
    "{0} call(s), rep {1}: {2} ms" -f $n, $rep, [math]::Round($t.TotalMilliseconds)
  }
}
$one = @(Get-ChildItem -LiteralPath $dir -Filter 'log-1-*.txt' | ForEach-Object { $_.Length })
'---'
'Read the two block times above: a two-call run that is ~500 ms slower than the'
'one-call run is one job at a time; equal times would mean two jobs in flight.'
