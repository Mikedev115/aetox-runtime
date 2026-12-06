# Builds the harness frontend with aetox-rt, with Node removed from PATH: the
# R2 finish line is a dist produced without a Node process on the machine.
#
# The store is the frontend's own node_modules, reached through a junction at
# .aetox-rt\store\node_modules — the layout `aetox-rt fetch` fills on a fresh
# clone, and the one the loader and the svelte compiler resolve through.
param(
  [string]$Frontend = 'D:\Aetox\aetox\desktop\frontend',
  [string]$Rtd = 'D:\Aetox\aetox-runtime\bin\aetox-rt.exe'
)
$ErrorActionPreference = 'Stop'

$store = Join-Path $Frontend '.aetox-rt\store\node_modules'
if (-not (Test-Path $store)) {
  New-Item -ItemType Directory -Force (Split-Path -Parent $store) | Out-Null
  cmd /c mklink /J "$store" "$Frontend\node_modules" | Out-Null
  if (-not (Test-Path $store)) { throw "could not link the store at $store" }
}

$env:PATH = (($env:PATH -split ';') | Where-Object { $_ -notmatch 'nodejs' }) -join ';'
if (Get-Command node -ErrorAction SilentlyContinue) { throw 'node is still on PATH' }

Push-Location $Frontend
try {
  & $Rtd build --store=$Frontend --out=dist .
  if ($LASTEXITCODE -ne 0) { throw "aetox-rt build exit $LASTEXITCODE" }
} finally {
  Pop-Location
}
