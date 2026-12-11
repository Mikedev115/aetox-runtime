# Everything the Vite slice needed, as one check.
#
#   pwsh verify/vite.ps1                 # the runtime's own fixtures
#   pwsh verify/vite.ps1 -Build          # ...plus a `vite build` of fixtures/vite/smoke-app
#
# Each fixture asserts and exits non-zero on a change, so this is the file that
# fails when one of these regresses. The path rules are also compared against
# node itself (verify/vite-path.ps1), because those are facts about node, not
# about this runtime.
param(
  [string]$Rtd = "",
  [switch]$Build
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$app = 'D:\Aetox\Aetox\desktop\frontend'
$fx = Join-Path $root 'fixtures\vite'

$common = @(
  'run',
  '--json',
  "--allow-fs=D:\Aetox",
  '--allow-env=*',
  "--allow-run=*",
  "--allow-native=$app\node_modules",
  '--allow-net=127.0.0.1,localhost',
  '--timeout=180s'
)

$failed = @()
function Check([string]$name, [string[]]$extra = @()) {
  Write-Host "== $name"
  $lines = & $Rtd @common @extra 2>&1
  $out = foreach ($l in $lines) {
    $s = [string]$l
    if ($s.StartsWith('{"ev":"out"')) { ($s | ConvertFrom-Json).text }
    elseif ($s.StartsWith('{"ev":"error"')) { "JOB ERROR: " + (($s | ConvertFrom-Json).message) }
  }
  $out | ForEach-Object { "   $_" }
  if ($LASTEXITCODE -ne 0) { $failed += $name }
}

Check 'crypto (digests against node 22 vectors, streaming, copy, one-shot hash, Buffer.compare/utf16le)' @("$fx\check-crypto.mjs")
Check 'fs.watch / watchFile / unwatchFile (real events, recursion, close, unref)' @("$fx\check-watch.mjs")
Check 'http upgrade at the socket level' @("$fx\check-upgrade-raw.mjs")
Check 'WebSocket handshake through the ws package (Vite HMR server side)' @("$fx\check-ws.mjs")
Check 'zlib gzip/deflate/inflate' @("$fx\check-zlib.mjs")
# The clock is what every timing below is read from: `performance.now()` in
# microseconds made a 567 ms startup print as 567469 ms and sent a week of
# work after a bottleneck that was not there.
Check 'clock (performance.now / hrtime / Date.now agree, and timeOrigin is the epoch)' @("$fx\check-clock.mjs")

# Not a pass/fail check: it prints the builtin surface and fails only when a
# name this runtime already answered has gone missing.
Write-Host '== node builtin surface'
& (Join-Path $PSScriptRoot 'node-surface.ps1') -Rtd $Rtd
if ($LASTEXITCODE -ne 0) { $failed += 'node builtin surface' }

# path: identical answers to node's, case by case.
& (Join-Path $PSScriptRoot 'vite-path.ps1') -Rtd $Rtd
if ($LASTEXITCODE -ne 0) { $failed += 'path parity with node' }

if ($Build) {
  Write-Host "== vite build (fixtures/vite/smoke-app)"
  Push-Location (Join-Path $fx 'smoke-app')
  try {
    Remove-Item -Recurse -Force dist -ErrorAction SilentlyContinue
    $lines = & $Rtd @common "$app\node_modules\vite\bin\vite.js" build 2>&1
    $lines | ForEach-Object {
      $s = [string]$_
      if ($s.StartsWith('{"ev":"out"')) { "   " + ($s | ConvertFrom-Json).text }
    }
    if ($LASTEXITCODE -ne 0) { $failed += 'vite build' }
    if (-not (Test-Path 'dist\index.html')) { Write-Host "   FAIL dist\index.html missing"; $failed += 'vite build output' }
  } finally {
    Pop-Location
  }
}

if ($failed.Count) {
  Write-Host ""
  Write-Host ("vite: " + $failed.Count + " FAILED: " + ($failed -join '; '))
  exit 1
}
Write-Host ""
Write-Host "vite: all checks passed"
