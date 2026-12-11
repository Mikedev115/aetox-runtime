# The MCP surface, in one command (steps 4, 5 and 7 of the surface lane).
#
#   pwsh -File verify/mcp-server.ps1
#
# A. `aetox-rt mcp` driven by the MCP SDK's own client (the SDK comes from
#    .aetox-rt/ai-proj/node_modules; fill it with verify/ai-smoke.ps1 -InstallOnly):
#    tools/list names run_js, run_tests, run_build and run_node, and each of §6's
#    three carries its required fields and property names; `console.log(1+1)`
#    answers stdout "2"; a read outside the grant answers failure.code
#    "denied: fs ..."; `while(true){}` with timeout_ms 500 is killed with reason
#    "timeout". A second session, rooted at the repository with --allow-fs on it,
#    runs run_tests three ways — fixtures/esm ("10 passed, 0 failed (1 host, N
#    ms)" with a non-zero rss_peak), fixtures/isolation at timeout_ms 1000 ("19
#    passed, 1 failed", the failure reading `killed (timeout)`) and the failing
#    project in verify/fixtures/runtests-fail, copied to .aetox-rt/tmp/mcp (the
#    first failure in full, five real source lines around it, the second failure
#    on one line) — then builds
#    fixtures/bundle/two ("2 pages built": index.html and office.html named in
#    the digest and both on disk) and fixtures/bundle/svelte ("1 pages built",
#    index.html) through run_build, whose digest must name an absolute out path
#    and carry a non-zero rss_peak, and
#    runs hello.mjs through run_node (stdout "2", lane "node"), and puts the
#    node lane under its own limits: spin.mjs with timeout_ms 500 dies inside
#    700 ms for timeout, hog.mjs is killed for rss past 256 MB with the peak it
#    reached, and a detached grandchild's pid is gone after the call (the node
#    fixtures in verify/fixtures/node, copied to .aetox-rt/tmp/mcp/node so the
#    checkout stays clean: orphan.mjs writes a pidfile into its cwd).
# B. The supervisor (`aetox-rt mcp --config aetox-mcp.json`) with three fixture
#    servers, one of them a hog: the hog is killed for RSS and restarted, the
#    other two keep answering, the summed peak is printed and must be <= 300 MB.
# C. `aetox-rt replay`: a deterministic run with --audit replays to the same
#    stdout, exit code and failure; fixtures/audit/grants.mjs ties it to the
#    rt-core audit fixture.
# D. The node lane is audited too: `run_node` in a session started with --audit
#    writes one "kind":"job" record with "lane":"node" and no decision line,
#    and `aetox-rt replay` on that record re-runs the system node — the same
#    stdout text and the same exit for a job that prints its argv and exits 3,
#    and for one that exits 0 (text and exit only, never ms).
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
# Every case runs a copy of these committed fixtures, never the checkout itself,
# so a clean clone passes and no run writes back into the repository.
$nodeFixture = Join-Path $root 'verify\fixtures\node'
$failFixture = Join-Path $root 'verify\fixtures\runtests-fail'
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

