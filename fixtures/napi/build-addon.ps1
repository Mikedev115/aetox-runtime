# Builds fixtures/napi/addon into fixtures/napi/hello.node, with the same MSVC
# toolchain the host needs (the v8 crate has no GNU prebuilt on this machine).
#
#   pwsh -File fixtures/napi/build-addon.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $PSCommandPath))
$vsdev = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\Launch-VsDevShell.ps1'
if (Test-Path $vsdev) { & $vsdev -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null }

$env:CARGO_TARGET_DIR = "$env:USERPROFILE\.cargo\target-aetox"
Push-Location "$root\fixtures\napi\addon"
try {
  cargo +stable-x86_64-pc-windows-msvc build --release
} finally {
  Pop-Location
  Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
}

$dll = "$env:USERPROFILE\.cargo\target-aetox\release\hello_addon.dll"
if (-not (Test-Path $dll)) { throw "addon did not build: $dll" }
Copy-Item $dll "$root\fixtures\napi\hello.node" -Force
Write-Output "built $root\fixtures\napi\hello.node"
