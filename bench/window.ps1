# One measurement window: vitest, then aetox-rt-tools, on the same corpus, with
# the whole process tree of each sampled the same way. It answers the two gates
# of docs/adr/0004-ram-gate-is-tree-peak-vs-vitest.md:
#
#   parity  bench/parity.mjs must say differing=0
#   ram     our tree peak must be <= vitest's tree peak in this same window
#
# A host's own peak (`peak_rss_mb` in our report) is printed but judges nothing:
# vitest's forks have no 512 MB or 800 MB ceiling, so a per-host number only
# ever compared our biggest file against a limit vitest is not held to.
#
# Exit 0 only when both gates pass. The last lines are the verdicts.
#
#   pwsh -File bench/window.ps1 -Corpus D:\Aetox\Aetox\desktop\frontend
param(
  [Parameter(Mandatory = $true)][string]$Corpus,
  [string]$Dir = 'src\test',
  [int]$Workers = 8,
  [string]$Out = (Join-Path $PSScriptRoot '..\.aetox-rt\tmp\window'),
  [string]$Grant = $env:AETOX_TEST_GRANT,
  [string]$Tools = (Join-Path $PSScriptRoot '..\bin\aetox-rt-tools.exe')
)
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$Tools = (Resolve-Path $Tools).Path
$parity = (Resolve-Path (Join-Path $PSScriptRoot 'parity.mjs')).Path
$vitestJson = Join-Path $Out 'vitest.json'
$oursOut = Join-Path $Out 'ours.ndjson'
$summary = Join-Path $Out 'summary.txt'
Remove-Item $vitestJson, $oursOut, $summary -ErrorAction SilentlyContinue

# Working set of a process and every descendant, in MB.
function Get-TreeMb([int]$root) {
  $all = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)
  $ids = New-Object 'System.Collections.Generic.HashSet[int]'
  [void]$ids.Add($root)
  do {
    $added = $false
    foreach ($p in $all) {
      $pp = [int]$p.ParentProcessId
      if ($pp -and $ids.Contains($pp) -and -not $ids.Contains([int]$p.ProcessId)) {
        [void]$ids.Add([int]$p.ProcessId)
        $added = $true
      }
    }
  } while ($added)
  $sum = 0L
  foreach ($p in $all) { if ($ids.Contains([int]$p.ProcessId)) { $sum += [int64]$p.WorkingSetSize } }
  [math]::Round($sum / 1MB, 1)
}

# Starts a process, samples its tree every 5 s, returns wall, exit and peak.
function Invoke-Sampled([string]$exe, [string[]]$argv, [string]$stdout, [string]$stderr) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $exe -WorkingDirectory $Corpus -PassThru -NoNewWindow `
    -ArgumentList $argv -RedirectStandardOutput $stdout -RedirectStandardError $stderr
  $peak = 0.0
  while (-not $p.HasExited) {
    Start-Sleep -Seconds 5
    $mb = Get-TreeMb $p.Id
    if ($mb -gt $peak) { $peak = $mb }
  }
  $sw.Stop()
  $p.WaitForExit()
  [pscustomobject]@{ Wall = [math]::Round($sw.Elapsed.TotalSeconds, 1); Exit = $p.ExitCode; Peak = $peak }
}

Set-Location $Corpus
$env:NODE_OPTIONS = ''

# vitest is pointed at the same directory: its default scan also picks up files
# outside the corpus (probe files under the project's .aetox-rt\tmp).
$env:AETOX_TEST_GRANT = ''
$v = Invoke-Sampled 'node' @('node_modules\vitest\vitest.mjs', 'run', '--dir', ($Dir -replace '\\', '/'),
  '--reporter=json', "--outputFile=$vitestJson") (Join-Path $Out 'vitest.log') (Join-Path $Out 'vitest.err')

$env:AETOX_TEST_GRANT = $Grant
$o = Invoke-Sampled $Tools @('test', "--workers=$Workers", '--dom=auto', '--json', '--include=*.test.ts', $Dir) `
  $oursOut (Join-Path $Out 'ours.err')
$rep = Get-Content $oursOut | Where-Object { $_ -match '"ev":"report"' } | Select-Object -Last 1 | ConvertFrom-Json

$parityTxt = Join-Path $Out 'parity.txt'
& node $parity "--ours=$oursOut" "--vitest=$vitestJson" *>&1 | Out-File -FilePath $parityTxt -Encoding utf8
$parityExit = $LASTEXITCODE
$dline = Get-Content $parityTxt | Select-String -Pattern '^differing=(\d+)' | Select-Object -Last 1
$differing = if ($dline) { [int]$dline.Matches[0].Groups[1].Value } else { -1 }

$ramOk = ($o.Peak -gt 0) -and ($v.Peak -gt 0) -and ($o.Peak -le $v.Peak)
$parityOk = ($differing -eq 0)
$lines = @(
  "corpus=$Corpus dir=$Dir workers=$Workers"
  "vitest wall_s=$($v.Wall) exit=$($v.Exit) tree_peak_mb=$($v.Peak)"
  "ours   wall_s=$($o.Wall) exit=$($o.Exit) tree_peak_mb=$($o.Peak) passed=$($rep.passed) failed=$($rep.failed) host_peak_rss_mb=$($rep.peak_rss_mb)"
  "parity $(if ($parityOk) { 'PASS' } else { 'FAIL' }) differing=$differing (exit $parityExit)"
  "ram    $(if ($ramOk) { 'PASS' } else { 'FAIL' }) ours_tree_mb=$($o.Peak) <= vitest_tree_mb=$($v.Peak)"
)
$lines | Tee-Object -FilePath $summary
if ($parityOk -and $ramOk) { exit 0 } else { exit 1 }
