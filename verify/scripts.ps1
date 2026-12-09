# K4 — `aetox-rt run <script>` and `aetox-rt x <bin>`. Lane S's acceptance
# script for brief §5.1 S5 (and D5's grants line).
#
#   pwsh -File verify/scripts.ps1
#
# The project under .aetox-rt\overnight\S\scripts-proj is built by this script:
# its scripts print what npm's environment and PATH are supposed to be, in the
# order npm runs them. The `x` cases use a binary the project itself owns, and
# the TypeScript one compares with the same binary run by node when the AI
# project has tsc installed. The Vite case starts a dev server and reads it.
#
# Prints PASS or FAIL per case, and exits 1 if any case failed.
param([int]$ViteSeconds = 90)
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$Aetox = (Resolve-Path (Join-Path $PWD 'bin\aetox-rt.exe')).Path
$work = Join-Path $PWD '.aetox-rt\overnight\S'
$proj = Join-Path $work 'scripts-proj'
$fail = 0
$skip = 0

function Case($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}
function Skipped($n, $why) { $script:skip++; "SKIP $n $why" }

# ------------------------------------------------------------------ the project
New-Item -ItemType Directory -Force $proj | Out-Null
New-Item -ItemType Directory -Force (Join-Path $proj 'node_modules\.bin') | Out-Null
$manifest = @'
{
  "name": "scripts-proj",
  "version": "2.0.0",
  "private": true,
  "scripts": {
    "hello": "node -e \"console.log(1)\"",
    "preorder": "node -e \"console.log('pre')\"",
    "order": "node -e \"console.log('main')\"",
    "postorder": "node -e \"console.log('post')\"",
    "env": "node -e \"console.log(process.env.npm_lifecycle_event + ' ' + process.env.npm_package_name + ' ' + process.env.npm_package_version)\"",
    "binpath": "node -e \"console.log(process.env.PATH.split(require('path').delimiter)[0])\"",
    "args": "node -e \"console.log(process.argv.slice(1).join(' '))\"",
    "fail": "node -e \"process.exit(3)\"",
    "prenever": "node -e \"process.exit(5)\"",
    "never": "node -e \"console.log('should-not-run')\""
  }
}
'@
Set-Content -Path (Join-Path $proj 'package.json') -Value $manifest -Encoding ascii
# A package binary the project owns, so `x` can be exercised without a network:
# a .cmd shim, which is what `node_modules/.bin` holds on Windows.
$binCmd = Join-Path $proj 'node_modules\.bin\hello-bin.cmd'
Set-Content -Path $binCmd -Value '@echo hello-bin 1.2.3' -Encoding ascii

# stdout and stderr are kept apart: the grants line and the script's own
# output are different channels, and a case that compares one must not see the
# other.
function RunIn($dir, $cmdline) {
  $errFile = Join-Path $work ('stderr-' + [guid]::NewGuid().ToString('N') + '.txt')
  Push-Location $dir
  try {
    $out = & cmd.exe /c ($cmdline + ' 2> "' + $errFile + '"') | Out-String
    $code = $LASTEXITCODE
    $err = if (Test-Path $errFile) { (Get-Content $errFile -Raw); Remove-Item $errFile -Force } else { '' }
    return @($out, $code, $err)
  } finally { Pop-Location }
}

# ------------------------------------------------------------- run <script>
$a = RunIn $proj ('"' + $Aetox + '" run hello')
Case 'S5.hello' ($a[1] -eq 0 -and $a[0].Trim() -eq '1') ("run hello -> exit " + $a[1] + ", out " + $a[0].Trim())

$b = RunIn $proj ('"' + $Aetox + '" run order')
$order = ($b[0] -split "`r?`n" | Where-Object { $_.Trim() }) -join '|'
Case 'S5.lifecycle' ($b[1] -eq 0 -and $order -eq 'pre|main|post') "pre<name>/<name>/post<name> -> $order"

$c = RunIn $proj ('"' + $Aetox + '" run env')
Case 'S5.env' ($c[1] -eq 0 -and $c[0].Trim() -eq 'env scripts-proj 2.0.0') "npm_lifecycle_event + npm_package_* -> $($c[0].Trim())"

$d = RunIn $proj ('"' + $Aetox + '" run binpath')
$firstName = $d[0].Trim()
Case 'S5.binpath' ($d[1] -eq 0 -and $firstName -like '*node_modules\.bin') "first PATH entry -> $firstName"

$e = RunIn $proj ('"' + $Aetox + '" run args -- x y')
Case 'S5.args' ($e[1] -eq 0 -and $e[0].Trim() -eq 'x y') "args after -- -> $($e[0].Trim())"

