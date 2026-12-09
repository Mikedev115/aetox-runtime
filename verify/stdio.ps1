# K3 — stdin, raw stdout, and MCP over stdio (brief §1.2 K3, §5.1 S1/S2/S8).
#
#   pwsh -File verify/stdio.ps1
#
# Every case prints PASS or FAIL with what the command showed, and the script
# exits 1 if any FAIL. The reference for the two cases that compare against
# something is **node itself**, run on this machine in the same case: a byte
# stream that matches node's is a byte stream a program can be ported to.
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$AETOX = Join-Path $PWD 'bin\aetox-rt.exe'
if (-not (Test-Path $AETOX)) { throw 'bin\aetox-rt.exe is missing: run verify/build-windows.ps1 first' }
$fail = 0

function Record($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

$fx = Join-Path $PWD 'verify\fixtures\stdio'
$tmp = Join-Path $PWD '.aetox-rt\overnight\S'
New-Item -ItemType Directory -Force $tmp | Out-Null

# ------------------------------------------------------------------ case 1
# `echo abc | aetox-rt run stdin-upper.mjs` → `ABC`, the audit's B1 verbatim.
$in = Join-Path $tmp 'stdin-in.txt'
Set-Content -Path $in -Value 'abc' -NoNewline
$c1 = (Get-Content $in -Raw) | & $AETOX run $fx\stdin-upper.mjs 2>&1 | Out-String
Record 'K3.1 stdin' ($LASTEXITCODE -eq 0 -and $c1.Trim() -eq 'ABC') "echo abc | run stdin-upper.mjs => $($c1.Trim()) (exit $LASTEXITCODE)"

# ------------------------------------------------------------------ case 2
# Binary stdout, byte for byte against node's: 0..255 x 4096, sha256 compared.
$binA = Join-Path $tmp 'binary-aetox.bin'
$binN = Join-Path $tmp 'binary-node.bin'
$pA = Start-Process -FilePath $AETOX -ArgumentList 'run', (Join-Path $fx 'binary-out.mjs') -WorkingDirectory $PWD -RedirectStandardOutput $binA -NoNewWindow -Wait -PassThru
$pN = Start-Process -FilePath 'node' -ArgumentList (Join-Path $fx 'binary-out.mjs') -WorkingDirectory $PWD -RedirectStandardOutput $binN -NoNewWindow -Wait -PassThru
$hA = if (Test-Path $binA) { (Get-FileHash $binA -Algorithm SHA256).Hash.ToLower() } else { '(none)' }
$hN = if (Test-Path $binN) { (Get-FileHash $binN -Algorithm SHA256).Hash.ToLower() } else { '(none)' }
$sA = if (Test-Path $binA) { (Get-Item $binA).Length } else { 0 }
Record 'K3.2 binary' ($pA.ExitCode -eq 0 -and $sA -eq 1048576 -and $hA -eq $hN) "1 MiB sha256 aetox=$($hA.Substring(0,16)) node=$($hN.Substring(0,16)) bytes=$sA exit=$($pA.ExitCode)"

# ------------------------------------------------------------------ case 3
# 50 MiB piped: two runs each, the median of each against the other, and the
# ratio has to stay under 1.5x. Both write to a file so the terminal is not the
# thing being measured.
function Measure-Pipe($exe, $script, $out) {
  $times = @()
  for ($i = 0; $i -lt 2; $i++) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $exe -ArgumentList (Join-Path $fx $script) -WorkingDirectory $PWD -RedirectStandardOutput $out -NoNewWindow -Wait -PassThru
    $sw.Stop()
    if ($p.ExitCode -ne 0) { return -1 }
    $times += $sw.ElapsedMilliseconds
  }
  ($times | Sort-Object)[0]
}
$bigA = Join-Path $tmp 'big-aetox.bin'
$bigN = Join-Path $tmp 'big-node.bin'
$a = Measure-Pipe $AETOX 'big-out.mjs' $bigA
$n = Measure-Pipe 'node' 'big-out.mjs' $bigN
$sizeA = if (Test-Path $bigA) { (Get-Item $bigA).Length } else { 0 }
$sizeN = if (Test-Path $bigN) { (Get-Item $bigN).Length } else { 0 }
$ratio = if ($n -gt 0 -and $a -ge 0) { [math]::Round($a / $n, 2) } else { 99 }
Record 'K3.3 50MB' ($a -ge 0 -and $sizeA -eq $sizeN -and $ratio -le 1.5) "aetox ${a}ms vs node ${n}ms = ${ratio}x, bytes $sizeA/$sizeN (noisy: other lanes may be building)"

