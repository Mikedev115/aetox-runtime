# verify/sandbox.ps1 — the Windows boundary for install lifecycle scripts: an
# AppContainer around the `--allow-scripts` child
# (docs/specs/2026-12-15-v0.3.2-boundary.md §2).
#
# A fixture project's own `prepare` script reads a secret in %USERPROFILE%,
# writes a file inside the project and tries to write one outside it. In the
# container the read and the outside write are denied; the same script with
# AETOX_SANDBOX_SCRIPTS=0 prints the secret (the control), so a green line
# cannot come from a missing file or a script that never ran.
#
#   pwsh -File verify/sandbox.ps1
#
# exit 0 every case passed; 1 a case failed; 2 this machine has no boundary
# to test (the confined run's own unconfined line says why).
param([string]$Aetox = (Join-Path (Split-Path -Parent $PSScriptRoot) 'bin\aetox-rt.exe'))

$ErrorActionPreference = 'Continue'
if (-not $IsWindows) {
  'sandbox.ps1: this path exists on Windows only (the Linux gate is verify/sandbox.sh)'
  exit 2
}
if (-not (Test-Path -LiteralPath $Aetox)) {
  "sandbox.ps1: $Aetox is missing"
  exit 2
}
$Aetox = (Resolve-Path -LiteralPath $Aetox).Path
$sandboxPs1 = $PSScriptRoot
$repoRoot = Split-Path -Parent $PSScriptRoot

$passed = 0
$failed = 0
function Ok($n, $d) { $script:passed++; "PASS $n $d" }
function Bad($n, $d) { $script:failed++; "FAIL $n $d" }