$f = RunIn $proj ('"' + $Aetox + '" run fail')
Case 'S5.exit' ($f[1] -eq 3) "a script that exits 3 -> exit $($f[1])"

$g = RunIn $proj ('"' + $Aetox + '" run never')
$gOut = ($g[0] -split "`r?`n" | Where-Object { $_.Trim() }) -join '|'
Case 'S5.prefail' ($g[1] -eq 5 -and $g[0] -notmatch 'should-not-run') `
  "a failing prenever stops `never`: exit $($g[1]), output '$gOut'"

# D5's sentence, once, on stderr: the grants are not silent.
$grants = ($g[2] -split "`r?`n" | Where-Object { $_ -match 'all grants' }).Count
Case 'S5.grants' ($grants -eq 1) "the all-grants line is printed $grants time(s) on stderr"

# ---------------------------------------------------------------- x <bin>
$h = RunIn $proj ('"' + $Aetox + '" x hello-bin')
Case 'S5.x-local' ($h[1] -eq 0 -and $h[0] -match 'hello-bin 1.2.3') "x hello-bin -> $($h[0].Trim())"
$hx = ($h[2] -split "`r?`n" | Where-Object { $_ -match 'all grants' }).Count
Case 'S5.x-grants' ($hx -eq 1) "`x` prints the all-grants line $hx time(s) on stderr"

$aiProj = Join-Path $PWD '.aetox-rt\ai-proj'
$tsc = Join-Path $aiProj 'node_modules\.bin\tsc.cmd'
if (Test-Path $tsc) {
  $i = RunIn $aiProj ('"' + $Aetox + '" x tsc --version')
  $j = RunIn $aiProj ('"' + $tsc + '" --version')
  Case 'S5.x-tsc' ($i[1] -eq 0 -and $i[0].Trim() -eq $j[0].Trim()) `
    "x tsc --version -> '$($i[0].Trim())', node_modules/.bin/tsc under node -> '$($j[0].Trim())'"
} else {
  Skipped 'S5.x-tsc' "typescript is not installed in $aiProj"
}

# ------------------------------------------------------ a Vite project's dev
# `aetox-rt run dev` starts vite through node_modules/.bin, prints its URL, and
# the page answers 200. The project reuses the AI project's installed modules
# through a junction, so nothing is downloaded here.
$viteProj = Join-Path $work 'vite-proj'
$aiModules = Join-Path $aiProj 'node_modules'
if (Test-Path (Join-Path $aiModules 'vite')) {
  New-Item -ItemType Directory -Force $viteProj | Out-Null
  $link = Join-Path $viteProj 'node_modules'
  if (-not (Test-Path $link)) { New-Item -ItemType Junction -Path $link -Target $aiModules | Out-Null }
  Set-Content -Path (Join-Path $viteProj 'package.json') -Encoding ascii -Value @'
{
  "name": "vite-proj",
  "private": true,
  "scripts": { "dev": "vite --port 5199 --strictPort --host 127.0.0.1" }
}
'@
  Set-Content -Path (Join-Path $viteProj 'index.html') -Encoding ascii -Value @'
<!doctype html>
<html><head><title>aetox k4</title></head><body><div id="app">k4</div></body></html>
'@
  $logOut = Join-Path $work 'vite-dev.log'
  $p = Start-Process -FilePath $Aetox -ArgumentList 'run', 'dev' -WorkingDirectory $viteProj `
    -RedirectStandardOutput $logOut -RedirectStandardError (Join-Path $work 'vite-dev.err') -PassThru -WindowStyle Hidden
  $url = 'http://127.0.0.1:5199/'
  $ok = $false
  $status = 0
  $deadline = (Get-Date).AddSeconds($ViteSeconds)
  while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 500
    try {
      $r = Invoke-WebRequest -Uri $url -UseBasicParsing -TimeoutSec 5
      $status = $r.StatusCode
      if ($status -eq 200) { $ok = $true; break }
    } catch { }
    if ($p.HasExited) { break }
  }
  if (-not $p.HasExited) { & taskkill /PID $p.Id /T /F | Out-Null }
  $printed = if (Test-Path $logOut) { (Get-Content $logOut -Raw) } else { '' }
  Case 'K4.vite-dev' ($ok -and $printed -match '5199') `
    "run dev: HTTP $status on $url within $ViteSeconds s; vite printed $(if ($printed -match 'http://[^ ]*5199[^ ]*') { $Matches[0] } else { '(no URL line)' })"
} else {
  Skipped 'K4.vite-dev' "vite is not installed in $aiModules"
}

# -------------------------------------------------------------------- summary
'---'
if ($skip -gt 0) { "skipped $skip case(s)" }
if ($fail -eq 0) { 'SCRIPTS GREEN' } else { "SCRIPTS RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