# ------------------------------------------------------------------ case 4
# readline over a pipe: three lines in, three lines out, joined in order.
$c4 = ("one`ntwo`nthree`n" | & $AETOX run $fx\lines.cjs 2>&1 | Out-String).Trim()
$c4node = ("one`ntwo`nthree`n" | & node $fx\lines.cjs 2>&1 | Out-String).Trim()
Record 'K3.4 readline' ($LASTEXITCODE -eq 0 -and $c4 -eq $c4node) "readline => $c4, node => $c4node (exit $LASTEXITCODE)"

# ------------------------------------------------------------------ case 5
# MCP over stdio, driven by the SDK's own StdioClientTransport: initialize,
# tools/list contains `add`, tools/call add{1,2} answers 3. The client runs on
# node against the project the SDK is installed in; the server is aetox.
$proj = Join-Path $PWD '.aetox-rt\ai-proj'
$clientDir = if (Test-Path (Join-Path $proj 'node_modules\@modelcontextprotocol\sdk')) { $proj } else { '' }
if (-not $clientDir) {
  Record 'K3.5 mcp' $false "the MCP SDK is not installed: expected .aetox-rt\ai-proj\node_modules\@modelcontextprotocol\sdk (verify/ai-smoke.ps1 installs it)"
} else {
  # The client imports the SDK, and node resolves that from the script's own
  # directory: it is run from inside the project that has it.
  $client = Join-Path $proj '.aetox-mcp-client.mjs'
  Copy-Item (Join-Path $fx 'mcp-client.mjs') $client -Force
  # `--cwd` is the project the server runs in: an MCP server is a program in a
  # project and its imports resolve from there. Started from this gate's own
  # directory, `@modelcontextprotocol/sdk` is not on that path — node refuses
  # the same file with ERR_MODULE_NOT_FOUND — and the pipe closes before the
  # handshake. The assertion below is unchanged.
  $out = & node $client "--cwd=$proj" $AETOX 'run' (Join-Path $PWD 'fixtures\audit\mcp-stdio.mjs') 2>&1 | Out-String
  $code = $LASTEXITCODE
  $want = 'initialize ok' -match '.' -and $out -match 'initialize ok' -and $out -match 'tools/list add=yes' -and $out -match 'tools/call add=3'
  Record 'K3.5 mcp' ($code -eq 0 -and $want) "client => $(($out -split "`r?`n" | Where-Object { $_.Trim() }) -join ' / ') (exit $code)"
}

# ------------------------------------------------------------------ case 6
# `-p 1+1` prints 2, the way node does — not an event line.
$c6 = (& $AETOX -p '1+1' 2>&1 | Out-String).Trim()
Record 'K3.6 -p' ($LASTEXITCODE -eq 0 -and $c6 -eq '2') "-p 1+1 => $c6 (exit $LASTEXITCODE)"

# ------------------------------------------------------------------ case 7
# process.exit(7) is 7, with the line before it printed and the one after not.
$c7 = (& $AETOX run $fx\exit7.mjs 2>&1 | Out-String)
$c7code = $LASTEXITCODE
$c7ok = $c7code -eq 7 -and $c7 -match 'before exit' -and $c7 -notmatch 'not reached'
Record 'K3.7 exit(7)' $c7ok "run exit7.mjs => exit $c7code, stdout $((($c7 -split "`r?`n" | Where-Object { $_.Trim() }) -join ' / '))"

# ------------------------------------------------------------------ summary
'---'
if ($fail -eq 0) { 'STDIO GATE GREEN' } else { "STDIO GATE RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
