#Requires -Version 7
<#
.SYNOPSIS
  Proves `aetox-rt -e` and `aetox-rt -p` against the real host.

.DESCRIPTION
  Every fixture in fixtures/cli/ is one case. The file is a JS file whose first
  lines are directives and whose rest is the code handed to the flag:

      // @name  print-sum            (the case's name; the file stem otherwise)
      // @flag  -p                   (the flags, space separated; default -e)
      // @out   3                    (the `out` events joined by "|"; default none)
      // @event job.error            (the terminal event; default job.result,
//                              `none` when the run leaves no line at all)
      // @message Error: boom        (the terminal event's message, when it has one)
      // @exit  0                    (the CLI's exit status)
      1+2

  Each case runs with the working directory set to a scratch folder, so the
  eval file a case writes lands there and must be gone when it is over.

  One PASS or FAIL line per case, with the expected and the actual output. Any
  FAIL exits 1.

.EXAMPLE
  pwsh -File fixtures/cli/verify/cli-eval.ps1
  pwsh -File fixtures/cli/verify/cli-eval.ps1 -Cli .aetox-rt/cli-dev/aetox-rt-tools.exe -HostExe bin/aetox-rt.exe
#>
[CmdletBinding()]
param(
    [string]$Cli = '',
    [string]$HostExe = ''
)

$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $Cli) { $Cli = Join-Path $root '.aetox-rt\cli-dev\aetox-rt-tools.exe' }
if (-not $HostExe) { $HostExe = Join-Path $root 'bin\aetox-rt.exe' }
foreach ($p in @($Cli, $HostExe)) {
    if (-not (Test-Path -LiteralPath $p)) {
        Write-Host "FAIL setup: $p is not there — build it first"
        exit 2
    }
}

# The host is not beside this binary (it lives in bin/), so name it.
$env:AETOX_RTD = $HostExe
# The grant case reads this through process.env; the CLI copies it only when
# --allow-env names it.
$env:CLI_FIXTURE_ENV = 'hello'

$work = Join-Path ([IO.Path]::GetTempPath()) ('aetox-cli-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

$failed = 0
$cases = 0

Push-Location $work
try {
    foreach ($file in Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot '..') -Filter '*.mjs' | Sort-Object Name) {
        $cases++
        $meta = @{
            name    = [IO.Path]::GetFileNameWithoutExtension($file.Name)
            flag    = '-e'
            out     = ''
            event   = 'job.result'
            message = ''
            exit    = 0
        }
        $code = [System.Collections.Generic.List[string]]::new()
        $head = $true
        foreach ($line in Get-Content -LiteralPath $file.FullName) {
            if ($head -and $line -match '^//\s*@(\w+)\s?(.*)$') {
                $key = $matches[1]
                $val = $matches[2].Trim()
                if ($key -eq 'exit') { $meta.exit = [int]$val } else { $meta[$key] = $val }
                continue
            }
            $head = $false
            $code.Add($line)
        }
        $source = ($code -join "`n").TrimEnd()

        $outFile = Join-Path $work 'stdout.txt'
        $errFile = Join-Path $work 'stderr.txt'
        # --json: the case table reads the event lines, which is the mode that
        # still prints them (D1 makes the program's own bytes the default).
        $argv = @('--json') + @($meta.flag -split '\s+') + $source
        & $Cli @argv > $outFile 2> $errFile
        $exit = $LASTEXITCODE

        $outs = @()
        $term = $null
        foreach ($line in Get-Content -LiteralPath $outFile) {
            if (-not $line.Trim()) { continue }
            try { $j = $line | ConvertFrom-Json } catch { continue }
            switch ($j.ev) {
                'out' { $outs += [string]$j.text }
                'job.result' { $term = $j }
                'job.error' { $term = $j }
                'job.killed' { $term = $j }
            }
        }
        $actualOut = ($outs -join '|')
        $actualEvent = if ($term) { [string]$term.ev } else { 'none' }
        $actualMsg = if ($term) { [string]$term.message } else { '' }

        $expected = "out=`"$($meta.out)`" event=$($meta.event) exit=$($meta.exit)"
        if ($meta.message -ne '') { $expected += " message=`"$($meta.message)`"" }
        $actual = "out=`"$actualOut`" event=$actualEvent exit=$exit"
        if ($meta.message -ne '' -or $actualMsg -ne '') { $actual += " message=`"$actualMsg`"" }

        $ok = ($actualOut -eq $meta.out) -and ($exit -eq $meta.exit) -and ($actualEvent -eq $meta.event)
        if ($meta.message -ne '') { $ok = $ok -and ($actualMsg -eq $meta.message) }
        if ($ok) {
            Write-Host "PASS $($meta.name): expected $expected, got $actual"
        } else {
            $failed++
            Write-Host "FAIL $($meta.name): expected $expected, got $actual"
            $stderr = (Get-Content -LiteralPath $errFile -Raw)
            if ($stderr -and $stderr.Trim()) { Write-Host "     stderr: $($stderr.Trim())" }
        }
    }

    # The eval file is a file the CLI writes into the person's directory. It has
    # to leave no trace: one stray .aetox-eval-*.cjs per -e would be a mess.
    $cases++
    $left = @(Get-ChildItem -LiteralPath $work -Force -Filter '.aetox-eval-*')
    if ($left.Count -eq 0) {
        Write-Host "PASS eval-file-cleanup: expected 0 files left behind, got 0"
    } else {
        $failed++
        Write-Host "FAIL eval-file-cleanup: expected 0 files left behind, got $($left.Count): $($left.Name -join ', ')"
    }
}
finally {
    Pop-Location
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "$($cases - $failed)/$cases cases passed"
if ($failed -gt 0) { exit 1 }
exit 0
