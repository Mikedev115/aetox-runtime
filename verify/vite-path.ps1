# Does this runtime's `path` answer what Node's answers, on the platform it is
# running on? The fixture prints one line per expression and both runtimes run
# the same file; the first line that differs is a path Vite would build
# differently, so the check compares the two files whole.
#
#   pwsh verify/vite-path.ps1          # node 22 vs bin\aetox-rt.exe
#
# Exit 0 = identical, 1 = a difference (printed), 2 = could not run.
param(
  [string]$Rtd = "",
  [string]$Node = "node"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$fixture = Join-Path $root 'fixtures\vite\path-cases.mjs'

function Get-Stdout([string]$exe, [string[]]$arguments) {
  $lines = & $exe @arguments 2>&1
  # The runtime prints one JSON event per line; `node` prints the text itself.
  # Parsed by field, not by prefix: the event line starts `{"v":0,"ev":"out"…}`,
  # and a prefix test against `{"ev":"out"` silently stopped matching the day the
  # protocol grew its version field — the check then compared raw JSON against
  # node's text and reported every case as different.
  $out = foreach ($l in $lines) {
    $s = [string]$l
    if (-not $s.StartsWith('{')) {
      $s
      continue
    }
    $o = $null
    try { $o = $s | ConvertFrom-Json } catch { $s; continue }
    if ($null -eq $o -or -not ($o.PSObject.Properties.Name -contains 'ev')) {
      $s
      continue
    }
    if ($o.ev -eq 'out') { $o.text }
  }
  return $out
}

$nodeOut = Get-Stdout $Node @($fixture)
$rtOut = Get-Stdout $Rtd @('run', '--json', '--allow-fs=D:\Aetox', '--allow-env=*', '--timeout=30s', $fixture)

if ($nodeOut.Count -ne $rtOut.Count) {
  Write-Host "vite-path: line count differs (node $($nodeOut.Count), runtime $($rtOut.Count))"
}

$diff = Compare-Object $nodeOut $rtOut
if ($null -eq $diff) {
  Write-Host "vite-path: $($nodeOut.Count) path cases identical to node"
  exit 0
}
$diff | ForEach-Object {
  $side = if ($_.SideIndicator -eq '<=') { 'node   ' } else { 'runtime' }
  Write-Host "$side $($_.InputObject)"
}
exit 1