# The node lane's fixtures, copied fresh each run: orphan.mjs writes a pidfile
# into its cwd, and the detached child it spawns has to sit beside it.
$nodeWork = Join-Path $work 'node'
Remove-Item $nodeWork -Recurse -Force -ErrorAction SilentlyContinue
if (Test-Path (Join-Path $nodeFixture '*')) {
  New-Item -ItemType Directory -Force $nodeWork | Out-Null
  Copy-Item (Join-Path $nodeFixture '*') $nodeWork -Recurse -Force
}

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
import fs from 'node:fs';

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
  console.log('TOOLS ' + names.join(','));
  Case('runjs.list', names.includes('run_js'), names.join(','));
  // §6: each of the three tools the session adds, with its required fields and
  // its property names exactly as docs/A1-TOOL-CONTRACT.md §6 writes them.
  const byName = new Map((tools.tools || []).map((t) => [t.name, t]));
  const want = {
    run_tests: { required: ['dir'], props: ['allow_env', 'allow_fs', 'allow_net', 'dir', 'include', 'timeout_ms'] },
    run_build: { required: ['dir'], props: ['dir', 'minify', 'out'] },
    run_node: { required: ['entry'], props: ['args', 'cwd', 'entry', 'max_rss_mb', 'timeout_ms'] },
  };
  for (const [n, w] of Object.entries(want)) {
    const t = byName.get(n);
    const s = (t && t.inputSchema) || {};
    const req = JSON.stringify(s.required || []);
    const props = Object.keys(s.properties || {}).sort();
    const ok = !!t && req === JSON.stringify(w.required) &&
      JSON.stringify(props) === JSON.stringify([...w.props].sort()) &&
      s.additionalProperties === false;
    Case('tools.schema.' + n, ok, 'required=' + req + ' properties=' + props.join(',') +
      ' additionalProperties=' + s.additionalProperties);
  }
  const good = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'hello.mjs' } }));
  Case('runjs.stdout', good.ok === true && good.stdout.trim() === '2', JSON.stringify(good));
  const denied = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'read-outside.mjs' } }));
  Case('runjs.denied', !denied.ok && denied.failure && String(denied.failure.code).startsWith('denied: fs'), denied.failure && denied.failure.code);
  const killed = parse(await client.callTool({ name: 'run_js', arguments: { entry: 'spin.mjs', timeout_ms: 500 } }));
  Case('runjs.timeout', !killed.ok && killed.failure && killed.failure.code === 'killed' && killed.failure.reason === 'timeout' && killed.ms >= 450, JSON.stringify(killed.failure) + ' ms=' + killed.ms);
  // §6's escape hatch: a node job's own stdout is in the digest, and the lane says so.
  const nd = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'hello.mjs' } }));
  const ndLines = String(nd.digest || '').split('\n');
  Case('runnode.hello', nd.ok === true && nd.lane === 'node' && ndLines.includes('2'),
    'lane=' + nd.lane + ' digest=' + JSON.stringify(nd.digest));
  // §6's node lane under its own limits: a wall clock whose kill lands inside
  // 700 ms, a resident set that is actually enforced, and a detached grandchild
  // that does not outlive the call. The fixtures are verify/fixtures/node, copied
  // to .aetox-rt/tmp/mcp/node; a missing one is a FAIL that names the file.
  const N1 = process.env.AETOX_N1 || '';
  const nodeFixture = process.env.AETOX_N1_FIXTURE || 'verify/fixtures/node';
  const pidfile = N1 + '/orphan-child.pid';
  const gone = ['spin.mjs', 'hog.mjs', 'orphan.mjs', 'orphan-child.mjs']
    .filter((f) => !fs.existsSync(nodeFixture + '/' + f) || !N1 || !fs.existsSync(N1 + '/' + f));
  if (gone.length) {
    Case('runnode.fixtures', false, 'missing ' + gone.map((f) => nodeFixture + '/' + f).join(', ') + ' copy=' + N1);
  } else {
    Case('runnode.fixtures', true, nodeFixture + ' -> ' + N1);
    const spin = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'spin.mjs', cwd: N1, timeout_ms: 500 } }));
    Case('runnode.timeout', !spin.ok && spin.failure && spin.failure.code === 'killed' &&
      spin.failure.reason === 'timeout' && spin.ms <= 700,
      JSON.stringify(spin.failure) + ' ms=' + spin.ms + ' rss_peak=' + spin.rss_peak);

    const hog = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'hog.mjs', cwd: N1, timeout_ms: 30000, max_rss_mb: 256 } }));
    Case('runnode.rss', !hog.ok && hog.failure && hog.failure.code === 'killed' &&
      hog.failure.reason === 'rss' && hog.rss_peak > 256 && hog.rss_peak < 600,
      JSON.stringify(hog.failure) + ' rss_peak=' + hog.rss_peak + ' ms=' + hog.ms);

    try { fs.unlinkSync(pidfile); } catch {}
    const orphan = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'orphan.mjs', cwd: N1, args: ['orphan-child.pid'], timeout_ms: 2000 } }));
    let childPid = 0;
    try { childPid = Number(String(fs.readFileSync(pidfile, 'utf8')).trim()); } catch {}
    let alive = false;
    if (childPid > 0) { try { process.kill(childPid, 0); alive = true; } catch {} }
    Case('runnode.orphan', !orphan.ok && orphan.failure && orphan.failure.reason === 'timeout' && childPid > 0 && !alive,
      'detached pid=' + childPid + ' alive=' + alive + ' parent=' + JSON.stringify(orphan.failure) + ' ms=' + orphan.ms);
  }
} catch (e) {
  Case('runjs.client', false, String(e && e.stack ? e.stack.split('\n')[0] : e));
}
process.exit(fail ? 1 : 0);
'@ -Encoding utf8

  $env:AETOX_RT = $bin
  $env:AETOX_PROJECT = $work
  $env:AETOX_N1 = $nodeWork
  $env:AETOX_N1_FIXTURE = $nodeFixture
  $outA = & $node $clientA 2>&1 | Out-String
  $rcA = $LASTEXITCODE
  Remove-Item Env:AETOX_RT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_PROJECT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_N1 -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_N1_FIXTURE -ErrorAction SilentlyContinue
  $outA
  Case 'A.exit' ($rcA -eq 0) "exit=$rcA"

  # ---- A2: run_tests and run_build, one session rooted at the repository ----
  Section 'A2 run_tests / run_build (session rooted at the repository)'
  # A failing directory the digest has to place, copied out of the committed
  # verify/fixtures/runtests-fail and run under .aetox-rt: one file that does not
  # compile (the compiler's message carries file:line, so the five source lines
  # the digest prints are the file's real ones) and one that fails an assertion
  # (named in full). A missing fixture is a FAIL that names it.
  $failDir = Join-Path $work 'runtests-fail'
  $failFile = Join-Path $failDir '01-compile.test.ts'
  Remove-Item $failDir -Recurse -Force -ErrorAction SilentlyContinue
  if (Test-Path (Join-Path $failFixture '*')) {
    New-Item -ItemType Directory -Force $failDir | Out-Null
    Copy-Item (Join-Path $failFixture '*') $failDir -Recurse -Force
  }
  # The window case compares the digest to the file byte for byte, so the copy is
  # LF whatever a checkout's core.autocrlf wrote into the fixture.
  Get-ChildItem $failDir -Filter *.ts -ErrorAction SilentlyContinue | ForEach-Object {
    $lf = ([IO.File]::ReadAllText($_.FullName)) -replace "`r`n", "`n"
    [IO.File]::WriteAllText($_.FullName, $lf, (New-Object System.Text.UTF8Encoding $false))
  }
  $outDir = (Join-Path $work 'dist-svelte') -replace '\\', '/'
  $outTwo = (Join-Path $work 'dist-two') -replace '\\', '/'
  $clientT = Join-Path $proj 'aetox-mcp-tools-client.mjs'
  Set-Content $clientT @'
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { existsSync, readFileSync } from 'node:fs';

