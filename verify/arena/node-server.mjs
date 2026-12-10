// The node side of verify/arena.ps1 — one MCP server, `run_js`, the same result
// object docs/A1-TOOL-CONTRACT.md §1 defines, so one client can measure both.
//
//   node --experimental-vm-modules --no-warnings node-server.mjs --engine=import
//   node --experimental-vm-modules --no-warnings node-server.mjs --engine=vm
//
// Two engines, because "the fastest node server" and "the node server that
// isolates every call" are different programs and both are honest answers:
//
//   --engine=import   `await import(pathToFileURL(entry) + "?v=<n>")` per call.
//                     The entry re-executes, its dependencies stay in Node's
//                     module cache after the first call — the warmest, fastest
//                     shape node can offer. It runs in the server's own realm,
//                     so a job that blocks the event loop blocks the server, and
//                     there is no per-call timeout.
//   --engine=vm       a fresh vm context per call: `vm.runInNewContext(code,
//                     ctx, {timeout})` for a script, a fresh vm.SourceTextModule
//                     graph for an entry with a static `import`/`export`
//                     (runInNewContext cannot evaluate ESM). Nothing is cached
//                     between calls, and `timeout` does interrupt the job.
//
// What both engines share, so the comparison is not about decoding:
//   * one tool, `run_js`, with A1 §5.1's five parameters (entry, args,
//     timeout_ms, max_heap_mb, cwd);
//   * one text block holding {ok, ms, runtime, stdout, stderr, failure};
//   * a failed job is not a protocol error — isError stays false and the caller
//     branches on failure.code;
//   * the job's console.log/console.error are captured, never written to the
//     stdio channel the JSON-RPC frames travel on.
//
// What node cannot do, recorded rather than papered over (arena prints it too):
//   * `max_heap_mb` is accepted and ignored: V8's heap limit is set at spawn,
//     not per call.
//   * `args` reaches the job only under --engine=vm; under --engine=import the
//     job sees the server's own `process`. The two arena jobs do not read argv.
//   * a job gets no fs/net/env grants under either engine — there is nothing to
//     grant against. The arena rows do not exercise them.

import vm from 'node:vm';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { inspect } from 'node:util';
import { performance } from 'node:perf_hooks';

const { Server } = await import('@modelcontextprotocol/sdk/server/index.js');
const { StdioServerTransport } = await import('@modelcontextprotocol/sdk/server/stdio.js');
const { ListToolsRequestSchema, CallToolRequestSchema } = await import('@modelcontextprotocol/sdk/types.js');

const engineArg = process.argv.find((a) => a.startsWith('--engine='));
const engine = engineArg ? engineArg.slice('--engine='.length) : 'vm';
if (engine !== 'vm' && engine !== 'import') {
  process.stderr.write(`node-server: unknown engine ${engine}\n`);
  process.exit(2);
}

const ms = (t0) => Math.round((performance.now() - t0) * 1000) / 1000;
// Same formatter the host uses for a captured console call: node's own inspect,
// one line per argument list, so stdout is comparable to aetox's.


function sink() { return { out: [], err: [] }; }

function captureConsole(rec) {
  const to = (...a) => rec.out.push(a.map(inspect).join(' '));
  const te = (...a) => rec.err.push(a.map(inspect).join(' '));
  return { log: to, info: to, debug: to, warn: te, error: te, trace: te, dir: (v) => to(v) };
}

// A job's process stand-in for --engine=vm. It is not node's process: it carries
// what A1 §1 promises (argv, env, cwd) and nothing that would let a job reach the
// server.
function fakeProcess(file, args, cwd) {
  return {
    argv: ['node', file, ...args],
    env: {},
    cwd: () => cwd,
    platform: process.platform,
    arch: process.arch,
    version: process.version,
    pid: process.pid,
    exit: (code) => { throw new Error(`process.exit(${code})`); },
  };
}

const SCRIPT_OR_MODULE = /^\s*(import|export)\s/m;

// The two-phase build: every module of the graph is created in one context
// first, then the entry is linked once. Creating a module inside the linker
// cannot express zod's self-reference (`import "zod"` from inside zod), which
// resolves to a module that is still being linked.
async function moduleGraph(entryUrl, ctx) {
  const map = new Map();
  const spec = async (s, parent) => (s.startsWith('.') ? new URL(s, parent).href : await import.meta.resolve(s));
  const queue = [entryUrl];
  while (queue.length) {
    const url = queue.shift();
    if (map.has(url)) continue;
    const src = readFileSync(new URL(url), 'utf8');
    const mod = new vm.SourceTextModule(src, { context: ctx, identifier: url });
    map.set(url, mod);
    for (const req of mod.moduleRequests) {
      const abs = await spec(req.specifier, url);
      if (!map.has(abs)) queue.push(abs);
    }
  }
  const entry = map.get(entryUrl);
  await entry.link(async (s, ref) => map.get(await spec(s, ref.identifier)));
  return entry;
}

