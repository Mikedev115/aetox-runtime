#Requires -Version 7
<#
.SYNOPSIS
  Proves `--coverage` and `compile` against the real host.

.DESCRIPTION
  Two features, six cases:

    coverage-full     every line of a fixture runs and an imported module is
                      measured on its own: both must read lines-n/n functions-n/n
    coverage-branch   half a file runs: fewer covered lines and one uncovered
                      function, and the uncovered line is DA:0 in lcov.info
    test-coverage     `aetox-rt test --coverage` writes the same report for the
                      file it ran
    compile-value     a compiled program prints what `aetox-rt run` prints
    compile-throw     and ends with the same event, message and status
    compile-deleted   and still runs after the source files are deleted
    no-trailer        a plain host with no arguments still prints usage, exit 2

  The comparison drops the fields that are measured rather than computed
  (`ms`, `peak_heap_mb`) and the location a bundle reports, which points into
  the bundle rather than at the source. Everything a person reads is compared
  byte for byte.

  One PASS or FAIL line per case; any FAIL exits 1.

.EXAMPLE
  pwsh -File fixtures/cli/verify/cli-coverage-sea.ps1
  pwsh -File fixtures/cli/verify/cli-coverage-sea.ps1 -Cli .aetox-rt/cli-dev/aetox-rt-tools.exe -HostExe .aetox-rt/d-dev/aetox-rt.exe
#>
[CmdletBinding()]
param(
    [string]$Cli = '',
    [string]$HostExe = ''
)

$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $Cli) { $Cli = Join-Path $root '.aetox-rt\cli-dev\aetox-rt-tools.exe' }
if (-not $HostExe) { $HostExe = Join-Path $root '.aetox-rt\d-dev\aetox-rt.exe' }
foreach ($p in @($Cli, $HostExe)) {
    if (-not (Test-Path -LiteralPath $p)) {
        Write-Host "FAIL setup: $p is not there — build it first"
        exit 2
    }
}

# Every host the CLI spawns is the same one this script runs: a build tree has
# more than one aetox-rt.exe and only this one carries the new code.
$env:AETOX_RTD = $HostExe