const bin = process.env.AETOX_RT;
const root = process.env.AETOX_ROOT;
const outDir = process.env.AETOX_OUT;
const outTwo = process.env.AETOX_OUT2;
const failDir = process.env.AETOX_FAIL;
const failFile = process.env.AETOX_FAIL_FILE;
let fail = 0;
const Case = (n, ok, detail) => { console.log((ok ? 'PASS ' : 'FAIL ') + n + ' ' + detail); if (!ok) fail++; };
const parse = (res) => JSON.parse((res.content || []).map((c) => c.text || '').join(''));
const first = (s) => String(s || '').split('\n')[0];
// The out line of a build digest: "out <absolute path> \u2014 <N> files in <ms> ms".
const outOf = (digest) => {
  const line = String(digest || '').split('\n')[1] || '';
  const m = /^out (.+) \u2014 \d+ files in \d+ ms$/.exec(line);
  return m ? m[1] : '';
};
// An absolute path, Windows or POSIX: a drive letter, or a leading slash.
const IS_ABS = /^([A-Za-z]:[\\/]|[\\/])/;

// The session's --allow-fs is the ceiling for run_tests and run_build: the
// repository is granted, and the tools take their fs from it and nowhere else.
const transport = new StdioClientTransport({ command: bin, args: ['mcp', '--cwd', root, '--allow-fs', root], cwd: root, stderr: 'inherit' });
const client = new Client({ name: 'aetox-mcp-tools-check', version: '1.0.0' }, { capabilities: {} });
try {
  await client.connect(transport);
  // (a) the verdict a model acts on: counts, then what the call cost — one host
  // and its milliseconds — and the memory that host reached.
  const t = parse(await client.callTool({ name: 'run_tests', arguments: { dir: 'fixtures/esm' } }));
  Case('runtests.esm', t.ok === true && t.lane === 'isolate' && /^10 passed, 0 failed \(1 host, \d+ ms\)$/.test(first(t.digest)) && t.rss_peak >= 1,
    'lane=' + t.lane + ' digest[0]=' + JSON.stringify(first(t.digest)) + ' rss_peak=' + t.rss_peak);
  // (b) timeout_ms is per file: the endless one is one failure that names the
  // reason, and the other nineteen still ran.
  const iso = parse(await client.callTool({ name: 'run_tests', arguments: { dir: 'fixtures/isolation', timeout_ms: 1000 } }));
  const isoHead = first(iso.digest);
  const endless = String(iso.digest || '').split('\n').find((l) => l.includes('zz-endless')) || '';
  Case('runtests.timeout', /^19 passed, 1 failed \(1 host, \d+ ms\)$/.test(isoHead) && endless.includes('killed (timeout)'),
    'digest[0]=' + JSON.stringify(isoHead) + ' failure=' + JSON.stringify(endless));
  // (c) a failing directory: the first failure in full with five real source
  // lines around it, read back off the disk, then the rest one line each. The
  // fixture is verify/fixtures/runtests-fail, copied to .aetox-rt/tmp/mcp; a
  // missing one is a FAIL that names the file, never a case quietly skipped.
  const failFixture = process.env.AETOX_FAIL_FIXTURE || 'verify/fixtures/runtests-fail';
  const failNeed = ['01-compile.test.ts', '02-assert.test.ts'].map((f) => failFixture + '/' + f);
  const failGone = failNeed.filter((p) => !existsSync(p));
  if (failGone.length) {
    Case('runtests.fixtures', false, 'missing ' + failGone.join(', ') + ' copy=' + failDir);
  } else {
    Case('runtests.fixtures', true, failFixture + ' -> ' + failDir);
    const bad = parse(await client.callTool({ name: 'run_tests', arguments: { dir: failDir } }));
    const got = String(bad.digest || '').split('\n');
    const src = readFileSync(failFile, 'utf8').replace(/^\uFEFF/, '').split('\n');
    const at = /^.*?01-compile\.test\.ts:(\d+)/.exec(got[1] || '') || [];
    const n = Number(at[1]);
    const win = got.slice(2, 7);
    const winOk = n > 2 && win.length === 5 && win.every((l, i) => {
      const m = /^(?:.*[\\/])?01-compile\.test\.ts:(\d+): (.*)$/.exec(l);
      return m !== null && Number(m[1]) === n - 2 + i && m[2] === String(src[n - 3 + i] || '').replace(/\r$/, '');
    });
    const namedBoth = (got[1] || '').includes('Unexpected') && (got[7] || '').includes('V2 assert > adds up: expected 2 to be 3');
    Case('runtests.window', bad.ok === false && /^0 passed, 2 failed \(1 host, \d+ ms\)$/.test(got[0]) && winOk && namedBoth,
      'digest[0]=' + JSON.stringify(got[0]) + ' window=' + JSON.stringify(win) + ' rest=' + JSON.stringify(got[7]));
  }
  // fixtures/bundle/two is two pages. Its hashed bundles and the copied public/
  // files are files on the second line and never pages, and each page the build
  // wrote is named one per line, relative to out.
  const two = parse(await client.callTool({ name: 'run_build', arguments: { dir: 'fixtures/bundle/two', out: outTwo } }));
  const twoLines = String(two.digest || '').split('\n');
  Case('runbuild.two', two.ok === true && two.lane === 'isolate' && first(two.digest) === '2 pages built, 0 failed' &&
    twoLines.includes('index.html') && twoLines.includes('office.html'),
    'lane=' + two.lane + ' digest=' + JSON.stringify(two.digest));
  const twoOut = outOf(two.digest);
  Case('runbuild.two.outabs', IS_ABS.test(twoOut), 'out=' + twoOut);
  Case('runbuild.two.rss', two.rss_peak > 0, 'rss_peak=' + two.rss_peak);
  console.log('OUT two ' + twoOut);
  const b = parse(await client.callTool({ name: 'run_build', arguments: { dir: 'fixtures/bundle/svelte', out: outDir } }));
  const svelteLines = String(b.digest || '').split('\n');
  const named = String(b.digest || '').includes(outDir);
  Case('runbuild.svelte', b.ok === true && b.lane === 'isolate' && first(b.digest) === '1 pages built, 0 failed' && named &&
    svelteLines.includes('index.html'),
    'lane=' + b.lane + ' digest=' + JSON.stringify(b.digest));
  const svelteOut = outOf(b.digest);
  Case('runbuild.svelte.outabs', IS_ABS.test(svelteOut), 'out=' + svelteOut);
  Case('runbuild.svelte.rss', b.rss_peak > 0, 'rss_peak=' + b.rss_peak);
  // Outside the digest is what counts: the path it printed is the path checked.
  console.log('OUT svelte ' + svelteOut);
} catch (e) {
  Case('tools.client', false, String(e && e.stack ? e.stack.split('\n')[0] : e));
}
process.exit(fail ? 1 : 0);
'@ -Encoding utf8

  $env:AETOX_RT = $bin
  $env:AETOX_ROOT = $root
  $env:AETOX_OUT = $outDir
  $env:AETOX_OUT2 = $outTwo
  # Relative to the session's root, the way run_tests resolves dir, and the copy
  # the case runs; the file is absolute, because the test reads it back to check
  # the window's source lines against it.
  $env:AETOX_FAIL = '.aetox-rt/tmp/mcp/runtests-fail'
  $env:AETOX_FAIL_FILE = $failFile
  $env:AETOX_FAIL_FIXTURE = $failFixture
  $outT = & $node $clientT 2>&1 | Out-String
  $rcT = $LASTEXITCODE
  Remove-Item Env:AETOX_RT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_ROOT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_OUT -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_OUT2 -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_FAIL -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_FAIL_FILE -ErrorAction SilentlyContinue
  Remove-Item Env:AETOX_FAIL_FIXTURE -ErrorAction SilentlyContinue
  $outT
  Case 'A2.exit' ($rcT -eq 0) "exit=$rcT"
  # The digest says what the build wrote; the disk is what proves it did. The
  # paths checked here are the ones the digest printed, not ones rebuilt here.
  $builtTwo = ''
  if ($outT -match '(?m)^OUT two (.+)$') { $builtTwo = $Matches[1].Trim() }
  $builtSvelte = ''
  if ($outT -match '(?m)^OUT svelte (.+)$') { $builtSvelte = $Matches[1].Trim() }
  Case 'runbuild.two.wrote' ($builtTwo -ne '' -and (Test-Path (Join-Path $builtTwo 'index.html')) -and (Test-Path (Join-Path $builtTwo 'office.html'))) "$builtTwo (index.html, office.html)"
  Case 'runbuild.svelte.wrote' ($builtSvelte -ne '' -and (Test-Path (Join-Path $builtSvelte 'index.html'))) "$builtSvelte (index.html)"
  Case 'runbuild.wrote' (Test-Path (Join-Path $work 'dist-svelte\index.html')) "$work\dist-svelte\index.html"
}

