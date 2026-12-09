#Requires -Version 7
<#
.SYNOPSIS
  Proves every key of a builtin's module object is importable by name.

.DESCRIPTION
  fixtures/cli/esm/builtin-exports.mjs imports, by name, the exports a builtin
  used to answer only through `require` — one per module — and prints one line
  each. The lines must be identical on this runtime and on Node: a name Node
  does not export would fail there, and a name this runtime does not export
  would fail here, so the comparison is the proof in both directions.

  Node is optional: without it the fixture still runs here and every line is
  checked for a value, and the case says the comparison was skipped.

  One PASS or FAIL line per case; any FAIL exits 1.

.EXAMPLE
  pwsh -File fixtures/cli/verify/esm-builtin-exports.ps1
#>
[CmdletBinding()]
param(
    [string]$HostExe = ''
)

$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $HostExe) { $HostExe = Join-Path $root '.aetox-rt\d-dev\aetox-rt.exe' }
if (-not (Test-Path -LiteralPath $HostExe)) {
    Write-Host "FAIL setup: $HostExe is not there — build it first"
    exit 2
}
$fixture = 'fixtures\cli\esm\builtin-exports.mjs'

$work = Join-Path ([IO.Path]::GetTempPath()) ('aetox-esm-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

try {
    Push-Location $root
    try {
        $raw = & $HostExe run --json $fixture 2>$null
        $code = $LASTEXITCODE
    }
    finally { Pop-Location }
    $lines = @()
    foreach ($l in $raw) {
        if (-not $l) { continue }
        try { $v = $l | ConvertFrom-Json } catch { continue }
        if ($v.ev -eq 'out') { $lines += $v.text }
    }

    if ($code -ne 0) {
        Write-Host "FAIL esm-builtin-exports  host exit=$code"
        exit 1
    }
    $none = @($lines | Where-Object { $_ -match ' undefined$' })
    if ($lines.Count -eq 0 -or $none.Count -gt 0) {
        Write-Host "FAIL esm-builtin-exports  lines=$($lines.Count) undefined=$($none -join ', ')"
        exit 1
    }

    $node = Get-Command node -ErrorAction SilentlyContinue
    if (-not $node) {
        Write-Host "PASS esm-builtin-exports  $($lines.Count) named imports, no undefined (Node not installed: comparison skipped)"
        exit 0
    }
    $nodeOut = Join-Path $work 'node.txt'
    Push-Location $root
    try { & $node.Source $fixture > $nodeOut 2>&1 } finally { Pop-Location }
    $want = @(Get-Content -LiteralPath $nodeOut)
    $diff = @(Compare-Object -ReferenceObject $want -DifferenceObject $lines)
    if ($diff.Count -gt 0) {
        Write-Host "FAIL esm-builtin-exports  $($diff.Count) lines differ"
        $diff | Select-Object -First 12 | ForEach-Object { Write-Host ("  {0} {1}" -f $_.SideIndicator, $_.InputObject) }
        exit 1
    }
    Write-Host "PASS esm-builtin-exports  $($lines.Count) named imports, identical to Node on $(node --version)"
    exit 0
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
