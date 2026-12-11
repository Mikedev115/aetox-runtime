# How much of Node's builtin surface does this runtime have, per module?
#
#   pwsh verify/node-surface.ps1                  # table + fail if a name went missing
#   pwsh verify/node-surface.ps1 -WriteBaseline   # record today's answer as the floor
#
# The floor is not Node's list: it is the list this runtime already answers, so
# a module losing a name is caught on the run that loses it, without the whole
# gap needing to be closed first. The gap itself is printed, not failed on —
# that is what the tickets are for.
param(
  [string]$Rtd = "",
  [switch]$WriteBaseline
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$fixture = Join-Path $root 'fixtures\vite\surface.mjs'
$confDir = Join-Path $root 'docs\conformance'
$baseline = Join-Path $confDir 'node-surface.json'

function Read-Surface([object[]]$lines) {
  $map = @{}
  foreach ($raw in $lines) {
    $s = ([string]$raw).Trim()
    if (-not $s.StartsWith('{')) { continue }
    $o = $s | ConvertFrom-Json
    if ($o.PSObject.Properties.Name -contains 'ev') {
      if ($o.ev -ne 'out') { continue }
      $o = $o.text | ConvertFrom-Json
    }
    if (-not ($o.PSObject.Properties.Name -contains 'module')) { continue }
    $map[$o.module] = $o
  }
  return $map
}

Write-Host "== node $(node --version)"
$nodeOut = & node $fixture 2>&1
$nodeMap = Read-Surface $nodeOut

Write-Host "== rtd"
$rtdOut = & $Rtd run --json --allow-fs=D:\Aetox --allow-env=* $fixture 2>&1
$rtdMap = Read-Surface $rtdOut

$rows = @()
$floor = @{}
$wentMissing = @()
$prevFloor = $null
if (Test-Path $baseline) { $prevFloor = Get-Content $baseline -Raw | ConvertFrom-Json }

foreach ($name in ($nodeMap.Keys | Sort-Object)) {
  $n = $nodeMap[$name]
  $r = $rtdMap[$name]
  if (-not $r) {
    $rows += [pscustomobject]@{ Module = $name; Have = 0; Node = $n.count; Gap = $n.count; Missing = "(not answered)" }
    continue
  }
  if ($r.PSObject.Properties.Name -contains 'throws') {
    $rows += [pscustomobject]@{ Module = $name; Have = 0; Node = $n.count; Gap = $n.count; Missing = "throws: " + $r.throws }
    $floor[$name] = @()
    continue
  }
  $have = @($r.keys)
  $missing = @($n.keys | Where-Object { $have -notcontains $_ })
  $rows += [pscustomobject]@{ Module = $name; Have = $have.Count; Node = $n.count; Gap = $missing.Count; Missing = ($missing -join ', ') }
  $floor[$name] = $have

  if ($prevFloor -and ($prevFloor.PSObject.Properties.Name -contains $name)) {
    $before = @($prevFloor.$name)
    $lost = @($before | Where-Object { $have -notcontains $_ })
    if ($lost.Count) { $wentMissing += "$name lost: $($lost -join ', ')" }
  }
}

$rows | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
# Matched is a Node name this runtime answers; `Have` alone is not that, because
# a module may export names Node does not (http2 Have 18 vs Node 11). So the
# score is Σ(Node − Gap) over modules, and the surplus over each module's Node
# count is reported separately as `extra`.
$totalNode = ($rows | Measure-Object -Property Node -Sum).Sum
$totalMissing = ($rows | Measure-Object -Property Gap -Sum).Sum
$totalExtra = 0
foreach ($row in $rows) {
  $extra = $row.Have - ($row.Node - $row.Gap)
  if ($extra -gt 0) { $totalExtra += $extra }
}
$totalMatched = $totalNode - $totalMissing
Write-Host ("surface: {0}/{1} names across {2} modules, {3} missing, {4} extra" -f $totalMatched, $totalNode, $rows.Count, $totalMissing, $totalExtra)

New-Item -ItemType Directory -Force $confDir | Out-Null
if ($WriteBaseline) {
  $floor | ConvertTo-Json -Depth 4 | Set-Content $baseline -Encoding utf8
  Write-Host "baseline written: $baseline"
}
if ($wentMissing.Count) {
  $wentMissing | ForEach-Object { Write-Host "REGRESSION $_" }
  exit 1
}
exit 0