let importCounter = 0;

async function runVm(job, root, rec) {
  const file = path.resolve(root, job.entry);
  const source = readFileSync(file, 'utf8');
  const ctx = vm.createContext({
    console: captureConsole(rec),
    process: fakeProcess(file, job.args, root),
  });
  const timeout = Math.max(1, Number(job.timeout_ms) || 30000);
  if (SCRIPT_OR_MODULE.test(source)) {
    const mod = await moduleGraph(pathToFileURL(file).href, ctx);
    await mod.evaluate({ timeout });
  } else {
    vm.runInNewContext(source, ctx, { timeout, filename: file });
  }
}

// --engine=import: one fresh entry instance per call, dependencies warm after
// the first. The console and the clock are the server's, so they are swapped
// around the call and put back — calls are serial, which is what the transport
// gives anyway.
async function runImport(job, root, rec) {
  const file = path.resolve(root, job.entry);
  const saved = {};
  const capture = captureConsole(rec);
  for (const k of ['log', 'info', 'debug', 'warn', 'error', 'trace', 'dir']) {
    saved[k] = console[k];
    console[k] = capture[k];
  }
  try {
    await import(pathToFileURL(file).href + `?v=${++importCounter}`);
  } finally {
    for (const k of Object.keys(saved)) console[k] = saved[k];
  }
}

async function runJob(job) {
  const root = path.resolve(job.cwd || process.cwd());
  const rec = sink();
  const t0 = performance.now();
  let failure = null;
  try {
    if (engine === 'vm') await runVm(job, root, rec);
    else await runImport(job, root, rec);
  } catch (e) {
    const timedOut = e && (e.code === 'ERR_SCRIPT_EXECUTION_TIMEOUT' || /timed out/i.test(String(e.message)));
    failure = timedOut
      // A1 §3's kill shape, which is what aetox answers with, so a client can
      // branch on the same field whichever server it is talking to.
      ? { code: 'killed', message: 'killed: timeout', reason: 'timeout' }
      : { code: 'job.error', message: String((e && e.message) || e).split('\n')[0] };
    const stack = String((e && e.stack) || '');
    if (!timedOut && stack) rec.err.push(stack.split('\n').slice(0, 3).join('\n'));
  }
  const elapsed = ms(t0);
  return {
    ok: failure === null,
    ms: Math.round(elapsed * 1000) / 1000,
    runtime: 'node',
    stdout: rec.out.join('\n'),
    stderr: rec.err.join('\n'),
    failure,
  };
}

const server = new Server({ name: 'arena-node', version: '1.0.0' }, { capabilities: { tools: {} } });

server.setRequestHandler(ListToolsRequestSchema, async () => ({
  tools: [{
    name: 'run_js',
    description: 'Run one JavaScript file in this session and answer with its result object.',
    inputSchema: {
      type: 'object',
      properties: {
        entry: { type: 'string', description: 'the file to run, relative to the project root' },
        args: { type: 'array', items: { type: 'string' }, description: 'process.argv.slice(2)' },
        timeout_ms: { type: 'number', description: 'per-job wall limit' },
        max_heap_mb: { type: 'number', description: 'per-isolate V8 heap cap (accepted, not enforced by node)' },
        cwd: { type: 'string', description: "the job's working directory; entry resolves against it" },
      },
      required: ['entry'],
    },
  }],
}));

server.setRequestHandler(CallToolRequestSchema, async (req) => {
  if (req.params.name !== 'run_js') {
    return { content: [{ type: 'text', text: JSON.stringify({ ok: false, failure: { code: 'client:no-tool', message: `no tool ${req.params.name}` } }) }], isError: false };
  }
  const a = req.params.arguments || {};
  const job = {
    entry: a.entry,
    args: Array.isArray(a.args) ? a.args.map(String) : [],
    timeout_ms: a.timeout_ms,
    max_heap_mb: a.max_heap_mb,
    cwd: a.cwd,
  };
  if (!job.entry) {
    return { content: [{ type: 'text', text: JSON.stringify({ ok: false, ms: 0, runtime: 'node', stdout: '', stderr: '', failure: { code: 'client:bad-args', message: 'entry is required' } }) }], isError: false };
  }
  const result = await runJob(job);
  return { content: [{ type: 'text', text: JSON.stringify(result) }], isError: false };
});

process.stderr.write(`arena node-server: engine=${engine} node=${process.version} pid=${process.pid}\n`);
await server.connect(new StdioServerTransport());