# ---- B: the supervisor, three servers, one hog ---------------------------
Section 'B supervisor (3 servers, one hog)'
$supWork = Join-Path $work 'sup'
New-Item -ItemType Directory -Force $supWork | Out-Null
$fixture = (Join-Path $root 'internal/mcpsupervisor/testdata/server.mjs') -replace '\\', '/'
$nodeJs = $node -replace '\\', '/'
$cfg = Join-Path $supWork 'aetox-mcp.json'
$cfgJson = @"
{"servers":{
  "a":{"command":"$nodeJs","args":["$fixture","alpha","echo"],"limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":2,"backoff_ms":100}},
  "b":{"command":"$nodeJs","args":["$fixture","beta","echo"],"limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":2,"backoff_ms":100}},
  "hog":{"command":"$nodeJs","args":["$fixture","hog","hog"],"limits":{"rss_mb":80,"timeout_ms":15000},"restart":{"max":2,"backoff_ms":100}}
}}
"@
Set-Content $cfg $cfgJson -Encoding utf8

$clientB = Join-Path $work 'aetox-supervisor-client.mjs'
Set-Content $clientB @'
import { spawn } from 'node:child_process';

const bin = process.env.AETOX_RT;
const cfg = process.env.AETOX_MCP_CONFIG;
let fail = 0;
const Case = (n, ok, detail) => { console.log((ok ? 'PASS ' : 'FAIL ') + n + ' ' + detail); if (!ok) fail++; };

