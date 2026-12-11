# WebSocket roundtrip, both directions, on both runtimes.
#
#   pwsh -File verify\web-platform.ps1            # the websocket pairs only
#   pwsh -File verify\web-platform.ps1 -All       # plus the webstreams proofs
#
# Each case starts one side as a process, waits for the line it prints when it
# is listening (not a sleep: a busy port is the failure this avoids), runs the
# other side, and prints both outputs. The server is always stopped by the
# handle it was started with, never by name.
param(
  [string]$Exe = "$PSScriptRoot\..\bin\aetox-rt.exe",
  [switch]$All
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$script:failures = 0

function Get-FreePort {
  $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $l.Start()
  $p = $l.LocalEndpoint.Port
  $l.Stop()
  return $p
}

function Show-Lines($path, $tag) {
  if (-not (Test-Path $path)) { return }
  Get-Content $path | ForEach-Object {
    if ($_ -match '"ev":"out".*"text":"(.*)"\}') { "$tag $($matches[1])" }
    elseif ($_ -match '"ev":"err".*"text":"(.*)"\}') { "$tag [err] $($matches[1])" }
    elseif ($_ -match '"ev":"job\.(result|error|killed)".*') { "$tag $($matches[0])" }
  }
}

# One case: <who serves> against <who connects>.
function Invoke-Pair($serverName, $clientName) {
  $port = Get-FreePort
  $out = Join-Path $env:TEMP "ws-$serverName.out"
  $err = Join-Path $env:TEMP "ws-$serverName.err"
  Remove-Item $out, $err -ErrorAction SilentlyContinue
  $sargs = @()
  if ($serverName -eq 'aetox') {
    $sargs = @('run', '--json', '--allow-net=127.0.0.1', 'fixtures/ws/roundtrip.mjs', 'server', "$port")
    $proc = Start-Process -FilePath $Exe -ArgumentList $sargs -WorkingDirectory $root -RedirectStandardOutput $out -RedirectStandardError $err -PassThru
  } else {
    $proc = Start-Process -FilePath 'node' -ArgumentList @('fixtures/ws/roundtrip.mjs', 'server', "$port") -WorkingDirectory $root -RedirectStandardOutput $out -RedirectStandardError $err -PassThru
  }
  # Listening is a line in the log, not a guessed delay.
  $deadline = (Get-Date).AddSeconds(20)
  $ready = $false
  while ((Get-Date) -lt $deadline) {
    if ((Test-Path $out) -and (Select-String -Path $out -Pattern 'listening' -Quiet)) { $ready = $true; break }
    if ($proc.HasExited) { break }
    Start-Sleep -Milliseconds 100
  }
  "=== $serverName server / $clientName client (port $port) ==="
  if (-not $ready) {
    "FAILED the $serverName server never started listening"
    Show-Lines $out $serverName
    Show-Lines $err $serverName
    if (-not $proc.HasExited) { $proc.Kill() }
    $script:failures++
    return
  }
  if ($clientName -eq 'aetox') {
    & $Exe run --json --allow-net=127.0.0.1 fixtures/ws/roundtrip.mjs client "$port" 2>&1 |
      ForEach-Object { if ($_ -match '"ev":"out".*"text":"(.*)"\}') { "client $($matches[1])" } elseif ($_ -match '"ev":"(job\.error|job\.killed)".*') { "client $($matches[0])" } }
    $code = $LASTEXITCODE
  } else {
    $cout = Join-Path $env:TEMP "ws-$clientName-client.out"
    Remove-Item $cout -ErrorAction SilentlyContinue
    $cproc = Start-Process -FilePath 'node' -ArgumentList @('fixtures/ws/roundtrip.mjs', 'client', "$port") -WorkingDirectory $root -RedirectStandardOutput $cout -RedirectStandardError (Join-Path $env:TEMP 'ws-client.err') -PassThru -Wait
    Get-Content $cout | ForEach-Object { "client $_" }
    $code = $cproc.ExitCode
  }
  Start-Sleep -Milliseconds 500
  if (-not $proc.HasExited) { $proc.Kill() }
  Start-Sleep -Milliseconds 200
  Show-Lines $out $serverName
  if ($code -ne 0) { "FAILED the client exited $code"; $script:failures++ }
  if (Test-Path $err) {
    Get-Content $err | Where-Object { $_ -match 'FAILED' } | ForEach-Object { "$serverName [err] $_"; $script:failures++ }
  }
}

Push-Location $root
try {
  Invoke-Pair 'aetox' 'node'
  Invoke-Pair 'node' 'aetox'

  if ($All) {
    "=== webstreams: the same lines on both runtimes ==="
    $nodeOut = Join-Path $env:TEMP 'basic-node.txt'
    $rtOut = Join-Path $env:TEMP 'basic-rt.txt'
    node fixtures/webstreams/basic.mjs > $nodeOut 2>&1
    & $Exe run fixtures/webstreams/basic.mjs 2>&1 |
      ForEach-Object { if ($_ -match '"ev":"out".*"text":"(.*)"\}') { $matches[1] } } > $rtOut
    $diff = Compare-Object (Get-Content $nodeOut) (Get-Content $rtOut)
    if ($diff) { "FAILED basic.mjs differs:"; $diff | Format-Table | Out-String; $script:failures++ }
    else { "ok basic.mjs: $((Get-Content $rtOut).Count) lines identical on node and aetox-rt" }

    "=== webstreams: 100 MiB read as a stream ==="
    & $Exe run --allow-net=127.0.0.1 --allow-run=node --max-heap=512MB --timeout=180s fixtures/webstreams/fetch-stream.mjs 2>&1 |
      ForEach-Object { if ($_ -match '"ev":"out".*"text":"(.*)"\}') { "aetox-rt $($matches[1])" } elseif ($_ -match '"ev":"job\.(error|killed)".*') { "aetox-rt $($matches[0])" } }
    if ($LASTEXITCODE -ne 0) { "FAILED fetch-stream exited $LASTEXITCODE"; $script:failures++ }

    "=== node surface still 42 lines ==="
    $surface = & $Exe run fixtures/nodecompat/surface.mjs 2>&1
    $okLines = ($surface | Select-String -Pattern '"text":"ok \d+' -AllMatches).Count
    "aetox-rt surface.mjs: $okLines ok lines"
    if ($okLines -ne 42) { "FAILED surface.mjs is not 42 ok lines"; $script:failures++ }
  }
} finally {
  Pop-Location
}

if ($script:failures -gt 0) { "FAILURES: $($script:failures)"; exit 1 }
"all cases passed"