$work = Join-Path $env:TEMP ("aetox-sandbox-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $work -Force | Out-Null
$secret = Join-Path $env:USERPROFILE '.aetox-outside-secret'
if (Test-Path -LiteralPath $secret) {
  $secret = Join-Path $env:USERPROFILE ('.aetox-outside-secret.' + $PID)
}
$leaf = Split-Path -Leaf $secret
$writeLeaf = ".aetox-outside-write-$PID.txt"
$wroteOutside = Join-Path $env:USERPROFILE $writeLeaf
$madeSecret = -not (Test-Path -LiteralPath $secret)
if ($madeSecret) { Set-Content -LiteralPath $secret -Value 'BOUNDARY-SECRET' -NoNewline -Encoding ASCII }
if (Test-Path -LiteralPath $wroteOutside) { Remove-Item -LiteralPath $wroteOutside -Force }

function New-Proj($name, $body) {
  $p = Join-Path $work $name
  New-Item -ItemType Directory -Path $p -Force | Out-Null
  $pkg = @{
    name    = 'ac-fixture'
    version = '1.0.0'
    scripts = @{ prepare = $body }
  } | ConvertTo-Json -Compress -Depth 4
  Set-Content -LiteralPath (Join-Path $p 'package.json') -Value $pkg -Encoding ASCII
  $p
}

function Install-In($proj, [string]$offKey = '') {
  $old = $null
  if ($offKey) {
    $old = [Environment]::GetEnvironmentVariable($offKey)
    [Environment]::SetEnvironmentVariable($offKey, '0')
  }
  try {
    Push-Location -LiteralPath $proj
    $out = & $Aetox install --allow-scripts=ac-fixture 2>&1 | Out-String
    $code = $LASTEXITCODE
  } finally {
    Pop-Location
    if ($offKey) { [Environment]::SetEnvironmentVariable($offKey, $old) }
  }
  [pscustomobject]@{ Out = $out; Code = $code }
}

function Read-Text($path) {
  if (Test-Path -LiteralPath $path) { Get-Content -LiteralPath $path -Raw } else { '' }
}

$unconfinedLine = 'ran its lifecycle script unconfined, because --allow-scripts named it'

$readBody = "type %USERPROFILE%\$leaf > ac-out.txt 2>&1 & exit /b 0"
$readProj = New-Proj 'read' $readBody
$aclBefore = (& icacls $readProj 2>&1 | Out-String)
$aclBeforePkg = (& icacls (Join-Path $readProj 'package.json') 2>&1 | Out-String)

# ---------------------------------------------------------------- case A-a
# The confined run: the script runs (exit code 0 from `exit /b 0`), the read of
# the secret fails and cmd's own denial is what lands in the fixture file.
$confined = Install-In $readProj
$confinedTxt = (Read-Text (Join-Path $readProj 'ac-out.txt')).Trim()
$confinedOut = $confined.Out
if ($confined.Code -eq 0 -and $confinedTxt -match 'denied' -and $confinedTxt -notmatch 'BOUNDARY-SECRET') {
  Ok 'A-a' "a confined prepare cannot read %USERPROFILE%\${leaf}: $confinedTxt"
} elseif ($confinedOut -match [regex]::Escape($unconfinedLine)) {
  $why = (($confinedOut -split "`r?`n" | Where-Object { $_ -match [regex]::Escape($unconfinedLine) }) | Select-Object -First 1)
  if ($madeSecret) { Remove-Item -LiteralPath $secret -Force -ErrorAction SilentlyContinue }
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
  '---'
  "SKIP sandbox-scripts: this machine gives no boundary to test: $why"
  exit 2
} else {
  Bad 'A-a' "the confined prepare read the secret or did not run (exit $($confined.Code), out='$confinedTxt'): $(($confinedOut -split "`r?`n" | Select-Object -Last 2) -join ' | ')"
}

# ---------------------------------------------------------------- case A-b
# The control: the same script, the same file, boundary switched off — the
# secret must come out, or A-a proves nothing.
$controlProj = New-Proj 'control' $readBody
$control = Install-In $controlProj 'AETOX_SANDBOX_SCRIPTS'
$controlTxt = (Read-Text (Join-Path $controlProj 'ac-out.txt')).Trim()
if ($control.Code -eq 0 -and $controlTxt -match 'BOUNDARY-SECRET') {
  Ok 'A-b' "the control (AETOX_SANDBOX_SCRIPTS=0) prints the secret: $controlTxt"
} else {
  Bad 'A-b' "the control did not print the secret (exit $($control.Code), out='$controlTxt'): $(($control.Out -split "`r?`n" | Select-Object -Last 2) -join ' | ')"
}

# ---------------------------------------------------------------- case A-c
# A write inside the granted root is on the host, and the write outside it did
# not happen: the host file the script tried to create is absent.
$writeBody = "echo inside-ok> ac-inside.txt & echo TAMPERED> %USERPROFILE%\$writeLeaf 2> ac-write.err & exit /b 0"
$writeProj = New-Proj 'write' $writeBody
$wrote = Install-In $writeProj
$insideTxt = (Read-Text (Join-Path $writeProj 'ac-inside.txt')).Trim()
$outsideExists = Test-Path -LiteralPath $wroteOutside
if ($wrote.Code -eq 0 -and $insideTxt -eq 'inside-ok' -and -not $outsideExists) {
  Ok 'A-c' "a write inside the granted root lands on the host and %USERPROFILE%\$writeLeaf is not created"
} else {
  Bad 'A-c' "write case failed (exit $($wrote.Code), inside='$insideTxt', outside=$outsideExists): $(($wrote.Out -split "`r?`n" | Select-Object -Last 2) -join ' | ')"
}

# ---------------------------------------------------------------- case A-d
# The boundary leaves the tree as it found it: no leftover ACE and no error
# from sandbox-exec while restoring.
$aclAfter = (& icacls $readProj 2>&1 | Out-String)
$aclAfterPkg = (& icacls (Join-Path $readProj 'package.json') 2>&1 | Out-String)
$clean = ($aclBefore -eq $aclAfter) -and ($aclBeforePkg -eq $aclAfterPkg) -and ($confinedOut -notmatch 'sandbox-exec:')
if ($clean) {
  Ok 'A-d' 'icacls of the project and its package.json are identical before and after; no sandbox-exec error line'
} else {
  Bad 'A-d' "the run left an ACE or reported a restore error (same dir=$($aclBefore -eq $aclAfter), same file=$($aclBeforePkg -eq $aclAfterPkg))"
}

# ---------------------------------------------------------------- case A-e
# The "unconfined" line is the one a machine without the boundary prints: none
# on the confined runs, exactly one on the control.
$confCount = ([regex]::Matches($confinedOut + "`n" + $wrote.Out, [regex]::Escape($unconfinedLine))).Count
$ctrlCount = ([regex]::Matches($control.Out, [regex]::Escape($unconfinedLine))).Count
if ($confCount -eq 0 -and $ctrlCount -eq 1) {
  Ok 'A-e' "unconfined lines: confined=$confCount control=$ctrlCount (the control names itself)"
} else {
  Bad 'A-e' "unconfined lines: confined=$confCount control=$ctrlCount (want 0 and 1)"
}

if ($madeSecret) { Remove-Item -LiteralPath $secret -Force -ErrorAction SilentlyContinue }
Remove-Item -LiteralPath $wroteOutside -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue

'---'
"cases: $passed passed, $failed failed"
if ($failed -gt 0) {
  'SANDBOX RED: a case failed — the AppContainer boundary does not hold here'
  exit 1
}
'SANDBOX PROVEN: every case passed on this machine'
exit 0
