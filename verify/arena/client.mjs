// The one client verify/arena.ps1 measures both runtimes with — same SDK, same
// clock, same transport, so a difference in the table is a difference in the
// server and not in the ruler.
//
//   node client.mjs --config <file.json>
//
// The config names the server to start (command/args/cwd) and what to do:
//
//   { mode, command, args, cwd, entry, callArgs, calls, n, holdMs, pidFile,
//     resultFile, clientTimeoutMs }
//
// mode "session"  one server, `calls` sequential `run_js` calls, per-call ms
// mode "sessions" `n` servers at once, `calls` on each, all in flight together
// mode "cold"     `n` times: spawn → initialize answered → close, per-spawn ms
// mode "kill"     one server: a call with timeout_ms, then a second call on the
//                 still-open session; `clientTimeoutMs` bounds the first, because
//                 a server that cannot stop the job cannot answer either
//
// Every event is printed as one JSON line and written whole to resultFile at the
// end — an appended log cannot be read on Windows while Node still holds it open
// (docs/reports/2026-12-10-agent-runtime.md §4).
//
// It also writes pidFile the moment each server is connected, so the PowerShell
// half can read the process's memory while it is still alive.

import { readFileSync, writeFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';

const { Client } = await import('@modelcontextprotocol/sdk/client/index.js');
const { StdioClientTransport } = await import('@modelcontextprotocol/sdk/client/stdio.js');

const cfgPath = process.argv[process.argv.indexOf('--config') + 1];
if (!cfgPath || cfgPath.startsWith('--')) {
  process.stderr.write('usage: node client.mjs --config <file.json>\n');
  process.exit(2);
}
const cfg = JSON.parse(readFileSync(cfgPath, 'utf8'));
const events = [];

const ms = (t0) => Math.round((performance.now() - t0) * 1000) / 1000;
const sleep = (n) => new Promise((r) => setTimeout(r, Math.max(0, n)));

// Nearest-rank: the same function computes both sides' p50/p90, so no side gets
// a friendlier statistic.
function pct(xs, p) {
  if (!xs.length) return null;
  const s = [...xs].sort((a, b) => a - b);
  const i = Math.min(s.length - 1, Math.max(0, Math.ceil((p / 100) * s.length) - 1));
  return Math.round(s[i] * 1000) / 1000;
}

function writePid(pids) {
  try { writeFileSync(cfg.pidFile, JSON.stringify(pids)); } catch { }
}

function finish(code) {
  const body = JSON.stringify(events);
  try { writeFileSync(cfg.resultFile, body); } catch { }
  process.stdout.write(body + '\n');
  process.exit(code);
}

// A1 §5.2: the answer is one text block holding the result object, and a failed
// job is still isError:false. Anything else is transport, and is reported as
// such rather than parsed.
function parse(res) {
  const text = (res.content || []).map((c) => c.text || '').join('');
  try {
    return JSON.parse(text);
  } catch (e) {
    return { ok: false, runtime: 'unknown', failure: { code: 'client:unparseable', message: String(e) }, raw: text.slice(0, 200) };
  }
}

async function openServer() {
  const transport = new StdioClientTransport({
    command: cfg.command,
    args: cfg.args || [],
    cwd: cfg.cwd,
    stderr: 'pipe',
  });
  const client = new Client({ name: 'aetox-arena', version: '1.0.0' }, { capabilities: {} });
  const t0 = performance.now();
  await client.connect(transport);
  return { transport, client, pid: transport.pid, connectMs: ms(t0) };
}

function callArgs(over) {
  return { entry: cfg.entry, ...(cfg.callArgs || {}), ...over };
}

async function session() {
  const pids = [];
  const one = await openServer();
  pids.push(one.pid); writePid(pids);
  const times = [];
  const reported = [];
  const bodies = [];
  for (let i = 0; i < cfg.calls; i++) {
    const t = performance.now();
    const res = await one.client.callTool({ name: 'run_js', arguments: callArgs() });
    times.push(ms(t));
    const body = parse(res);
    bodies.push(body);
    reported.push(typeof body.ms === 'number' ? body.ms : null);
  }
  events.push({
    ev: 'session', pid: one.pid, connectMs: one.connectMs, times, reported,
    p50: pct(times, 50), p90: pct(times, 90), min: pct(times, 1), max: pct(times, 100),
    // `ok` alone is not evidence: every arena job prints, so an answer with no
    // stdout is a call that was not run.
    okCount: bodies.filter((b) => b.ok === true && b.stdout.trim() !== '').length,
    first: bodies[0], last: bodies[bodies.length - 1],
  });
  if (cfg.holdMs) await sleep(cfg.holdMs);
  await one.transport.close();
  events.push({ ev: 'done' });
}

async function sessions() {
  const pids = [];
  const clients = [];
  for (let i = 0; i < cfg.n; i++) {
    const one = await openServer();
    clients.push(one);
    pids.push(one.pid); writePid(pids);
  }
  const started = performance.now();
  const pending = [];
  for (const c of clients) {
    for (let k = 0; k < cfg.calls; k++) {
      pending.push(c.client.callTool({ name: 'run_js', arguments: callArgs() }).then(parse));
    }
  }
  const bodies = await Promise.all(pending);
  events.push({
    ev: 'sessions', n: clients.length, calls: cfg.calls, wallMs: ms(started),
    // `ok` alone is not evidence: every arena job prints, so an answer with no
    // stdout is a call that was not run.
    okCount: bodies.filter((b) => b.ok === true && b.stdout.trim() !== '').length,
    first: bodies[0],
  });
  if (cfg.holdMs) await sleep(cfg.holdMs);
  for (const c of clients) await c.transport.close();
  events.push({ ev: 'done' });
}

async function cold() {
  const times = [];
  const pids = [];
  for (let i = 0; i < cfg.n; i++) {
    const t = performance.now();
    const one = await openServer();
    times.push(ms(t));
    pids.push(one.pid); writePid(pids);
    await one.transport.close();
  }
  events.push({ ev: 'cold', n: cfg.n, times, p50: pct(times, 50), min: pct(times, 1), max: pct(times, 100), pids });
  events.push({ ev: 'done' });
}

// A server that cannot interrupt a job cannot answer either, so the first call
// is bounded here: past clientTimeoutMs the client says so and kills the child,
// which is the fact the row records, not a hang of the whole gate.
async function kill() {
  const one = await openServer();
  writePid([one.pid]);
  const timeout = Number(cfg.callArgs && cfg.callArgs.timeout_ms) || 500;
  const t = performance.now();
  let firstTrip = null;
  let firstBody = null;
  let clientGaveUp = false;
  const call = one.client.callTool({ name: 'run_js', arguments: callArgs() }).then(parse);
  const bound = sleep(cfg.clientTimeoutMs || timeout + 4000).then(() => 'gave-up');
  const raced = await Promise.race([call, bound]);
  if (raced === 'gave-up') {
    clientGaveUp = true;
    firstTrip = ms(t);
    try { one.transport.close(); } catch { }
    try { process.kill(one.pid); } catch { }
  } else {
    firstTrip = ms(t);
    firstBody = raced;
  }
  events.push({
    ev: 'kill', timeoutMs: timeout, clientGaveUp, firstTrip, first: firstBody,
    sessionSurvived: !clientGaveUp,
  });
  if (!clientGaveUp) {
    // The second call is a normal job on the same session: does the server still
    // serve after it killed one?
    const t2 = performance.now();
    const second = await one.client.callTool({ name: 'run_js', arguments: { entry: cfg.secondEntry } }).then(parse);
    events.push({ ev: 'after', trip: ms(t2), ok: second.ok === true, result: second });
    await one.transport.close();
  }
  events.push({ ev: 'done' });
}

try {
  switch (cfg.mode) {
    case 'session': await session(); break;
    case 'sessions': await sessions(); break;
    case 'cold': await cold(); break;
    case 'kill': await kill(); break;
    default: throw new Error('unknown mode: ' + cfg.mode);
  }
} catch (e) {
  events.push({ ev: 'fail', message: String((e && e.stack) || e).split('\n').slice(0, 3).join(' | ') });
  finish(1);
}
finish(0);
