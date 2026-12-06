# Builds the harness exe with Node removed from PATH. The frontend dist it
# embeds is already built by verify/harness-build.ps1; this is the second half
# of R2's finish line: a .exe produced while no Node process can run.
param(
  [string]$Harness = 'D:\Aetox\aetox'
)
$ErrorActionPreference = 'Stop'

$env:PATH = (($env:PATH -split ';') | Where-Object { $_ -notmatch 'nodejs' }) -join ';'
if (Get-Command node -ErrorAction SilentlyContinue) { throw 'node is still on PATH' }

Push-Location $Harness
try {
  go build -o aetox.exe ./cmd/aetox
  if ($LASTEXITCODE -ne 0) { throw "go build exit $LASTEXITCODE" }
} finally {
  Pop-Location
}

Get-Item (Join-Path $Harness 'aetox.exe') | Select-Object Name, Length, LastWriteTime
