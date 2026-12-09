# TLS wire compatibility, both directions, against a real node:
#
#   pwsh -File verify/tls-wire.ps1
#
# (a) this runtime's https server, node's https client -> hey
# (b) node's https server, this runtime's https client -> hey
#
# Both sides verify the chain from fixtures/tls/ca.pem: a handshake that only
# works because someone turned verification off would prove nothing.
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

# ---- (a) this runtime serves TLS, node fetches ----------------------------
$out = Join-Path $tmp 'tls-ours.out'
$err = Join-Path $tmp 'tls-ours.err'
Remove-Item $out, $err -ErrorAction SilentlyContinue
$p = Start-Process -FilePath $Aetox `
  -ArgumentList @('run', '--allow-net=127.0.0.1', '--allow-fs=.', 'fixtures/tls/serve.mjs') `
  -RedirectStandardOutput $out -RedirectStandardError $err -PassThru -WindowStyle Hidden
$port = Wait-Port $out $p
Expect 'aetox https server port' ($port -gt 0) 'True'
if ($port -le 0) {
  Write-Output '--- server stdout ---'
  if (Test-Path $out) { Get-Content $out }
  if (Test-Path $err) { Get-Content $err }
  exit 1
}

$fetch = "const https=require('https');const fs=require('fs');" +
  "https.get({host:'127.0.0.1',port:$port,path:'/hey',ca:fs.readFileSync('fixtures/tls/ca.pem')},r=>{" +
  "const c=[];r.on('data',d=>c.push(d));r.on('end',()=>console.log(Buffer.concat(c).toString()))}).on('error',e=>{console.log('ERROR '+e.message);process.exitCode=1})"
Expect '(a) node https client <- aetox server' (& node -e $fetch) 'hey'

$post = "const https=require('https');const fs=require('fs');" +
  "const req=https.request({host:'127.0.0.1',port:$port,path:'/echo',method:'POST',ca:fs.readFileSync('fixtures/tls/ca.pem')},r=>{" +
  "const c=[];r.on('data',d=>c.push(d));r.on('end',()=>console.log(Buffer.concat(c).toString()))});" +
  "req.on('error',e=>{console.log('ERROR '+e.message);process.exitCode=1});req.end('posted over tls')"
Expect '(a) node https POST body' (& node -e $post) 'posted over tls'

try { $p.Kill() } catch { }

# ---- (b) node serves TLS, this runtime fetches ----------------------------
$srv = Join-Path $tmp 'node-tls-server.cjs'
@'
const https = require('https');
const fs = require('fs');
const s = https.createServer(
  {
    cert: fs.readFileSync('fixtures/tls/cert.pem'),
    key: fs.readFileSync('fixtures/tls/key.pem'),
  },
  (q, r) => {
    if (q.url === '/echo') {
      const c = [];
      q.on('data', (d) => c.push(d));
      q.on('end', () => r.end(Buffer.concat(c)));
      return;
    }
    r.end('node-tls');
  }
);
s.listen(0, '127.0.0.1', () => console.log('PORT ' + s.address().port));
setTimeout(() => { s.close(() => process.exit(0)); }, 20000);
'@ | Set-Content -LiteralPath $srv -Encoding utf8
$nout = Join-Path $tmp 'tls-node.out'
$nerr = Join-Path $tmp 'tls-node.err'
Remove-Item $nout, $nerr -ErrorAction SilentlyContinue
$np = Start-Process -FilePath node -ArgumentList @($srv) `
  -RedirectStandardOutput $nout -RedirectStandardError $nerr -PassThru -WindowStyle Hidden
$nport = Wait-Port $nout $np
Expect 'node https server port' ($nport -gt 0) 'True'
if ($nport -gt 0) {
  $ours = & $Aetox run --json --allow-net=127.0.0.1 --allow-fs=. 'fixtures/tls/client.mjs' $nport
  $status = @($ours | Where-Object { $_ -match '"text":"STATUS ' }) -replace '.*"text":"STATUS ', '' -replace '".*', ''
  $body = @($ours | Where-Object { $_ -match '"text":"BODY ' }) -replace '.*"text":"BODY ', '' -replace '".*', ''
  Expect '(b) aetox https client <- node server status' $status '200'
  Expect '(b) aetox https client <- node server body' $body 'node-tls'
}
try { $np.Kill() } catch { }

Write-Output ''
if ($fail -gt 0) {
  Write-Output "tls-wire FAILED $fail"
  exit 1
}
Write-Output 'tls-wire ok'
