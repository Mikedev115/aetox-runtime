# Runs every fixture under fixtures/nodecompat/surface/ on node and on
# aetox-rt, and compares the two outputs line for line.
#
#   pwsh verify/node-surface-fixtures.ps1
#   pwsh verify/node-surface-fixtures.ps1 -Rtd bin\aetox-rt.exe
#
# Each fixture prints one fact per line and nothing that could differ between
# two runs (no paths, no pids, no clocks), so "the same lines" is the whole
# assertion: a module that answers a different value, or one that is missing,
# shows up as the diff it is.
param(
  [string]$Rtd = "",
  [switch]$Verbose_ = $false
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$dir = Join-Path $root 'fixtures\nodecompat\surface'

# The runtime prints its job as JSON events; a fixture's `console.log` arrives
# as an `out` event whose `text` is the line Node would have printed. Anything
# that is not one of those events is passed through as it came.
function Get-Lines([object[]]$raw) {
  $out = @()
  foreach ($line in $raw) {
    $s = [string]$line
    if ($s.StartsWith('{')) {
      try {
        $o = $s | ConvertFrom-Json
        if (($o.PSObject.Properties.Name -contains 'ev')) {
          if ($o.ev -ne 'out') { continue }
          $out += [string]$o.text
          continue
        }
      } catch { }
    }
    $out += $s
  }
  return $out
}

$files = Get-ChildItem (Join-Path $dir '*.mjs') | Sort-Object Name
if (-not $files.Count) { throw "no fixtures in $dir" }

$failed = @()
foreach ($f in $files) {
  # stdout only: Node prints a DeprecationWarning to stderr for every `util.is*`
  # the fixtures touch, and that warning is a fact about Node's run, not about
  # the line the fixture printed. Both sides are read the same way.
  $nodeOut = & node $f.FullName 2>$null
  $nodeLines = Get-Lines $nodeOut
  $rtdOut = & $Rtd run --json --allow-fs=D:\Aetox --allow-env=* $f.FullName 2>$null
  $rtdLines = Get-Lines $rtdOut

  $nodeText = ($nodeLines -join "`n")
  $rtdText = ($rtdLines -join "`n")
  if ($nodeText -ceq $rtdText) {
    Write-Host ("ok   {0} ({1} lines)" -f $f.Name, $nodeLines.Count)
    continue
  }
  $failed += $f.Name
  Write-Host ("DIFF {0}: node {1} lines, rtd {2} lines" -f $f.Name, $nodeLines.Count, $rtdLines.Count)
  $max = [Math]::Max($nodeLines.Count, $rtdLines.Count)
  for ($i = 0; $i -lt $max; $i++) {
    $a = if ($i -lt $nodeLines.Count) { $nodeLines[$i] } else { '<none>' }
    $b = if ($i -lt $rtdLines.Count) { $rtdLines[$i] } else { '<none>' }
    if ($a -cne $b) {
      Write-Host ("  line {0}" -f ($i + 1))
      Write-Host ("    node: {0}" -f $a)
      Write-Host ("    rtd : {0}" -f $b)
      if (-not $Verbose_) { break }
    }
  }
}

if ($failed.Count) {
  Write-Host ("surface fixtures: {0}/{1} identical, failing: {2}" -f ($files.Count - $failed.Count), $files.Count, ($failed -join ', '))
  exit 1
}
Write-Host ("surface fixtures: {0}/{0} identical" -f $files.Count)
exit 0
