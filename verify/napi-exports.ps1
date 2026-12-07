# The export table, checked against the list it is generated from.
#
# A .node addon built with napi-rs resolves every napi_* symbol out of the host
# process at run time (napi-sys's dyn-symbols), so a name that is in
# rust/napi/symbols.json but not in this executable's export table is a call
# that fails at the addon, not at the link. This compares the two and names
# every symbol that is missing.
#
#   pwsh -File verify/napi-exports.ps1 [-Exe <path to aetox-rtd.exe>]
param(
  [string]$Exe = "$env:USERPROFILE\.cargo\target-aetox\release\aetox-rtd.exe"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSCommandPath)

$vsdev = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\Launch-VsDevShell.ps1'
if (Test-Path $vsdev) { & $vsdev -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null }

if (-not (Test-Path $Exe)) { throw "no host binary at $Exe" }
$dumpbin = Get-Command dumpbin.exe -ErrorAction SilentlyContinue
if (-not $dumpbin) { throw 'dumpbin.exe not found: install Visual Studio Build Tools, or run from a VS developer shell.' }

$want = (Get-Content "$root\rust\napi\symbols.json" -Raw | ConvertFrom-Json).symbols.name
$have = & $dumpbin.Source /nologo /exports $Exe |
  ForEach-Object {
    if ($_ -match '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\S+)') { $Matches[1] }
  }

$missing = @($want | Where-Object { $have -notcontains $_ })
$extra = @($have | Where-Object { $want -notcontains $_ -and $_ -ne 'CrashForExceptionInNonABICompliantCodeRange' })

Write-Output "host:     $Exe"
Write-Output "symbols.json: $($want.Count) names"
Write-Output "exports:      $($have.Count) names"
Write-Output "missing:      $($missing.Count)$(if ($missing) { ' -> ' + ($missing -join ', ') })"
Write-Output "extra:        $($extra.Count)$(if ($extra) { ' -> ' + ($extra -join ', ') })"
Write-Output "sample:       $(($want | Select-Object -First 3) -join ', ') ... $(($want | Select-Object -Last 3) -join ', ')"
if ($missing.Count -ne 0) { exit 1 }
if ($want.Count -ne 158) { throw "symbols.json no longer lists 158 names" }
Write-Output 'OK: every name in symbols.json is exported by the host'