const child = spawn(bin, ['mcp', '--config', cfg], { stdio: ['pipe', 'pipe', 'pipe'] });
let stderr = '';
child.stderr.on('data', (d) => { stderr += d.toString(); });
let buf = '';
const pending = new Map();
let id = 0;
child.stdout.on('data', (d) => {
  buf += d.toString();
  for (let i; (i = buf.indexOf('\n')) >= 0; ) {
    const line = buf.slice(0, i).trim();
    buf = buf.slice(i + 1);
    if (!line) continue;
    let m;
    try { m = JSON.parse(line); } catch { continue; }
    if (m.id != null && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); p(m); }
  }
});
const rpc = (method, params, ms = 20000) => new Promise((resolve, reject) => {
  const my = ++id;
  const t = setTimeout(() => { pending.delete(my); reject(new Error('timeout ' + method)); }, ms);
  pending.set(my, (m) => { clearTimeout(t); resolve(m); });
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: my, method, params }) + '\n');
});
const text = (r) => (((r.result || {}).content) || []).map((c) => c.text || '').join('');

try {
  await rpc('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'sup-check', version: '1.0.0' } });
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const list = await rpc('tools/list', {});
  const names = (((list.result || {}).tools) || []).map((t) => t.name).sort();
  const want = ['a__echo', 'b__echo', 'hog__hog'];
  Case('sup.tools', want.every((n) => names.includes(n)), names.join(','));
  const a = await rpc('tools/call', { name: 'a__echo', arguments: { text: 'alpha-ok' } });
  Case('sup.a', text(a) === 'alpha-ok', text(a));
  const t0 = Date.now();
  const hog = await rpc('tools/call', { name: 'hog__hog', arguments: {} }, 20000);
  const hogMS = Date.now() - t0;
  let code = '';
  try { code = JSON.parse(text(hog)).code; } catch {}
  Case('sup.kill', (hog.result || {}).isError === true && code === 'mcp.server.rss', code + ' in ' + hogMS + ' ms');
  const b = await rpc('tools/call', { name: 'b__echo', arguments: { text: 'beta-ok' } });
  Case('sup.b', text(b) === 'beta-ok', text(b));
  let back = false;
  for (let i = 0; i < 100 && !back; i++) {
    const r = await rpc('tools/call', { name: 'hog__echo', arguments: { text: 'hog-back' } });
    back = r.result && !r.result.isError && text(r) === 'hog-back';
    if (!back) await new Promise((res) => setTimeout(res, 50));
  }
  Case('sup.restart', back, back ? 'hog answered after its restart' : 'hog did not come back');
} catch (e) {
  Case('sup.client', false, String(e && e.stack ? e.stack.split('\n')[0] : e));
}

child.stdin.end();
await new Promise((resolve) => child.on('exit', resolve));
const sum = (stderr.split('\n').find((l) => l.includes('supervisor: servers=')) || '').trim();
console.log('SUMMARY ' + sum);
const num = (k) => { const m = sum.match(new RegExp(k + '=(\\d+)')); return m ? Number(m[1]) : -1; };
Case('sup.total', num('total_peak_mb') >= 0 && num('total_peak_mb') <= 300, 'total_peak_mb=' + num('total_peak_mb') + ' ' + sum);
Case('sup.kills', num('kills') >= 1 && num('restarts') >= 1 && num('failed') === 0, 'kills=' + num('kills') + ' restarts=' + num('restarts') + ' failed=' + num('failed'));
process.exit(fail ? 1 : 0);
'@ -Encoding utf8

$env:AETOX_RT = $bin
$env:AETOX_MCP_CONFIG = $cfg
$outB = & $node $clientB 2>&1 | Out-String
$rcB = $LASTEXITCODE
Remove-Item Env:AETOX_RT -ErrorAction SilentlyContinue
Remove-Item Env:AETOX_MCP_CONFIG -ErrorAction SilentlyContinue
$outB
Case 'B.exit' ($rcB -eq 0) "exit=$rcB"

# ---- C: replay, from the records an audited run wrote ---------------------
Section 'C replay'
function Texts($file) {
  @(Get-Content $file | ForEach-Object {
    if ($_ -match '"ev":"out","id":\d+,"text":"((?:[^"\\]|\\.)*)"') { $matches[1] }
  })
}
function Terminal($file, $ev) {
  (Get-Content $file | Where-Object { $_ -match ('"ev":"' + $ev + '"') } | Select-Object -First 1)
}

$rlog = Join-Path $work 'replay-det.jsonl'
Remove-Item $rlog -ErrorAction SilentlyContinue
$runOut = Join-Path $work 'det-run.out'
$repOut = Join-Path $work 'det-replay.out'
& $tool run --json --deterministic --audit=$rlog internal/testdata/replay/det.mjs x y > $runOut 2> $null
$rc1 = $LASTEXITCODE
& $tool replay "${rlog}:1" > $repOut 2> $null
$rc2 = $LASTEXITCODE
$t1 = Texts $runOut
$t2 = Texts $repOut
Case 'replay.stdout' (($t1 -join "`n") -eq ($t2 -join "`n") -and $t1.Count -eq 6) ("$($t1.Count) lines identical: " + ($t1 -join ' | '))
Case 'replay.exit' ($rc1 -eq 0 -and $rc2 -eq 0) "run=$rc1 replay=$rc2"
Case 'replay.record' ((Get-Content $rlog | Where-Object { $_ -match '"kind":"job"' }).Count -ge 1) 'the audit file holds a job record'

$flog = Join-Path $work 'replay-fail.jsonl'
Remove-Item $flog -ErrorAction SilentlyContinue
$runErr = Join-Path $work 'fail-run.out'
$repErr = Join-Path $work 'fail-replay.out'
& $tool run --json --deterministic --audit=$flog internal/testdata/replay/throws.mjs > $runErr 2> $null
$rc3 = $LASTEXITCODE
& $tool replay "${flog}:1" > $repErr 2> $null
$rc4 = $LASTEXITCODE
$e1 = (Terminal $runErr 'job.error') -replace '"ms":\d+', '"ms":0'
$e2 = (Terminal $repErr 'job.error') -replace '"ms":\d+', '"ms":0'
Case 'replay.failure' ($e1 -eq $e2 -and $e1 -ne '' -and $rc3 -eq 1 -and $rc4 -eq 1) "exit run=$rc3 replay=$rc4 $e1"

$glog = Join-Path $work 'replay-grants.jsonl'
Remove-Item $glog -ErrorAction SilentlyContinue
$granted = Join-Path $work 'granted'
New-Item -ItemType Directory -Force $granted | Out-Null
Set-Content (Join-Path $granted 'in.txt') 'hello audit'
$gOut = Join-Path $work 'grants-run.out'
$gRep = Join-Path $work 'grants-replay.out'
$env:AETOX_AUDIT_SEED = '42'
& $tool run --json --deterministic --audit=$glog --allow-fs=$granted --allow-env=AETOX_AUDIT_SEED fixtures/audit/grants.mjs $granted $outside > $gOut 2> $null
$rc5 = $LASTEXITCODE
& $tool replay "${glog}:1" > $gRep 2> $null
$rc6 = $LASTEXITCODE
Remove-Item Env:AETOX_AUDIT_SEED -ErrorAction SilentlyContinue
$decisions = (Get-Content $glog | Where-Object { $_ -match '"decision":"(allow|deny)"' }).Count
$allow = (Get-Content $glog | Where-Object { $_ -match '"decision":"allow"' }).Count
$deny = (Get-Content $glog | Where-Object { $_ -match '"decision":"deny"' }).Count
Case 'replay.grants.decisions' ($decisions -eq 5 -and $allow -eq 3 -and $deny -eq 2) "decisions=$decisions allow=$allow deny=$deny"
$g1 = (Texts $gOut) -join "`n"
$g2 = (Texts $gRep) -join "`n"
Case 'replay.grants' ($rc5 -eq 0 -and $rc6 -eq 0 -and $g1 -eq $g2) "run=$rc5 replay=$rc6 stdout='" + $g1 + "'"

# ---- D: the node lane's record, and replaying it -------------------------
Section 'D node lane audited and replayed'
if (-not (Test-Path $sdk)) {
  Case 'D.sdk' $false "the MCP SDK is not installed in .aetox-rt\ai-proj (run: pwsh -File verify/ai-smoke.ps1 -InstallOnly)"
} else {
  # The two fixtures the case replays: each prints its argv, one exits 3 and one
  # exits 0 — so the record has an argv to bring back and the exit is the thing
  # compared. Both raise a process.exit that node makes non-zero, which is the
  # side of the record a host does not see.
  $auditDir = Join-Path $work 'node-audit'
  Remove-Item $auditDir -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $auditDir | Out-Null
  Set-Content (Join-Path $auditDir 'argv-exit3.mjs') @'
console.log('FIX argv ' + process.argv.slice(2).join(' '));
console.log('FIX exit 3');
process.exit(3);
'@ -Encoding utf8
  Set-Content (Join-Path $auditDir 'argv-exit0.mjs') @'
console.log('FIX argv ' + process.argv.slice(2).join(' '));
console.log('FIX exit 0');
'@ -Encoding utf8
  $nodeAudit = Join-Path $auditDir 'audit.jsonl'
  $nodeJson = Join-Path $auditDir 'result.json'
  $clientN = Join-Path $proj 'aetox-mcp-node-audit-client.mjs'
  Set-Content $clientN @'
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { writeFileSync } from 'node:fs';

const bin = process.env.AETOX_RT;
const cwd = process.env.AETOX_NODE_CWD;
const audit = process.env.AETOX_NODE_AUDIT;
const out = process.env.AETOX_NODE_RESULT;
let fail = 0;
const Case = (n, ok, detail) => { console.log((ok ? 'PASS ' : 'FAIL ') + n + ' ' + detail); if (!ok) fail++; };
const parse = (res) => JSON.parse((res.content || []).map((c) => c.text || '').join(''));

// One session with --audit, calling run_node twice: the record this writes is
// the only account of a node job, because node makes no grant decision for a
// host to log.
const transport = new StdioClientTransport({ command: bin, args: ['mcp', '--cwd', cwd, '--audit=' + audit], cwd, stderr: 'inherit' });
const client = new Client({ name: 'aetox-mcp-node-audit-check', version: '1.0.0' }, { capabilities: {} });
try {
  await client.connect(transport);
  const three = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'argv-exit3.mjs', args: ['alpha', 'beta'] } }));
  const zero = parse(await client.callTool({ name: 'run_node', arguments: { entry: 'argv-exit0.mjs', args: ['gamma'] } }));
  Case('nodeaudit.exit3', three.ok === false && three.lane === 'node' && three.failure && three.failure.code === 'exit',
    'lane=' + three.lane + ' failure=' + JSON.stringify(three.failure) + ' digest=' + JSON.stringify(three.digest));
  Case('nodeaudit.exit0', zero.ok === true && zero.lane === 'node' && String(zero.digest || '').startsWith('1 passed, 0 failed (node exit 0)'),
    'lane=' + zero.lane + ' digest=' + JSON.stringify(zero.digest));
  writeFileSync(out, JSON.stringify({ three, zero }, null, 1));
  await client.close();
} catch (e) {
  Case('nodeaudit.client', false, String(e && e.stack ? e.stack.split('\n')[0] : e));
}
process.exit(fail ? 1 : 0);
'@ -Encoding utf8

  $env:AETOX_RT = $bin
  $env:AETOX_NODE_CWD = $auditDir
  $env:AETOX_NODE_AUDIT = $nodeAudit
  $env:AETOX_NODE_RESULT = $nodeJson
  $outD = & $node $clientN 2>&1 | Out-String
  $rcD = $LASTEXITCODE
  foreach ($v in 'AETOX_RT', 'AETOX_NODE_CWD', 'AETOX_NODE_AUDIT', 'AETOX_NODE_RESULT') {
    Remove-Item ('Env:' + $v) -ErrorAction SilentlyContinue
  }
  $outD
  Case 'D.exit' ($rcD -eq 0) "exit=$rcD"

  # (b) what the audit file holds: two job records, both in the node lane, and
  # not one decision line — node decides nothing the host could log.
  $dlines = @(Get-Content $nodeAudit -ErrorAction SilentlyContinue)
  $drecs = @($dlines | Where-Object { $_ -match '"kind":"job"' })
  $dlanes = @($drecs | Where-Object { $_ -match '"lane":"node"' })
  $ddecisions = @($dlines | Where-Object { $_ -match '"decision":"(allow|deny)"' })
  Case 'nodeaudit.record' ($drecs.Count -eq 2 -and $dlanes.Count -eq 2) "job records=$($drecs.Count) lane=node=$($dlanes.Count) lines=$($dlines.Count)"
  Case 'nodeaudit.nodecision' ($ddecisions.Count -eq 0) "decision lines=$($ddecisions.Count)"
  $drec3 = @($dlanes | Where-Object { $_ -match '"argv":\["alpha","beta"\]' })
  Case 'nodeaudit.record.spec' ($drec3.Count -eq 1 -and $drec3[0] -match '"timeout_ms":30000' -and $drec3[0] -match '"max_rss_mb":256' -and $drec3[0] -match '"cwd":"') "$($drec3 -join ' ')"

  # (c) the replay: same stdout text, same exit. The record's own job number is
  # what replay is pointed at, so the case does not assume how the session
  # counted.
  $n3 = 0
  if ($drec3.Count -eq 1 -and $drec3[0] -match '"job":(\d+)') { $n3 = [int]$Matches[1] }
  $drec0 = @($dlanes | Where-Object { $_ -match '"argv":\["gamma"\]' })
  $n0 = 0
  if ($drec0.Count -eq 1 -and $drec0[0] -match '"job":(\d+)') { $n0 = [int]$Matches[1] }
  if ($n3 -gt 0 -and $n0 -gt 0) {
    $rep3 = Join-Path $auditDir 'replay-exit3.out'
    $rep0 = Join-Path $auditDir 'replay-exit0.out'
    & $tool replay "${nodeAudit}:$n3" > $rep3 2> $null
    $rcN3 = $LASTEXITCODE
    & $tool replay "${nodeAudit}:$n0" > $rep0 2> $null
    $rcN0 = $LASTEXITCODE
    $dres = $null
    if (Test-Path $nodeJson) { $dres = Get-Content $nodeJson -Raw | ConvertFrom-Json }
    # The program's own lines from both sides: what run_node put in the digest,
    # and what the replay emitted as out events. Never ms.
    $want3 = @()
    $want0 = @()
    if ($dres) {
      $want3 = @([string]$dres.three.digest -split "`n" | Where-Object { $_ -like 'FIX *' })
      $want0 = @([string]$dres.zero.digest -split "`n" | Where-Object { $_ -like 'FIX *' })
    }
    $got3 = Texts $rep3
    $got0 = Texts $rep0
    Case 'nodeaudit.replay.stdout' ($want3.Count -gt 0 -and (($want3 -join "`n") -eq ($got3 -join "`n"))) ("run=" + ($want3 -join ' | ') + " replay=" + ($got3 -join ' | '))
    Case 'nodeaudit.replay.exit' ($rcN3 -eq 1 -and ((Terminal $rep3 'job.result') -match '"ok":false')) "exit=$rcN3 $(Terminal $rep3 'job.result')"
    Case 'nodeaudit.replay.zero' ($rcN0 -eq 0 -and $want0.Count -gt 0 -and (($want0 -join "`n") -eq ($got0 -join "`n")) -and ((Terminal $rep0 'job.result') -match '"ok":true')) ("exit=$rcN0 " + (Terminal $rep0 'job.result') + ' text=' + ($got0 -join ' | '))
  } else {
    Case 'nodeaudit.replay' $false "no node-lane record with argv found in $nodeAudit (n3=$n3 n0=$n0)"
  }
}

'---'
if ($fail -eq 0) { 'MCP GREEN' } else { "MCP RED: $fail case(s) failed" }
exit $(if ($fail -eq 0) { 0 } else { 1 })
