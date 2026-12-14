# Builds aetox-rt (V8 over MSVC) on native Windows, with its esbuild sidecar.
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

# Any edition with the C++ tools (BuildTools, Community, Professional,
# Enterprise): vswhere is the installer's own answer to where it put them, so
# no edition's path is assumed.
if (-not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
  $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  $vsroot = if (Test-Path $vswhere) {
    & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  }
  $vsdev = if ($vsroot) { Join-Path $vsroot 'Common7\Tools\Launch-VsDevShell.ps1' }
  if ($vsdev -and (Test-Path $vsdev)) { & $vsdev -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null }
}
if (-not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
  throw 'link.exe not found: install Visual Studio Build Tools with the C++ workload, or run from a VS developer shell.'
}

$env:CARGO_TARGET_DIR = $TargetDir
Push-Location "$root\rust"
try {
  # Two passes: the first binary can build the prelude's startup blob, and the
  # second compiles that blob in. A one-file run has no second job to amortise
  # a blob built in the process, so job 1 pays the prelude's compile without it.
  cargo +stable-x86_64-pc-windows-msvc build --release
  if ($LASTEXITCODE -ne 0) { throw 'cargo build (bootstrap) failed' }
  New-Item -ItemType Directory -Force "$root\rust\assets" | Out-Null
  & "$TargetDir\release\aetox-rt.exe" --make-snapshot "$root\rust\assets\prelude.snapshot"
  if ($LASTEXITCODE -ne 0) { throw 'aetox-rt --make-snapshot failed' }
  cargo +stable-x86_64-pc-windows-msvc build --release --features embedded-snapshot
  if ($LASTEXITCODE -ne 0) { throw 'cargo build (embedded snapshot) failed' }
} finally {
  Pop-Location
  Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
}

New-Item -ItemType Directory -Force "$root\target\release" | Out-Null
# One binary is both the front door and the host. A stale aetox-rtd beside the
# tools would be found first and run the old host, so it goes.
Remove-Item "$root\target\release\aetox-rtd.exe" -ErrorAction SilentlyContinue
Copy-Item "$TargetDir\release\aetox-rt.exe" "$root\target\release\aetox-rt.exe" -Force
Copy-Item "$TargetDir\release\aetox-rt.exe" "$root\bin\aetox-rt.exe" -Force

# The esbuild sidecar the bundler drives, beside the binary as the release
# archive has it (fetched once into the user cache, sha512-checked).
$esbuild = & "$root\bin\aetox-rt.exe" --esbuild-path
if ($LASTEXITCODE -ne 0) { throw 'aetox-rt --esbuild-path failed' }
# A second build finds the sidecar already beside the binary and answers with
# that path; copying it onto itself is an error, not a no-op.
$sidecar = Join-Path $root 'bin\esbuild.exe'
if ($esbuild -ne $sidecar) { Copy-Item $esbuild $sidecar -Force }

& "$root\bin\aetox-rt.exe" version
