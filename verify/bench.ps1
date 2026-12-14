# Four runtimes, one disk: the Windows entry point.
#
#   pwsh -File verify/bench.ps1              every family, native NTFS
#   pwsh -File verify/bench.ps1 -Only floor  one family
#
# Every row reads the same corpus on the same disk. The corpora are the harness
# frontend's own packages on this machine; -Frontend takes another project.
param(
  [string]$Frontend = 'D:\Aetox\Aetox\desktop\frontend',
  [string]$Aetox = '',
  [string]$Node = 'node',
  [string]$Bun = '',
  [string]$Deno = '',
  [string]$Only = '',
  [string]$Out = '.aetox-rt\tmp\bench\windows.txt',
  [int]$Runs = 5
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$Repo = (Get-Location).Path
if (-not $Aetox) { $Aetox = Join-Path $Repo 'bin\aetox-rt.exe' }
if (-not $Bun -and (Test-Path (Join-Path $Repo '.tools\bun\bun-windows-x64\bun.exe'))) {
  $Bun = Join-Path $Repo '.tools\bun\bun-windows-x64\bun.exe'
}
if (-not $Deno -and (Test-Path (Join-Path $Repo '.tools\deno\deno.exe'))) {
  $Deno = Join-Path $Repo '.tools\deno\deno.exe'
}
if (-not (Test-Path $Frontend)) { throw "frontend not found: $Frontend" }
New-Item -ItemType Directory -Force (Split-Path -Parent (Join-Path $Repo $Out)) | Out-Null

cargo build --release -p aetox-dev-tools --bin bench
if ($LASTEXITCODE -ne 0) { throw 'cargo build --bin bench failed' }
Copy-Item target\release\bench.exe bin\bench.exe -Force

$args = @('-frontend', $Frontend, '-aetox', $Aetox, '-node', $Node, '-runs', "$Runs", '-out', $Out)
if ($Bun) { $args += @('-bun', $Bun) }
if ($Deno) { $args += @('-deno', $Deno) }
if ($Only) { $args += @('-only', $Only) }
& .\bin\bench.exe @args
exit $LASTEXITCODE
