# The speed benchmark: vitest and aetox-rt-tools on the same corpus, alternating,
# at the same number of workers, repeated, and reported as a median.
#
# Why equal workers: vitest's default is one fork per core but for the scheduler,
# so a comparison of our --workers=8 against 14 forks measures the flag, not the
# runtime (docs/specs/2026-12-14-proposal-parity-and-speed.md §2.2). Why
# alternating and repeated: this machine shares cores with whatever else is open,
# and a single window's wall moves tens of seconds with that (§1).
#
# Each round is one vitest window and one ours, sampled by bench/sampled.ps1 the
# same way, and compared file by file with bench/parity.mjs. The verdict lines at
# the end are what a claim may cite.
#
#   pwsh -File bench/pairs.ps1 -Corpus D:\Aetox\Aetox\desktop\frontend
param(
  [Parameter(Mandatory = $true)][string]$Corpus,
  [string]$Dir = 'src\test',
  [int]$Workers = 14,
  [int]$Rounds = 3,
  # The most files a round may differ from vitest on. -1 asks for no verdict on
  # parity: the six files open today are the baseline, so the gate is "no more
  # than the accepted count" and never a flat zero (that would call a known set
  # a regression every time).
  [int]$MaxDiffering = -1,
  [string]$Out = (Join-Path $PSScriptRoot '..\.aetox-rt\tmp\pairs'),
  [string]$Grant = $env:AETOX_TEST_GRANT,
  [string]$Tools = (Join-Path $PSScriptRoot '..\bin\aetox-rt-tools.exe')
)
$ErrorActionPreference = 'Continue'
. (Join-Path $PSScriptRoot 'sampled.ps1')
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$Tools = (Resolve-Path $Tools).Path
$parity = (Resolve-Path (Join-Path $PSScriptRoot 'parity.mjs')).Path

Set-Location $Corpus
$env:NODE_OPTIONS = ''
$rows = @()

for ($r = 1; $r -le $Rounds; $r++) {
  $vjson = Join-Path $Out "r$r-vitest.json"
  $ours = Join-Path $Out "r$r-ours.ndjson"
  Remove-Item $vjson, $ours -ErrorAction SilentlyContinue

  # vitest with the same worker count, and without our grant: the grant is ours.
  $env:AETOX_TEST_GRANT = ''
  $v = Invoke-Sampled 'node' @('node_modules\vitest\vitest.mjs', 'run', '--dir', ($Dir -replace '\\', '/'),
    "--maxWorkers=$Workers", '--reporter=json', "--outputFile=$vjson") $Corpus `
    (Join-Path $Out "r$r-vitest.log") (Join-Path $Out "r$r-vitest.err")

  $env:AETOX_TEST_GRANT = $Grant
  $o = Invoke-Sampled $Tools @('test', "--workers=$Workers", '--dom=auto', '--timeout=180s', '--json',
    '--include=*.test.ts', $Dir) $Corpus $ours (Join-Path $Out "r$r-ours.err")

  $p = & node $parity "--ours=$ours" "--vitest=$vjson" 2>&1 | Out-String
  $differing = if ($p -match 'differing=(\d+)') { [int]$Matches[1] } else { -1 }
  $greenRed = if ($p -match 'vitest-green-we-red\s+(\d+)') { [int]$Matches[1] } else { -1 }
  $p | Set-Content (Join-Path $Out "r$r-parity.txt")

  $rows += [pscustomobject]@{
    Round = $r; Vitest = $v.Wall; Ours = $o.Wall; Ratio = [math]::Round($o.Wall / $v.Wall, 2)
    VitestPeak = $v.Peak; OursPeak = $o.Peak; Differing = $differing; GreenRed = $greenRed
    VitestExit = $v.Exit; OursExit = $o.Exit
  }
  $rows[-1] | Format-Table -AutoSize | Out-String | Write-Host
}

function Get-Median([double[]]$xs) {
  $s = @($xs | Sort-Object)
  if ($s.Count % 2) { $s[($s.Count - 1) / 2] } else { ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2 }
}
$vw = Get-Median @($rows | ForEach-Object { $_.Vitest })
$ow = Get-Median @($rows | ForEach-Object { $_.Ours })
$vp = Get-Median @($rows | ForEach-Object { $_.VitestPeak })
$op = Get-Median @($rows | ForEach-Object { $_.OursPeak })

$rows | Format-Table -AutoSize | Out-String | Write-Host
Write-Host ("speed   workers={0} rounds={1} vitest median={2} s  ours median={3} s  ours/vitest={4}" -f
  $Workers, $Rounds, $vw, $ow, [math]::Round($ow / $vw, 2))
Write-Host ("ram     vitest tree median={0} MB  ours tree median={1} MB  ours<=vitest={2}" -f
  $vp, $op, ($op -le $vp))
Write-Host ("parity  differing per round: {0}  green->red per round: {1}" -f
  (($rows | ForEach-Object { $_.Differing }) -join ','), (($rows | ForEach-Object { $_.GreenRed }) -join ','))
if (@($rows | Where-Object { $_.Differing -lt 0 }).Count -gt 0) {
  Write-Host 'VERDICT not comparable: a round produced no parity result'
  exit 2
}
if ($MaxDiffering -ge 0 -and @($rows | Where-Object { $_.Differing -gt $MaxDiffering }).Count -gt 0) {
  Write-Host "VERDICT a round differs on more files than the baseline allows ($MaxDiffering)"
  exit 2
}
if ($ow -le $vw) { Write-Host 'VERDICT ours is not slower at equal workers'; exit 0 }
Write-Host 'VERDICT ours is slower at equal workers'
exit 1
