# CPU profile of aetox-rt serving the node:http hello fixture under load.
#
#   pwsh -File verify/bench/http-profile.ps1
#   pwsh -File verify/bench/http-profile.ps1 -Rtd bin\aetox-rt.exe -Seconds 5
#
# Starts aetox-rt with --inspect on a free CDP port, waits for both the HTTP
# fixture port and /json/list, then runs verify/fixtures/http/profile-client.mjs
# under system node. Output is teed to .aetox-rt\tmp\http-profile.log and the
# profile to .aetox-rt\bench\http.cpuprofile.
param(
  [string]$Rtd = "",
  [int]$Seconds = 5
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Rtd) { $Rtd = Join-Path $root 'bin\aetox-rt.exe' }
$bench = Join-Path $root '.aetox-rt\bench'
$profileDir = Join-Path $bench 'http-profile'
$tmp = Join-Path $root '.aetox-rt\tmp'
$log = Join-Path $tmp 'http-profile.log'
$srvOut = Join-Path $profileDir 'srv.out'
$srvErr = Join-Path $profileDir 'srv.err'
$server = Join-Path $root 'verify\fixtures\http\server.mjs'
$client = Join-Path $root 'verify\fixtures\http\profile-client.mjs'

New-Item -ItemType Directory -Force $bench, $profileDir, $tmp | Out-Null

if (-not (Test-Path $Rtd)) { Write-Host "FAIL: aetox-rt missing at $Rtd"; exit 1 }
if (-not (Test-Path $client)) { Write-Host "FAIL: profile client missing at $client"; exit 1 }

function Get-FreePort {
  $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $l.Start(); $p = ([System.Net.IPEndPoint]$l.LocalEndpoint).Port; $l.Stop(); $p
}

$cdpPort = Get-FreePort
$httpPort = Get-FreePort
while ($httpPort -eq $cdpPort) { $httpPort = Get-FreePort }

function Show-ErrAndExit([int]$code) {
  $tail = Get-Content $srvErr -Raw -ErrorAction SilentlyContinue
  if ($tail) { Write-Host "--- srv.err ---`n$tail" }
  exit $code
}

$srv = $null
$exitCode = 0
try {
  Remove-Item $srvOut, $srvErr -ErrorAction SilentlyContinue
  $argv = @(
    "--inspect=127.0.0.1:$cdpPort",
    'run', '--json', '--allow-net=127.0.0.1', '--allow-fs=.', '--timeout=120s',
    'verify\fixtures\http\server.mjs', "$httpPort"
  )
  Write-Host "starting $Rtd --inspect=127.0.0.1:$cdpPort http port $httpPort"
  $srv = Start-Process -FilePath $Rtd -ArgumentList $argv -WorkingDirectory $root -PassThru -NoNewWindow `
    -RedirectStandardOutput $srvOut -RedirectStandardError $srvErr

  # 1. HTTP fixture port accepts connections.
  $ok = $false
  $until = (Get-Date).AddSeconds(20)
  while ((Get-Date) -lt $until) {
    if ($srv.HasExited) { Write-Host "FAIL: aetox-rt exited $($srv.ExitCode) before http port opened"; Show-ErrAndExit 1 }
    try {
      $c = [System.Net.Sockets.TcpClient]::new()
      $t = $c.ConnectAsync('127.0.0.1', $httpPort)
      $connected = $t.Wait(300)
      $c.Close()
      if ($connected) { $ok = $true; break }
    } catch { }
    Start-Sleep -Milliseconds 50
  }
  if (-not $ok) { Write-Host "FAIL: http port $httpPort never accepted connections in 20s"; Show-ErrAndExit 1 }

  # 2. CDP /json/list returns a JSON list with a target.
  $ok = $false
  $until = (Get-Date).AddSeconds(20)
  while ((Get-Date) -lt $until) {
    if ($srv.HasExited) { Write-Host "FAIL: aetox-rt exited $($srv.ExitCode) before CDP list"; Show-ErrAndExit 1 }
    try {
      $resp = Invoke-WebRequest -Uri "http://127.0.0.1:$cdpPort/json/list" -UseBasicParsing -TimeoutSec 2
      $parsed = $resp.Content | ConvertFrom-Json
      if ($null -ne $parsed -and @($parsed).Count -gt 0) {
        $ws = @($parsed) | Where-Object { $_.webSocketDebuggerUrl } | Select-Object -First 1
        if ($ws) { $ok = $true; break }
      }
    } catch { }
    Start-Sleep -Milliseconds 100
  }
  if (-not $ok) { Write-Host "FAIL: CDP /json/list on port $cdpPort did not return a target in 20s"; Show-ErrAndExit 1 }

  Push-Location $root
  try {
    & node 'verify/fixtures/http/profile-client.mjs' $cdpPort $httpPort $Seconds 2>&1 |
      Tee-Object -FilePath $log
    $exitCode = $LASTEXITCODE
  } finally {
    Pop-Location
  }
  if ($exitCode -ne 0) { Write-Host "FAIL: profile-client exited $exitCode" }
} finally {
  if ($srv -and -not $srv.HasExited) {
    $srv.Kill()
    $srv.WaitForExit()
  }
}
exit $exitCode
