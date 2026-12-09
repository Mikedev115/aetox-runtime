# Wire compatibility, both directions, against a real node:
#
#   pwsh -File verify/net-wire.ps1
#
# (a) this runtime's server, node's fetch      -> hey
# (b) node's server, this runtime's client     -> node
# (c) node's fetch POST, chunked and not       -> this runtime decodes both
#
# Every case prints one line per fact; exit 1 when a fact is wrong.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$repo = (Get-Location).Path
$Aetox = Join-Path $repo 'bin\aetox-rt.exe'
$tmp = Join-Path $repo '.aetox-rt\tmp\wire'
New-Item -ItemType Directory -Force $tmp | Out-Null
$fail = 0

function Expect($name, $got, $want) {
  if ("$got".Trim() -eq "$want") {
    Write-Output "ok   $name = $got"
  } else {
    Write-Output "FAIL $name = '$got' (want '$want')"
    $script:fail++
  }
}

function Wait-Port([string]$path, $proc) {
  for ($i = 0; $i -lt 300; $i++) {
    Start-Sleep -Milliseconds 50
    if (Test-Path $path) {
      $m = Select-String -Path $path -Pattern 'PORT (\d+)' | Select-Object -First 1
      if ($m) { return [int]$m.Matches[0].Groups[1].Value }
    }
    if ($proc.HasExited) { break }
  }
  return 0
}

# ---- (a) this runtime serves, node fetches --------------------------------
$out = Join-Path $tmp 'ours.out'
$err = Join-Path $tmp 'ours.err'
Remove-Item $out, $err -ErrorAction SilentlyContinue
$p = Start-Process -FilePath $Aetox `
  -ArgumentList @('run', '--allow-net=127.0.0.1', '--allow-fs=.', 'fixtures/net/serve.mjs') `
  -RedirectStandardOutput $out -RedirectStandardError $err -PassThru -WindowStyle Hidden
$port = Wait-Port $out $p
Expect 'aetox server port' ($port -gt 0) 'True'
if ($port -le 0) {
  Write-Output '--- server stdout ---'
  if (Test-Path $out) { Get-Content $out }
  if (Test-Path $err) { Get-Content $err }
  exit 1
}

$fetch = "fetch('http://127.0.0.1:$port/hey').then(r => r.text()).then(t => console.log(t))"
$got = & node -e $fetch
Expect '(a) node fetch <- aetox server' $got 'hey'

$post = "fetch('http://127.0.0.1:$port/echo', {method: 'POST', body: 'plain body'})" +
  ".then(r => r.text()).then(t => console.log(t))"
Expect '(c) node fetch POST (content-length)' (& node -e $post) 'plain body'

$chunked = "const b = new ReadableStream({start(c) { c.enqueue(new TextEncoder().encode('chunked body')); c.close(); }});" +
  "fetch('http://127.0.0.1:$port/echo', {method: 'POST', body: b, duplex: 'half'})" +
  ".then(r => r.text()).then(t => console.log(t))"
Expect '(c) node fetch POST (chunked) body' (& node -e $chunked) 'chunked body'

$te = "const b = new ReadableStream({start(c) { c.enqueue(new TextEncoder().encode('chunked body')); c.close(); }});" +
  "fetch('http://127.0.0.1:$port/echo', {method: 'POST', body: b, duplex: 'half'})" +
  ".then(r => console.log(r.headers.get('x-request-transfer-encoding')))"
Expect '(c) aetox saw transfer-encoding' (& node -e $te) 'chunked'

try { $p.Kill() } catch { }

# ---- (b) node serves, this runtime fetches --------------------------------
$srv = Join-Path $tmp 'node-server.cjs'
@'
const http = require('http');
const s = http.createServer((q, r) => r.end('node'));
s.listen(0, '127.0.0.1', () => console.log('PORT ' + s.address().port));
setTimeout(() => { s.close(() => process.exit(0)); }, 20000);
'@ | Set-Content -LiteralPath $srv -Encoding utf8
$nout = Join-Path $tmp 'node.out'
$nerr = Join-Path $tmp 'node.err'
Remove-Item $nout, $nerr -ErrorAction SilentlyContinue
$np = Start-Process -FilePath node -ArgumentList @($srv) `
  -RedirectStandardOutput $nout -RedirectStandardError $nerr -PassThru -WindowStyle Hidden
$nport = Wait-Port $nout $np
Expect 'node server port' ($nport -gt 0) 'True'
if ($nport -gt 0) {
  $ours = & $Aetox run --json --allow-net=127.0.0.1 'fixtures/net/client.mjs' $nport
  $body = @($ours | Where-Object { $_ -match '"text":"BODY ' }) -replace '.*"text":"BODY ', '' -replace '".*', ''
  $status = @($ours | Where-Object { $_ -match '"text":"STATUS ' }) -replace '.*"text":"STATUS ', '' -replace '".*', ''
  Expect '(b) aetox client <- node server status' $status '200'
  Expect '(b) aetox client <- node server body' $body 'node'
}
try { $np.Kill() } catch { }

# The our-server half of (b): a whole POST round trip was already covered by
# fixtures/net/http-roundtrip.mjs inside our own process.
Write-Output ''
if ($fail -gt 0) {
  Write-Output "net-wire FAILED $fail"
  exit 1
}
Write-Output 'net-wire ok'
