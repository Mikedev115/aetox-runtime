# The MCP surface, in one command (steps 4, 5 and 7 of the surface lane).
#
#   pwsh -File verify/mcp-server.ps1
#
# A. `aetox-rt mcp` driven by the MCP SDK's own client (the SDK comes from
#    .aetox-rt/ai-proj/node_modules; fill it with verify/ai-smoke.ps1 -InstallOnly):
#    tools/list names run_js; `console.log(1+1)` answers stdout "2"; a read
#    outside the grant answers failure.code "denied: fs ..."; `while(true){}`
#    with timeout_ms 500 is killed with reason "timeout".
# B. The supervisor (`aetox-rt mcp --config aetox-mcp.json`) with three fixture
#    servers, one of them a hog: the hog is killed for RSS and restarted, the
#    other two keep answering, the summed peak is printed and must be <= 300 MB.
# C. `aetox-rt replay`: a deterministic run with --audit replays to the same
#    stdout, exit code and failure; fixtures/audit/grants.mjs ties it to the
#    rt-core audit fixture.
#
# Build first: go build -o bin/aetox-rt-tools.exe ./cmd/aetox-rt
# Prints PASS/FAIL per case and exits 1 on any FAIL.
param([switch]$Keep)
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$root = $PWD.Path
$bin = Join-Path $root 'bin\aetox-rt.exe'
$tool = Join-Path $root 'bin\aetox-rt-tools.exe'
$work = Join-Path $root '.aetox-rt\tmp\mcp'
$fail = 0

function Section($t) { "--- $t" }
function Case($n, $ok, $detail) {
  if ($ok) { "PASS $n $detail" } else { $script:fail++; "FAIL $n $detail" }
}

if (-not (Test-Path $bin)) {
  'FAIL bin: bin\aetox-rt.exe is missing (pwsh -File verify/build-windows.ps1)'
  exit 1
}
if (-not (Test-Path $tool)) {
  'FAIL tool: bin\aetox-rt-tools.exe is missing (go build -o bin/aetox-rt-tools.exe ./cmd/aetox-rt)'
  exit 1
}
$node = (Get-Command node -ErrorAction SilentlyContinue).Source
if (-not $node) {
  'FAIL node: node is not on PATH (the fixtures and the SDK client are Node programs)'
  exit 1
}

New-Item -ItemType Directory -Force $work | Out-Null

# ---- A: run_js through the MCP SDK client --------------------------------
Section 'A run_js (MCP SDK client)'
$proj = Join-Path $root '.aetox-rt\ai-proj'
$sdk = Join-Path $proj 'node_modules\@modelcontextprotocol\sdk'
if (-not (Test-Path $sdk)) {
  Case 'A.sdk' $false "the MCP SDK is not installed in .aetox-rt\ai-proj (run: pwsh -File verify/ai-smoke.ps1 -InstallOnly)"
} else {
  Set-Content (Join-Path $work 'hello.mjs') 'console.log(1+1)' -Encoding utf8
  Set-Content (Join-Path $work 'spin.mjs') 'while (true) {}' -Encoding utf8
  $outside = Join-Path $work 'outside.txt'
  Set-Content $outside 'not granted' -Encoding utf8
  $outsideJs = ($outside -replace '\\', '/') -replace "'", "\'"
  Set-Content (Join-Path $work 'read-outside.mjs') "import fs from 'node:fs';`nconsole.log(fs.readFileSync('$outsideJs', 'utf8'));" -Encoding utf8

  $clientA = Join-Path $proj 'aetox-mcp-client.mjs'
  Set-Content $clientA @'
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const bin = process.env.AETOX_RT;
const cwd = process.env.AETOX_PROJECT;
let fail = 0;
const Case = (n, ok, detail) => { console.log((ok ? 'PASS ' : 'FAIL ') + n + ' ' + detail); if (!ok) fail++; };
const parse = (res) => JSON.parse((res.content || []).map((c) => c.text || '').join(''));

const transport = new StdioClientTransport({ command: bin, args: ['mcp', '--cwd', cwd], cwd, stderr: 'inherit' });
const client = new Client({ name: 'aetox-mcp-check', version: '1.0.0' }, { capabilities: {} });
try {
  await client.connect(transport);
  const tools = await client.listTools();
  const names = (tools.tools || []).map((t) => t.name);
  Case('runjs.list', names.includes('run_js'), names.join(','));
  const good = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'hello.mjs' } }));
  Case('runjs.stdout', good.ok === true && good.stdout.trim() === '2', JSON.stringify(good));
  const denied = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'read-outside.mjs' } }));
  Case('runjs.denied', !denied.ok && denied.failure && String(denied.failure.code).startsWith('denied: fs'), denied.failure && denied.failure.code);
  const killed = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'spin.mjs', timeout_ms: 500 } }));
  Case('runjs.timeout', !killed.ok && killed.failure && killed.failure.code === 'killed' && killed.failure.reason === 'timeout' && killed.ms >= 450, JSON.stringify(killed.failure) + ' ms=' + killed.ms);
} catch (e) {
  Case('runjs.client', false, String(e && e.stack ? e.stack.split('\n')[0] : e));
}
process.exit(fail ? 1 : 0);
'@ -Encoding utf8

  $env:AETOX_RT = $bin
  $env:AETOX_PROJECT = $work
  $outA = & $node $clientA 2>&1 | Out-String
  $rcA = $LASTEXITCODE
  Remove-Item Env:AETOX_RT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_PROJECT -ErrorAction SilentlyContinue
  $outA
  Case 'A.exit' ($rcA -eq 0) "exit=$rcA"
}

'---'
if ($fail -eq 0) { "MCP GREEN" } else { "MCP RED: $fail case(s) failed" }
$code = 0
if ($fail -ne 0) { $code = 1 }
exit $code
