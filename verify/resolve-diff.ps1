# What Node answers and what this runtime answers, for every package the
# harness frontend has installed.
#
#   pwsh -File D:\Aetox\aetox-runtime\verify\resolve-diff.ps1
#
# Node's column is `require.resolve` and `import.meta.resolve`, run with the
# frontend as the working directory (`fixtures/nodecompat/resolve-expected.mjs`).
# This runtime's column is `aetox-rt --resolve --cjs` (the require algorithm)
# and `aetox-rt --resolve` (the import algorithm), each resolved as if a file in
# that same directory imported the name.
#
# A row differs when the two answers name different files, when Node resolves
# and this runtime refuses, or when this runtime resolves and Node refuses. The
# first two are regressions; the third is this runtime being a superset and has
# to be justified by name. Exit code 1 if any row differs.
param(
  [string]$Frontend = 'D:\Aetox\Aetox\desktop\frontend',
  # The binary to ask. The default is what `verify/build-windows.ps1` installs;
  # a cargo build can be pointed at instead to try a resolver change before
  # the snapshot build runs.
  [string]$Runtime = ''
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$rt = if ($Runtime) { $Runtime } else { Join-Path $repo 'bin\aetox-rt.exe' }
if (-not (Test-Path $rt)) { throw "no $rt - run verify\build-windows.ps1 first" }
$expectedScript = Get-Content (Join-Path $repo 'fixtures\nodecompat\resolve-expected.mjs') -Raw

Write-Host "node $(& node --version)  runtime $rt"
Write-Host "frontend $Frontend"

Push-Location $Frontend
try {
  $expectedLines = & node --input-type=module -e $expectedScript
} finally {
  Pop-Location
}
$expected = @($expectedLines | ForEach-Object { $_ | ConvertFrom-Json })
$names = @($expected | ForEach-Object { $_.name })
Write-Host "packages $($names.Count)"

# `aetox-rt --resolve` prints `specifier<TAB>answer`, where the answer is a path,
# `builtin:<name>`, or `!<why not>`.
function Get-RuntimeAnswers([string[]]$mode) {
  $map = @{}
  $out = & $rt @mode @names 2>&1
  foreach ($line in $out) {
    $s = [string]$line
    # `[char]9`, not a quoted tab: a tab-shaped string argument to IndexOf
    # answers 0 here instead of its position, which silently made every row
    # look unanswered.
    $tab = $s.IndexOf([char]9)
    if ($tab -lt 0) { continue }
    $map[$s.Substring(0, $tab)] = $s.Substring($tab + 1)
  }
  $map
}

# The runtime resolves from the directory it runs in, so it is asked from the
# same one Node was.
Push-Location $Frontend
try {
  $cjs = Get-RuntimeAnswers @('--resolve', '--cjs')
  $esm = Get-RuntimeAnswers @('--resolve')
} finally {
  Pop-Location
}

Write-Host "runtime answers: cjs $($cjs.Count), esm $($esm.Count)"

function Normalize-Path([string]$p) {
  if ([string]::IsNullOrEmpty($p)) { return '' }
  return ($p -replace '\\', '/')
}

# One column: Node's answer (a path or $null) against ours (a path or `!why`).
function Compare-Column($node, $ours, [string]$kind) {
  if ($null -eq $node) {
    if ([string]::IsNullOrEmpty($ours) -or $ours.StartsWith('!')) { return $null }
    return [pscustomobject]@{ Kind = "extra-$kind"; Node = '(refused)'; Runtime = $ours }
  }
  if ([string]::IsNullOrEmpty($ours) -or $ours.StartsWith('!')) {
    return [pscustomobject]@{ Kind = "missing-$kind"; Node = $node; Runtime = $ours }
  }
  if ((Normalize-Path $node) -ieq (Normalize-Path $ours)) { return $null }
  return [pscustomobject]@{ Kind = "differs-$kind"; Node = $node; Runtime = $ours }
}

$rows = New-Object System.Collections.Generic.List[object]
foreach ($e in $expected) {
  foreach ($pair in @(
      @{ Kind = 'cjs'; Node = $e.require; Ours = $cjs[$e.name] },
      @{ Kind = 'esm'; Node = $e.import; Ours = $esm[$e.name] })) {
    $d = Compare-Column $pair.Node $pair.Ours $pair.Kind
    if ($null -ne $d) {
      $rows.Add([pscustomobject]@{
          Package = $e.name
          Kind    = $d.Kind
          Node    = $d.Node
          Runtime = $d.Runtime
        })
    }
  }
}

$total = $names.Count * 2
if ($rows.Count -eq 0) {
  Write-Host "resolve: $total answers, all equal"
  exit 0
}

$rows | Format-Table -AutoSize -Wrap Package, Kind, Node, Runtime | Out-String -Width 400 | Write-Host
$byKind = $rows | Group-Object Kind | Sort-Object Name | ForEach-Object { "$($_.Count) $($_.Name)" }
Write-Host "resolve: $total answers, $($total - $rows.Count) equal, $($rows.Count) differ ($($byKind -join ', '))"
exit 1
