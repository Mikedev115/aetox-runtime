# The same two test files under `node --test` and under this runtime.
#
#   pwsh -File D:\Aetox\aetox-runtime\verify\nodetest.ps1
#
# Each file is run twice and the two runs are compared on the three numbers a
# test runner exists to produce: how many tests passed, how many failed, and
# what the process exited with. `fixtures/nodetest/basic.test.mjs` is the
# surface itself — describe/it/test, the hooks, t.plan, t.diagnostic, skip,
# todo and mock — and it must pass on both. `fail.test.mjs` has one test that
# fails on purpose, so the failing side is checked too. Exit code 1 if a row
# differs.
param(
  [string]$Runtime = ''
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$rt = if ($Runtime) { $Runtime } else { Join-Path $repo 'bin\aetox-rt.exe' }
if (-not (Test-Path $rt)) { throw "no $rt - run verify\build-windows.ps1 first" }

# The report is UTF-8, and so is what a native program writes to a pipe.
$prev = [Console]::OutputEncoding
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
try {
  Write-Host "node $(& node --version)  runtime $rt"

  # node --test's TAP summary and this runtime's spec summary say the same two
  # things in different words; these are the two readings of them.
  function Get-Counts([string[]]$lines, [string]$passPattern, [string]$failPattern) {
    $text = $lines -join "`n"
    $pass = [regex]::Match($text, $passPattern)
    $fail = [regex]::Match($text, $failPattern)
    return [pscustomobject]@{
      Pass = if ($pass.Success) { [int]$pass.Groups[1].Value } else { -1 }
      Fail = if ($fail.Success) { [int]$fail.Groups[1].Value } else { -1 }
    }
  }

  $rows = @()
  $bad = 0
  foreach ($name in @('basic.test.mjs', 'fail.test.mjs')) {
    $file = Join-Path $repo "fixtures\nodetest\$name"

    $nodeOut = @(& node --test $file 2>&1)
    $nodeCode = $LASTEXITCODE
    $nodeCounts = Get-Counts $nodeOut '#\s*pass\s+(\d+)' '#\s*fail\s+(\d+)'

    $rtOut = @(& $rt run --json --allow-fs=. $file 2>&1)
    $rtCode = $LASTEXITCODE
    $rtCounts = Get-Counts $rtOut 'pass\s+(\d+)' 'fail\s+(\d+)'

    $same =
      $nodeCounts.Pass -eq $rtCounts.Pass -and
      $nodeCounts.Fail -eq $rtCounts.Fail -and
      $nodeCode -eq $rtCode
    if (-not $same) { $bad++ }

    $rows += [pscustomobject]@{
      file = $name
      'node pass' = $nodeCounts.Pass
      'node fail' = $nodeCounts.Fail
      'node exit' = $nodeCode
      'aetox pass' = $rtCounts.Pass
      'aetox fail' = $rtCounts.Fail
      'aetox exit' = $rtCode
      same = if ($same) { 'yes' } else { 'NO' }
    }

    Write-Host ""
    Write-Host "---- $name : node --test"
    $nodeOut | ForEach-Object { Write-Host "  $_" }
    Write-Host "---- $name : $rt run --allow-fs=."
    $rtOut | ForEach-Object { Write-Host "  $_" }
  }

  Write-Host ""
  $rows | Format-Table -AutoSize | Out-String | Write-Host
  if ($bad -gt 0) {
    Write-Host "$bad file(s) differ"
    exit 1
  }
  Write-Host "all $($rows.Count) files agree"
  exit 0
} finally {
  [Console]::OutputEncoding = $prev
}
