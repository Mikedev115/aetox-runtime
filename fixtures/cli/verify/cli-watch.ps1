#Requires -Version 7
<#
.SYNOPSIS
  Proves `aetox-rt run --watch` on a scratch project.

.DESCRIPTION
  Starts the scratch binary watching a temp directory, then:

    1. waits for the first run,
    2. touches a file twice and waits for two restarts,
    3. starts a slow run and writes three files while it is in flight, which
       must cost exactly one restart (a change during a run is coalesced),
    4. makes the entry throw, and checks the watcher printed the failure and is
       still running,
    5. touches a file again, which must restart it once more — a failing run
       does not stop the watcher.

  One PASS or FAIL line per check, with the expected and the actual value. Any
  FAIL exits 1. The process is stopped at the end either way.

.EXAMPLE
  pwsh -File fixtures/cli/verify/cli-watch.ps1
#>
[CmdletBinding()]
param(
    [string]$Cli = '',
    [string]$HostExe = '',
    [int]$Deadline = 20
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
$env:AETOX_RTD = $HostExe

$work = Join-Path ([IO.Path]::GetTempPath()) ('aetox-watch-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$app = Join-Path $work 'app.mjs'
$data = Join-Path $work 'data.txt'
# The CLI's own output goes outside the watched tree: a file the watcher writes
# on every run is a change on every run, which is a restart loop.
$logs = Join-Path ([IO.Path]::GetTempPath()) ('aetox-watch-logs-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $logs | Out-Null
$outFile = Join-Path $logs 'out.txt'
$errFile = Join-Path $logs 'err.txt'
$checks = 0
$failed = 0

function Read-Text([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    for ($i = 0; $i -lt 20; $i++) {
        try { return (Get-Content -LiteralPath $path -Raw) } catch { Start-Sleep -Milliseconds 50 }
    }
    return ''
}

function Count-Of([string]$path, [string]$needle) {
    $text = Read-Text $path
    if (-not $text) { return 0 }
    return ([regex]::Matches($text, [regex]::Escape($needle))).Count
}

function Restarts { return (Count-Of $errFile '[watch] restart') }
function Runs { return (Count-Of $outFile 'console-run') }

function Wait-For([scriptblock]$cond, [string]$what) {
    $end = (Get-Date).AddSeconds($Deadline)
    while ((Get-Date) -lt $end) {
        if (& $cond) { return $true }
        Start-Sleep -Milliseconds 100
    }
    Write-Host "     timed out after $Deadline s waiting for $what"
    return $false
}

function Check([string]$name, [bool]$ok, [string]$expected, [string]$actual) {
    $script:checks++
    if ($ok) {
        Write-Host "PASS ${name}: expected $expected, got $actual"
    } else {
        $script:failed++
        Write-Host "FAIL ${name}: expected $expected, got $actual"
    }
}

# The app prints a word that is not in the protocol's own lines, so a run can
# be counted from the page's stdout without parsing anything.
Set-Content -LiteralPath $app -Value 'console.log("console-run")' -NoNewline
Set-Content -LiteralPath $data -Value 'v0' -NoNewline

$proc = Start-Process -FilePath $Cli -ArgumentList @('run', '--json', '--watch', 'app.mjs') `
    -WorkingDirectory $work -RedirectStandardOutput $outFile -RedirectStandardError $errFile `
    -PassThru -NoNewWindow

try {
    $ok = Wait-For { (Runs) -ge 1 } 'the first run'
    Check 'first-run' $ok 'runs=1 restarts=0' "runs=$(Runs) restarts=$(Restarts)"

    Set-Content -LiteralPath $data -Value 'v1' -NoNewline
    $ok = Wait-For { (Restarts) -ge 1 } 'the first restart'
    Check 'restart-on-first-change' $ok 'restarts=1 runs=2' "restarts=$(Restarts) runs=$(Runs)"

    Set-Content -LiteralPath $data -Value 'v2' -NoNewline
    $ok = Wait-For { (Restarts) -ge 2 } 'the second restart'
    Check 'restart-on-second-change' $ok 'restarts=2 runs=3' "restarts=$(Restarts) runs=$(Runs)"

    # A run that is still going when the files move: three writes, one restart.
    Set-Content -LiteralPath $app -Value "await new Promise(r => setTimeout(r, 700));`nconsole.log(`"console-run`");" -NoNewline
    $null = Wait-For { (Restarts) -ge 3 } 'the slow run'
    Start-Sleep -Milliseconds 250
    foreach ($i in 1..3) {
        Set-Content -LiteralPath (Join-Path $work "burst-$i.txt") -Value 'x' -NoNewline
    }
    $null = Wait-For { (Restarts) -ge 4 -and (Runs) -ge 4 } 'the restart after the burst'
    Start-Sleep -Milliseconds 1500
    Check 'changes-during-a-run-are-coalesced' ((Restarts) -eq 4) 'restarts=4' "restarts=$(Restarts)"

    # A failing run: the watcher prints the error line and keeps watching.
    Set-Content -LiteralPath $app -Value "throw new Error('watched-failure')" -NoNewline
    $ok = Wait-For { (Count-Of $outFile 'watched-failure') -ge 1 } 'the failing run'
    $exited = $false
    try { $exited = $proc.HasExited } catch { $exited = $true }
    Check 'failing-run-is-printed' $ok 'a job.error line with watched-failure' "matches=$(Count-Of $outFile 'watched-failure')"
    Check 'failing-run-does-not-stop-the-watcher' (-not $exited) 'process alive' "exited=$exited"

    $before = Restarts
    Set-Content -LiteralPath $data -Value 'v3' -NoNewline
    $ok = Wait-For { (Restarts) -ge ($before + 1) } 'a restart after the failure'
    Check 'restart-after-a-failing-run' $ok "restarts=$($before + 1)" "restarts=$(Restarts)"
}
finally {
    try { if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force } } catch { }
    Start-Sleep -Milliseconds 400
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $logs -Recurse -Force -ErrorAction SilentlyContinue
}

# Ctrl+C is how a watch is meant to end, and it is exit 0 rather than a
# failure. PowerShell cannot raise a console control event on a child, so this
# one goes through Python's CREATE_NEW_PROCESS_GROUP + CTRL_BREAK_EVENT, which
# is the signal Windows delivers to Go as os.Interrupt.
$python = Get-Command python -ErrorAction SilentlyContinue
if (-not $python) {
    Write-Host 'SKIP stop-on-sigint: python is not on PATH, so no console control event could be raised'
} else {
    $work2 = Join-Path ([IO.Path]::GetTempPath()) ('aetox-watch-sig-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work2 | Out-Null
    $probe = Join-Path $work2 'probe.py'
    @'
import signal, subprocess, sys, time
work, cli, out, err = sys.argv[1:5]
with open(out, "wb") as o, open(err, "wb") as e:
    p = subprocess.Popen([cli, "run", "--json", "--watch", "app.mjs"], cwd=work, stdout=o, stderr=e,
                         creationflags=subprocess.CREATE_NEW_PROCESS_GROUP)
    time.sleep(2.5)
    p.send_signal(signal.CTRL_BREAK_EVENT)
    print(p.wait(timeout=15))
'@ | Set-Content -LiteralPath $probe -NoNewline
    Set-Content -LiteralPath (Join-Path $work2 'app.mjs') -Value 'console.log("console-run")' -NoNewline
    $sigOut = Join-Path $work2 'out.txt'
    $sigErr = Join-Path $work2 'err.txt'
    try {
        $code = (& $python.Source $probe $work2 $Cli $sigOut $sigErr | Select-Object -Last 1)
        Check 'stop-on-sigint' ("$code" -eq '0') 'exit=0' "exit=$code"
    }
    finally {
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $work2 -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host "$($checks - $failed)/$checks checks passed"
if ($failed -gt 0) { exit 1 }
exit 0
