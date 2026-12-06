# Builds the host (V8 over MSVC) and the CLI on native Windows.
#
# The v8 crate's build script symlinks target/.../gn_root to the crate source
# when the two sit on different drives, and a non-elevated Windows session may
# not create symlinks (ERROR_PRIVILEGE_NOT_HELD). Keeping CARGO_TARGET_DIR on
# the same drive as the cargo registry removes the symlink without Developer
# Mode or an elevated shell.
param(
  [string]$TargetDir = "$env:USERPROFILE\.cargo\target-aetox"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$vsdev = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\Launch-VsDevShell.ps1'
if (Test-Path $vsdev) { & $vsdev -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null }
if (-not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
  throw 'link.exe not found: install Visual Studio Build Tools with the C++ workload, or run from a VS developer shell.'
}

$env:CARGO_TARGET_DIR = $TargetDir
Push-Location "$root\rust"
try {
  cargo +stable-x86_64-pc-windows-msvc build --release
} finally {
  Pop-Location
  Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
}

New-Item -ItemType Directory -Force "$root\target\release" | Out-Null
Copy-Item "$TargetDir\release\aetox-rtd.exe" "$root\target\release\aetox-rtd.exe" -Force

Push-Location $root
try {
  go build -o bin\aetox-rt.exe .\cmd\aetox-rt
} finally {
  Pop-Location
}

& "$root\bin\aetox-rt.exe" version