$work = Join-Path ([IO.Path]::GetTempPath()) ('aetox-covsea-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

$script:failed = 0
$script:cases = 0

function Pass([string]$name, [string]$detail) {
    $script:cases++
    Write-Host "PASS $name  $detail"
}

function Fail([string]$name, [string]$detail) {
    $script:cases++
    $script:failed++
    Write-Host "FAIL $name  $detail"
}

# Run one command, keeping stdout lines and stderr text apart, and return the
# three things a case checks: the lines, the error text, the exit status.
#
# RedirectStandardOutput/Error through ProcessStartInfo rather than `2>` in the
# call operator: a bare `& exe 2> file` throws "StandardOutputEncoding is only
# supported when standard output is redirected" when this script is run from a
# console instead of a pipe, which is exactly how a person runs it.
function Invoke-Tool([string]$exe, [string[]]$argv, [string]$dir = '') {
    $psi = [System.Diagnostics.ProcessStartInfo]::new($exe)
    foreach ($a in $argv) { $psi.ArgumentList.Add([string]$a) }
    # Set-Location does not move the process's own working directory, and
    # ProcessStartInfo inherits that: name it, or a relative entry resolves
    # against wherever this script was typed from.
    $psi.WorkingDirectory = if ($dir) { $dir } else { $root }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    $out = $outTask.Result
    $lines = @()
    if ($out) { $lines = @($out -split "`r?`n" | Where-Object { $_ -ne '' }) }
    [pscustomobject]@{ Lines = $lines; Err = [string]$err; Code = $p.ExitCode }
}

# The fields a reader is meant to see, in one canonical line per event: the
# measured and the bundle-relative ones are left out (see the header).
function Normalize([string[]]$lines) {
    $out = @()
    foreach ($l in $lines) {
        if (-not $l) { continue }
        try { $v = $l | ConvertFrom-Json } catch { $out += "raw:$l"; continue }
        switch ($v.ev) {
            'out' { $out += "out:$($v.text)" }
            'err' { $out += "err:$($v.text)" }
            'job.result' { $out += "result:ok=$($v.ok)" }
            'job.error' { $out += "error:code=$($v.code):message=$($v.message)" }
            'job.killed' { $out += "killed:reason=$($v.reason)" }
            default { }
        }
    }
    return ($out -join "`n")
}

function Summary-For([string]$err, [string]$name) {
    foreach ($line in ($err -split "`r?`n")) {
        if ($line -match [regex]::Escape($name) + '\s+lines-(\d+)/(\d+)\s+functions-(\d+)/(\d+)') {
            return [pscustomobject]@{
                Raw = $line.Trim(); Lines = [int]$Matches[1]; LinesTotal = [int]$Matches[2]
                Funcs = [int]$Matches[3]; FuncsTotal = [int]$Matches[4]
            }
        }
    }
    return $null
}

try {
    # ---- coverage -------------------------------------------------------
    $cov = Join-Path $work 'cov-full'
    $r = Invoke-Tool $HostExe @('run', "--coverage=$cov", 'fixtures\cli\coverage\full.mjs')
    $s = Summary-For $r.Err 'full.mjs'
    $lcov = Join-Path $cov 'lcov.info'
    $ok = $r.Code -eq 0 -and $s -and $s.Lines -eq $s.LinesTotal -and $s.Funcs -eq $s.FuncsTotal -and (Test-Path -LiteralPath $lcov)
    if ($ok) {
        $body = Get-Content -LiteralPath $lcov -Raw
        $zero = @([regex]::Matches($body, 'DA:\d+,0\b')).Count
        $two = ($body -match 'SF:.*full\.mjs') -and ($body -match 'SF:.*lib\.mjs')
        # The line numbers have to be the ones a person reads in the file, blank
        # lines and all: `function shout` is line 7 and the console.log is 11.
        $where = ($body -match 'FN:7,shout') -and ($body -match 'DA:11,1')
        $ok = $zero -eq 0 -and $two -and $where
        if ($ok) { Pass 'coverage-full' "$($s.Raw)  (lcov: $zero uncovered lines, both files, FN:7 and DA:11)" }
        else { Fail 'coverage-full' "lcov: $zero uncovered lines, both files: $two, line numbers: $where" }
    }
    else {
        Fail 'coverage-full' "exit=$($r.Code) summary='$($s.Raw)' lcov=$(Test-Path -LiteralPath $lcov)"
    }

    $cov = Join-Path $work 'cov-branch'
    $r = Invoke-Tool $HostExe @('run', "--coverage=$cov", 'fixtures\cli\coverage\branch.mjs')
    $s = Summary-For $r.Err 'branch.mjs'
    $body = if (Test-Path -LiteralPath (Join-Path $cov 'lcov.info')) { Get-Content -LiteralPath (Join-Path $cov 'lcov.info') -Raw } else { '' }
    $half = $s -and $s.Lines -lt $s.LinesTotal -and $s.Funcs -lt $s.FuncsTotal
    if ($r.Code -eq 0 -and $half -and ($body -match 'DA:8,0') -and ($body -match 'FNDA:0,unused')) {
        Pass 'coverage-branch' "$($s.Raw)  (DA:8,0 and FNDA:0,unused present)"
    }
    else {
        Fail 'coverage-branch' "exit=$($r.Code) summary='$($s.Raw)' DA:8,0=$($body -match 'DA:8,0')"
    }

    $cov = Join-Path $work 'cov-test'
    $r = Invoke-Tool $Cli @('test', "--coverage=$cov", 'fixtures\cli\coverage\test-half.mjs')
    $s = Summary-For $r.Err 'test-half.mjs'
    if ($r.Code -eq 0 -and $s -and $s.Lines -lt $s.LinesTotal -and (Test-Path -LiteralPath (Join-Path $cov 'lcov.info'))) {
        Pass 'test-coverage' "$($s.Raw)"
    }
    else {
        Fail 'test-coverage' "exit=$($r.Code) summary='$($s.Raw)'"
    }

    # ---- compile --------------------------------------------------------
    $value = Join-Path $work 'value.exe'
    $r = Invoke-Tool $Cli @('compile', 'fixtures\cli\compile\value.mjs', '-o', $value)
    if ($r.Code -ne 0 -or -not (Test-Path -LiteralPath $value)) {
        Fail 'compile-value' "compile exit=$($r.Code) out=$($r.Err.Trim())"
    }
    else {
        $ran = Invoke-Tool $HostExe @('run', 'fixtures\cli\compile\value.mjs')
        $exe = Invoke-Tool $value @()
        $want = Normalize $ran.Lines
        $got = Normalize $exe.Lines
        if ($ran.Code -eq 0 -and $exe.Code -eq 0 -and $want -eq $got) {
            Pass 'compile-value' ($got -replace "`n", ' | ')
        }
        else {
            Fail 'compile-value' "exit run=$($ran.Code) exe=$($exe.Code); run=[$($want -replace "`n", ' | ')] exe=[$($got -replace "`n", ' | ')]"
        }
    }

    $boom = Join-Path $work 'boom.exe'
    $r = Invoke-Tool $Cli @('compile', 'fixtures\cli\compile\boom.mjs', '-o', $boom)
    if ($r.Code -ne 0 -or -not (Test-Path -LiteralPath $boom)) {
        Fail 'compile-throw' "compile exit=$($r.Code) out=$($r.Err.Trim())"
    }
    else {
        $ran = Invoke-Tool $HostExe @('run', 'fixtures\cli\compile\boom.mjs')
        $exe = Invoke-Tool $boom @()
        $want = Normalize $ran.Lines
        $got = Normalize $exe.Lines
        if ($ran.Code -eq 1 -and $exe.Code -eq 1 -and $want -eq $got) {
            Pass 'compile-throw' ($got -replace "`n", ' | ')
        }
        else {
            Fail 'compile-throw' "exit run=$($ran.Code) exe=$($exe.Code); run=[$($want -replace "`n", ' | ')] exe=[$($got -replace "`n", ' | ')]"
        }
    }

    # The whole point: the source is gone and the program still runs.
    $src = Join-Path $work 'src'
    New-Item -ItemType Directory -Path $src | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'fixtures\cli\compile\value.mjs') -Destination $src
    Copy-Item -LiteralPath (Join-Path $root 'fixtures\cli\compile\math.mjs') -Destination $src
    $gone = Join-Path $work 'gone.exe'
    $r = Invoke-Tool $Cli @('compile', 'src\value.mjs', '-o', $gone) $work
    if ($r.Code -ne 0 -or -not (Test-Path -LiteralPath $gone)) {
        Fail 'compile-deleted' "compile exit=$($r.Code) out=$($r.Err.Trim())"
    }
    else {
        $before = Invoke-Tool $gone @() $work
        Remove-Item -LiteralPath (Join-Path $src 'value.mjs'), (Join-Path $src 'math.mjs') -Force
        $after = Invoke-Tool $gone @() $work
        $gone1 = -not (Test-Path -LiteralPath (Join-Path $src 'value.mjs'))
        if ($gone1 -and $before.Code -eq 0 -and $after.Code -eq 0 -and (Normalize $before.Lines) -eq (Normalize $after.Lines) -and (Normalize $after.Lines) -ne '') {
            Pass 'compile-deleted' ((Normalize $after.Lines) -replace "`n", ' | ')
        }
        else {
            Fail 'compile-deleted' "source gone=$gone1; before=$($before.Code) after=$($after.Code); out=[$((Normalize $after.Lines) -replace "`n", ' | ')]"
        }
    }

    $r = Invoke-Tool $HostExe @()
    if ($r.Code -eq 2 -and $r.Err -match 'run\|test\|build') {
        Pass 'no-trailer' 'usage, exit 2'
    }
    else {
        Fail 'no-trailer' "exit=$($r.Code) err=$($r.Err.Trim())"
    }
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    Remove-Item Env:AETOX_RTD -ErrorAction SilentlyContinue
}

if ($script:failed -gt 0) {
    Write-Host ""
    Write-Host "$($script:failed) of $($script:cases) cases failed"
    exit 1
}
Write-Host ""
Write-Host "$($script:cases) cases passed"
exit 0
