# Runs one fixture under node and under bin/aetox-rt.exe and prints both, so a
# reader can see the two outputs side by side. `aetox-rt run` prints one JSON
# object per line; the program's own stdout is the `text` of an `ev:"out"` line.
#
#   pwsh -File fixtures\worker_threads\compare.ps1 -Fixture fixtures\worker_threads\basic.mjs
param(
  [Parameter(Mandatory = $true)][string]$Fixture,
  [int]$TimeoutSec = 60,
  [string]$Root = (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
)

$ErrorActionPreference = 'Stop'
$nodeOut = Join-Path $env:TEMP 'cmp-node.out'
$nodeErr = Join-Path $env:TEMP 'cmp-node.err'
$rtOut = Join-Path $env:TEMP 'cmp-aetox.out'
$rtErr = Join-Path $env:TEMP 'cmp-aetox.err'

# `$Args` is an automatic variable in PowerShell; the argument list needs a
# name of its own or every call arrives empty.
function Invoke-Timed([string]$Exe, [string[]]$ArgList, [string]$Out, [string]$Err) {
  $p = Start-Process -FilePath $Exe -ArgumentList $ArgList -WorkingDirectory $Root `
    -RedirectStandardOutput $Out -RedirectStandardError $Err -PassThru -NoNewWindow
  if (-not $p.WaitForExit($TimeoutSec * 1000)) {
    $p.Kill()
    return 'TIMEOUT'
  }
  return $p.ExitCode
}

$c1 = Invoke-Timed 'node' @($Fixture) $nodeOut $nodeErr
$c2 = Invoke-Timed (Join-Path $Root 'bin\aetox-rt.exe') @('run', '--json', $Fixture) $rtOut $rtErr

$nodeLines = @(Get-Content $nodeOut -ErrorAction SilentlyContinue)
$all = @(Get-Content $rtOut -ErrorAction SilentlyContinue)
$rtLines = @($all | ForEach-Object {
    try { $j = $_ | ConvertFrom-Json } catch { return }
    if ($j.ev -eq 'out') { $j.text }
  })
$events = @($all | ForEach-Object {
    try { $j = $_ | ConvertFrom-Json } catch { return }
    if ($j.ev -ne 'out' -and $j.ev -ne 'job.start') { $_ }
  })

"node exit $c1 / aetox exit $c2"
"--- node ($($nodeLines.Count) lines)"
$nodeLines
"--- aetox ($($rtLines.Count) lines)"
$rtLines
if ($events.Count) {
  "--- aetox job events"
  $events
}
$rtErrText = @(Get-Content $rtErr -ErrorAction SilentlyContinue)
if ($rtErrText.Count) {
  "--- aetox stderr"
  $rtErrText
}

$same = ($c1 -eq $c2) -and ($nodeLines.Count -eq $rtLines.Count)
for ($i = 0; $i -lt [Math]::Min($nodeLines.Count, $rtLines.Count); $i++) {
  if ($nodeLines[$i] -ne $rtLines[$i]) { $same = $false }
}
if ($same) { 'IDENTICAL' } else { 'DIFFERENT' }
