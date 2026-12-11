// The Node half of verify/mcp-agent.ps1 — every MCP number this gate prints
// comes from here, through the SDK's own client, so the measurement is the
// round trip a model would wait for and not an internal counter.
//
//   node verify/mcp-agent/session.mjs <config.json>
//
// The file must be run from a directory whose parents hold node_modules with
// @modelcontextprotocol/sdk (the gate copies it into .aetox-rt/ai-proj/.mcp-
// agent-run for that reason). Its config:
//
//   { mode, bin, serverCwd, serverArgs, entry, callArgs, calls, n, holdMs,
//     pidFile, resultFile }
//
// mode "session"  one server, `calls` sequential run_js calls, per-call ms
// mode "sessions" `n` servers at once, `calls` concurrent calls on each
// mode "audit"    one server started with --audit, one call, the raw result
// mode "kill"     one server, one call with timeout_ms (the raw result back)
// mode "baseline" `calls` fresh `bin run --json entry` processes, per-spawn ms
//
// Two files carry the result, both written whole and closed at once — an
// appended log cannot be read on Windows while Node still holds it open, and
// this gate learned that the hard way:
//   cfg.pidFile     the server's pid, written the moment it is connected, so
//                   the PowerShell half can sample GetProcessMemoryInfo while
//                   the process is still alive;
//   cfg.resultFile  every event as one JSON array, written when the run ends
//                   (also on failure), so nothing is read from a half-written
//                   line. The same objects go to stdout at the end.

import { readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { performance } from 'node:perf_hooks';

const { Client } = await import('@modelcontextprotocol/sdk/client/index.js');
const { StdioClientTransport } = await import('@modelcontextprotocol/sdk/client/stdio.js');

if (!process.argv[2]) {
  console.error('usage: node session.mjs <config.json>');
  process.exit(2);
}
const cfg = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const events = [];

function emit(obj) {
  events.push(obj);
}

const pids = [];
function writePid(pid) {
  if (pid) pids.push(pid);
  try { writeFileSync(cfg.pidFile, JSON.stringify(pids)); } catch { }
}

function finish() {
  try { writeFileSync(cfg.resultFile, JSON.stringify(events)); } catch { }
  for (const line of events) console.log(JSON.stringify(line));
}

// Three decimals: a tenth of a microsecond is below what any of these numbers
// mean, and it keeps the events file readable.
const ms = (t0) => Math.round((performance.now() - t0) * 1000) / 1000;
const sleep = (n) => new Promise((r) => setTimeout(r, n));

// The tool's answer is one text block holding the JSON result object
// (docs/A1-TOOL-CONTRACT.md §1); anything else is a transport-level error and
// is reported as `isError`, not parsed.
function parse(res) {
  try {
    return JSON.parse((res.content || []).map((c) => c.text || '').join(''));
  } catch (e) {
    return { ok: false, failure: { code: 'client:unparseable', message: String(e) }, raw: res };
  }
}

async function openServer() {
  const transport = new StdioClientTransport({
    command: cfg.bin,
    args: cfg.serverArgs || ['mcp', '--cwd', cfg.serverCwd],
    cwd: cfg.serverCwd,
    stderr: 'inherit',
  });
  const client = new Client({ name: 'aetox-verify', version: '1.0.0' }, { capabilities: {} });
  await client.connect(transport);
  writePid(transport.pid);
  return { transport, client, pid: transport.pid };
}

async function session() {
  const t0 = performance.now();
  const one = await openServer();
  emit({ ev: 'pid', pid: one.pid, connectMs: ms(t0) });
  const args = { entry: cfg.entry, ...(cfg.callArgs || {}) };
  const times = [];
  const reported = [];
  const payloads = [];
  for (let i = 0; i < cfg.calls; i++) {
    const t = performance.now();
    const res = await one.client.callTool({ name: 'run_js', arguments: args });
    times.push(ms(t));
    const body = parse(res);
    payloads.push(body);
    reported.push(typeof body.ms === 'number' ? body.ms : null);
  }
  emit({
    ev: 'calls',
    times,
    reported,
    okCount: payloads.filter((p) => p.ok === true).length,
    first: payloads[0],
    last: payloads[payloads.length - 1],
  });
  if (cfg.holdMs) await sleep(cfg.holdMs);
  await one.transport.close();
  emit({ ev: 'done' });
}

async function sessions() {
  const clients = [];
  for (let i = 0; i < cfg.n; i++) clients.push(await openServer());
  emit({ ev: 'pids', pids: clients.map((c) => c.pid) });
  const args = { entry: cfg.entry, ...(cfg.callArgs || {}) };
  const pending = [];
  for (const c of clients) {
    for (let k = 0; k < cfg.calls; k++) {
      pending.push(c.client.callTool({ name: 'run_js', arguments: args }).then(parse));
    }
  }
  const payloads = await Promise.all(pending);
  emit({
    ev: 'calls',
    n: clients.length,
    calls: cfg.calls,
    okCount: payloads.filter((p) => p.ok === true).length,
    first: payloads[0],
  });
  if (cfg.holdMs) await sleep(cfg.holdMs);
  for (const c of clients) await c.transport.close();
  emit({ ev: 'done' });
}

async function oneCall(timeoutMs) {
  const one = await openServer();
  emit({ ev: 'pid', pid: one.pid });
  const args = { entry: cfg.entry, ...(cfg.callArgs || {}) };
  const t = performance.now();
  // One argument only: the SDK's second parameter is a result schema, and
  // passing undefined there turns a normal answer into a client error.
  const res = await one.client.callTool({ name: 'run_js', arguments: args });
  const trip = ms(t);
  const body = parse(res);
  emit({ ev: 'result', trip, result: body, isError: res.isError === true });
  if (cfg.holdMs) await sleep(cfg.holdMs);
  await one.transport.close();
  emit({ ev: 'done' });
}

function baseline() {
  const times = [];
  let bad = 0;
  for (let i = 0; i < cfg.calls; i++) {
    const t = performance.now();
    const r = spawnSync(cfg.bin, ['run', '--json', cfg.entry], { cwd: cfg.serverCwd, encoding: 'utf8' });
    times.push(ms(t));
    if (r.status !== 0 || !String(r.stdout || '').includes('"ok":true')) bad++;
  }
  emit({ ev: 'baseline', times, bad, n: cfg.calls });
}

try {
  switch (cfg.mode) {
    case 'session': await session(); break;
    case 'sessions': await sessions(); break;
    case 'audit': await oneCall(60000); break;
    case 'kill': await oneCall(cfg.callArgs && cfg.callArgs.timeout_ms); break;
    case 'baseline': baseline(); break;
    default: throw new Error('unknown mode: ' + cfg.mode);
  }
} catch (e) {
  emit({ ev: 'fail', message: String((e && e.stack) || e).split('\n').slice(0, 4).join(' | ') });
  finish();
  process.exit(1);
}
finish();
