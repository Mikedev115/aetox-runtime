# K4 — `aetox-rt run <script>` and `aetox-rt x <bin>` (brief §1.2 K4, §5.1 S5).
#
#   pwsh -File verify/scripts.ps1
#
# The project is `.aetox-rt\overnight\S\k4`, built here: its own package.json
# (scripts and a vite entry) over the 7-dependency install `.aetox-rt\ai-proj`
# already holds, so nothing is downloaded to run this gate twice.
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$AETOX = Join-Path $PWD 'bin\aetox-rt.exe'
if (-not (Test-Path $AETOX)) { throw 'bin\aetox-rt.exe is missing: run verify/build-windows.ps1 first' }
$fail = 0

function Record($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

$k4 = Join-Path $PWD '.aetox-rt\overnight\S\k4'
New-Item -ItemType Directory -Force $k4 | Out-Null
$deps = Join-Path $PWD '.aetox-rt\ai-proj\node_modules'
if (-not (Test-Path (Join-Path $k4 'node_modules'))) {
  if (Test-Path $deps) {
    New-Item -ItemType Junction -Path (Join-Path $k4 'node_modules') -Target $deps | Out-Null
  } else {
    throw "no node_modules to stand on: expected .aetox-rt\ai-proj\node_modules (verify/ai-smoke.ps1 installs it) or install the 7 deps into $k4"
  }
}

# The manifest: one script that is a `node` line, a pre/post pair around it, and
# the vite dev script the third case needs.
$manifest = @'
{
  "name": "aetox-k4",
  "version": "0.0.1",
  "private": true,
  "scripts": {
    "prehello": "node -e \"console.log('pre')\"",
    "hello": "node -e \"console.log(1)\"",
    "posthello": "node -e \"console.log('post')\"",
    "env": "node -e \"console.log(process.env.npm_lifecycle_event + ' ' + process.env.npm_package_name)\"",
    "dev": "vite"
  }
}
'@
Set-Content -Path (Join-Path $k4 'package.json') -Value $manifest -Encoding utf8
Set-Content -Path (Join-Path $k4 'index.html') -Value '<!doctype html><title>k4</title><div id="app"></div>' -Encoding utf8

# ------------------------------------------------------------------ case 1
# `aetox-rt run hello` → npm's order: pre, hello, post. Only `1` is the script.
Push-Location $k4
try {
  $c1 = (& $AETOX run hello 2>&1 | Out-String)
  $c1code = $LASTEXITCODE
  $c1lines = @($c1 -split "`r?`n" | Where-Object { $_.Trim() })
  $ordered = ($c1lines -join '|') -eq 'pre|1|post'
  Record 'K4.1 script' ($c1code -eq 0 -and $ordered) "run hello => $($c1lines -join ' / ') (exit $c1code)"

  # ------------------------------------------------------------------ case 2
  # npm's environment: the lifecycle event is the stage, the package name is the
  # manifest's.
  $c2 = ((& $AETOX run env 2>&1 | Out-String) -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
  Record 'K4.2 env' ($LASTEXITCODE -eq 0 -and $c2 -eq 'env aetox-k4') "run env => $c2 (exit $LASTEXITCODE)"

  # ------------------------------------------------------------------ case 3
  # `x tsc --version` equals node_modules/.bin/tsc --version under node.
  $viaAetox = ((& $AETOX x tsc --version 2>&1 | Out-String) -split "`r?`n" | Where-Object { $_ -match 'Version|version' } | Select-Object -Last 1)
  $xcode = $LASTEXITCODE
  $tsc = Join-Path $k4 'node_modules\.bin\tsc.cmd'
  $viaNode = ((& cmd.exe /d /s /c "`"$tsc`" --version" 2>&1 | Out-String) -split "`r?`n" | Where-Object { $_ -match 'Version|version' } | Select-Object -Last 1)
  Record 'K4.3 x tsc' ($xcode -eq 0 -and $viaAetox -and $viaAetox -eq $viaNode) "x tsc --version => $viaAetox; node's tsc => $viaNode (exit $xcode)"

  # ------------------------------------------------------------------ case 4
  # `run dev` serves the project: vite prints its URL, and that URL answers 200.
  $log = Join-Path $PWD '.aetox-rt\overnight\S\k4-vite.log'
  New-Item -ItemType Directory -Force (Split-Path -Parent $log) | Out-Null
  $proc = Start-Process -FilePath $AETOX -ArgumentList 'run', 'dev', '--', '--port', '5199', '--strictPort' -WorkingDirectory $k4 -RedirectStandardOutput $log -RedirectStandardError "$log.err" -NoNewWindow -PassThru
  $url = $null
  $ok = $false
  for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 500
    $text = (Get-Content $log -Raw -ErrorAction SilentlyContinue) + (Get-Content "$log.err" -Raw -ErrorAction SilentlyContinue)
    if ($text -match 'http://localhost:(\d+)/?') { $url = $Matches[0] }
    if ($url) {
      try {
        $r = Invoke-WebRequest -Uri $url.TrimEnd('/') -UseBasicParsing -TimeoutSec 3
        if ($r.StatusCode -eq 200) { $ok = $true; break }
      } catch { }
    }
    if ($proc.HasExited) { break }
  }
  if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
  Record 'K4.4 vite dev' $ok "run dev printed $url and answered $($(if ($ok) { '200' } else { 'no 200' }))"
} finally {
  Pop-Location
}

# ------------------------------------------------------------------ summary
'---'
if ($fail -eq 0) { 'SCRIPTS GATE GREEN' } else { "SCRIPTS GATE RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
