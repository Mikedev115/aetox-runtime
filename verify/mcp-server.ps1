# K14 — the runtime's own MCP server, `aetox-rt mcp`, exposing `run_js` per
# docs/A1-TOOL-CONTRACT.md §1 (brief §1.2 K14, §7.3 D3).
#
#   pwsh -File verify/mcp-server.ps1
#
# The client is the MCP SDK's own `StdioClientTransport`, the same one
# verify/stdio.ps1 drives a job's server with: if a real client can list
# `run_js` and call it, an agent can. This file holds the final assertions ahead
# of the command they test; lane D makes it pass, and it reports FAIL with the
# reason until then rather than being absent.
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$AETOX = Join-Path $PWD 'bin\aetox-rt.exe'
if (-not (Test-Path $AETOX)) { throw 'bin\aetox-rt.exe is missing: run verify/build-windows.ps1 first' }
$fail = 0

function Record($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

$fx = Join-Path $PWD 'verify\fixtures\stdio'
$proj = Join-Path $PWD '.aetox-rt\ai-proj'
if (-not (Test-Path (Join-Path $proj 'node_modules\@modelcontextprotocol\sdk'))) {
  Record 'K14' $false "the MCP SDK is not installed: expected .aetox-rt\ai-proj\node_modules\@modelcontextprotocol\sdk"
  '---'
  "MCP SERVER GATE RED: $fail case(s) failed"
  exit 1
}

# ------------------------------------------------------------------ case 1
# The command exists and speaks the protocol.
$probe = & $AETOX mcp --help 2>&1 | Out-String
$hasVerb = $LASTEXITCODE -eq 0 -and $probe -match 'run_js'
Record 'K14.1 verb' $hasVerb "aetox-rt mcp --help => $(($probe -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 1))"

# ------------------------------------------------------------------ case 2
# A real client lists `run_js` and runs `console.log(1+1)` through it.
Copy-Item (Join-Path $fx 'mcp-runjs-client.mjs') (Join-Path $proj '.aetox-mcp-runjs-client.mjs') -Force
$out = & node (Join-Path $proj '.aetox-mcp-runjs-client.mjs') $AETOX 'mcp' 2>&1 | Out-String
$code = $LASTEXITCODE
$ok = $out -match 'initialize ok' -and $out -match 'tools/list run_js=yes' -and $out -match 'run_js stdout=2'
Record 'K14.2 run_js' ($code -eq 0 -and $ok) "client => $(($out -split "`r?`n" | Where-Object { $_.Trim() }) -join ' / ') (exit $code)"

'---'
if ($fail -eq 0) { 'MCP SERVER GATE GREEN' } else { "MCP SERVER GATE RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
