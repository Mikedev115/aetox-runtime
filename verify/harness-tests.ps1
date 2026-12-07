# Runs the harness's own vitest suite through aetox-rt, a chunk at a time.
#
# The whole suite in one process is a 16-minute run that cannot be resumed and
# leaves nothing on disk if the parent shell goes away; a chunk writes its own
# file the moment it ends, so a crash costs one chunk, not the run.
#
#   pwsh -File verify/harness-tests.ps1                       # every *.test.ts
#   pwsh -File verify/harness-tests.ps1 -Chunk 60
#
# Each test line lands in $Out/chunk-NN.jsonl and the tally in $Out/summary.txt.
param(
  [string]$Frontend = 'D:\Aetox\aetox\desktop\frontend',
  [string]$Rtd = 'D:\Aetox\aetox-runtime\bin\aetox-rt.exe',
  [int]$Chunk = 40,
  [string]$Out = 'D:\Aetox\aetox-runtime\.aetox-rt\tmp\harness-tests',
  [int]$TimeoutSec = 15,
  [string]$Dom = 'never'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
Get-ChildItem -Path $Out -Filter 'chunk-*.jsonl' | Remove-Item -Force

$files = Get-ChildItem -Path (Join-Path $Frontend 'src') -Recurse -File -Filter '*.test.ts' | Sort-Object FullName
if ($files.Count -eq 0) { throw "no *.test.ts under $Frontend\src" }

$rows = New-Object System.Collections.Generic.List[object]
$n = 0
for ($start = 0; $start -lt $files.Count; $start += $Chunk) {
  $n++
  $end = [Math]::Min($start + $Chunk - 1, $files.Count - 1)
  $slice = $files[$start..$end]
  $log = Join-Path $Out ('chunk-{0:d2}.jsonl' -f $n)
  $paths = @($slice | ForEach-Object { $_.FullName })

  Push-Location $Frontend
  try {
    & $Rtd test --dom=$Dom --timeout="$($TimeoutSec)s" @paths *> $log
  } finally {
    Pop-Location
  }

  $lines = @(Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -match '"ev":"test"' })
  foreach ($l in $lines) {
    $o = $l | ConvertFrom-Json
    $rows.Add([pscustomobject]@{ file = $o.file; ok = $o.ok; code = $o.code; message = $o.message })
  }
  $ok = @($lines | Where-Object { $_ -match '"ok":true' }).Count
  Write-Output ("chunk {0:d2}: {1}/{2} pass" -f $n, $ok, $lines.Count)
}

# A file is a DOM file when it asks for the testing library, and a failure is a
# DOM failure when it names a global the browser owns — two different
# measurements, so neither is inferred from the other.
$domFiles = @{}
foreach ($f in $files) {
  $domFiles[$f.FullName] = [bool](Select-String -Path $f.FullName -Pattern '@testing-library/svelte' -Quiet)
}
$domPattern = 'document is not defined|window is not defined|localStorage is not defined|matchMedia|ResizeObserver|IntersectionObserver|navigator is not defined|HTMLElement is not defined'

$pass = @($rows | Where-Object ok)
$fail = @($rows | Where-Object { -not $_.ok })
$domFail = @($fail | Where-Object { $domFiles[$_.file] -or $_.message -match $domPattern })
$other = @($fail | Where-Object { -not ($domFiles[$_.file] -or $_.message -match $domPattern) })
$domTotal = @($files | Where-Object { $domFiles[$_.FullName] }).Count

$s = @()
$s += "harness suite through aetox-rt — $(Get-Date -Format o)"
$s += "frontend: $Frontend"
$s += "runtime:  $(& $Rtd version)"
$s += "files: $($files.Count)  run: $($rows.Count)  pass: $($pass.Count)  fail: $($fail.Count)"
$s += "dom files (import @testing-library/svelte): $domTotal"
$s += "failures — dom: $($domFail.Count)  other: $($other.Count)"
$s += ''
$s += 'top failure messages:'
$other |
  Group-Object message |
  Sort-Object Count -Descending |
  Select-Object -First 20 |
  ForEach-Object { $s += ('  {0,3}x {1}' -f $_.Count, ($_.Name -replace '\s+', ' ')) }
$text = $s -join "`r`n"
$text | Set-Content (Join-Path $Out 'summary.txt')
Write-Output ''
Write-Output $text
