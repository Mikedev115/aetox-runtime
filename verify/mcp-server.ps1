# K14 — the MCP server over stdio: `initialize`, `tools/list` contains `add`,
# `tools/call add {a:1,b:2}` answers `3`.
#
#   pwsh -File verify/mcp-server.ps1
#
# The server is the fixture `fixtures/audit/mcp-stdio.mjs`, copied into the
# seven-dependency project `.aetox-rt/ai-proj` and run there, because an ES
# module resolves `@modelcontextprotocol/sdk` from the directory it lives in.
# The client is `verify/fixtures/mcp/client.mjs`, run by node with the same
# project as its cwd, using the SDK's own StdioClientTransport.
#
# Needs `.aetox-rt/ai-proj/node_modules/@modelcontextprotocol/sdk`: fill it with
#   pwsh -File verify/ai-smoke.ps1 -InstallOnly
# Prints PASS or FAIL and exits 1 on FAIL.
param()
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$Aetox = (Resolve-Path (Join-Path $PWD 'bin\aetox-rt.exe')).Path
$proj = Join-Path $PWD '.aetox-rt\ai-proj'
$fail = 0

function Case($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

$sdk = Join-Path $proj 'node_modules\@modelcontextprotocol\sdk'
if (-not (Test-Path $sdk)) {
  Case 'K14.sdk' $false "the MCP SDK is not installed in $proj (run: pwsh -File verify/ai-smoke.ps1 -InstallOnly)"
  '---'
  'MCP RED: 1 case failed'
  exit 1
}

# The server file has to live where node_modules resolves from, which is the
# project directory: a copy, not a link, so the fixture stays the source.
$server = Join-Path $proj 'mcp-stdio.mjs'
Copy-Item (Join-Path $PWD 'fixtures\audit\mcp-stdio.mjs') $server -Force
# The client imports the SDK too, so it is run from the same project directory
# for the same reason: an ES module resolves its imports from where it lives.
$client = Join-Path $proj 'mcp-client.mjs'
Copy-Item (Join-Path $PWD 'verify\fixtures\mcp\client.mjs') $client -Force

$env:AETOX_RT = $Aetox
$env:AETOX_SERVER = $server
Push-Location $proj
try {
  $out = & node $client 2>&1 | Out-String
  $code = $LASTEXITCODE
} finally {
  Pop-Location
  Remove-Item Env:AETOX_RT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_SERVER -ErrorAction SilentlyContinue
}
$lines = ($out -split "`r?`n" | Where-Object { $_.Trim() })
Case 'K14.mcp' ($code -eq 0 -and $out -match 'MCP OK') ($lines -join ' | ')
if ($code -ne 0) { $out }

'---'
if ($fail -eq 0) { 'MCP GREEN' } else { "MCP RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
