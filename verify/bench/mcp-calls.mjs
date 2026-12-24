// What one `run_js` call costs in a session, and what the session weighs.
//
//   node verify/bench/mcp-calls.mjs [--rounds=3] [--calls=100] [--old=PATH] [--think=MS] [--idle=MS]
//
// Two rules keep the numbers honest:
//
//   * a call counts only when it ran. The job prints a fresh random number, so an
//     answer that repeats the last one, or prints nothing, is a call that did not
//     run, and `ran` says how many did;
//   * zod is measured twice. The MCP SDK the node arms run on imports the
//     project's zod for itself, so for them `zod.mjs` imports a package that is
//     already loaded. `zod-own.mjs` imports a copy no server has loaded;
//   * memory is the process tree's. The front door and its host are two
//     processes, and the front door alone is the small one.
//
// `--think` waits that long before every call, the first included, which is what
// an agent does: it writes a file between two runs. The wait is in no number.
//
// Every arm's session is open at once and they take turns call by call, so what
// else the machine is doing falls on all of them alike. The order rotates. `--old` adds another aetox-rt binary for a before/after. The node arms
// are verify/arena/node-server.mjs, the arena's own opponent; it needs the MCP
// SDK in .aetox-rt/ai-proj (pwsh -File verify/ai-smoke.ps1 -InstallOnly).

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const opt = Object.fromEntries(process.argv.slice(2).map((a) => a.replace(/^--/, '').split('=')));
const rounds = Number(opt.rounds || 3);
const calls = Number(opt.calls || 100);
const think = Number(opt.think || 0);
const win = process.platform === 'win32';
const bin = path.join(root, 'bin', win ? 'aetox-rt.exe' : 'aetox-rt');
const proj = path.join(root, '.aetox-rt', 'ai-proj');
const dir = path.join(proj, '.bench-calls');
if (!fs.existsSync(path.join(proj, 'node_modules', 'zod'))) {
  console.error('no zod in .aetox-rt/ai-proj (pwsh -File verify/ai-smoke.ps1 -InstallOnly)');
  process.exit(2);
}
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(path.join(dir, 'hello.mjs'), 'console.log(Math.random());\n');
fs.writeFileSync(path.join(dir, 'zod.mjs'), "import { z } from 'zod'; console.log(z.number().parse(Math.random()));\n");
fs.writeFileSync(path.join(dir, 'zod-own.mjs'), "import { z } from 'zod-own'; console.log(z.number().parse(Math.random()));\n");
const own = path.join(dir, 'node_modules', 'zod-own');
fs.cpSync(fs.realpathSync(path.join(proj, 'node_modules', 'zod')), own, { recursive: true });
const manifest = path.join(own, 'package.json');
fs.writeFileSync(manifest, JSON.stringify({ ...JSON.parse(fs.readFileSync(manifest, 'utf8')), name: 'zod-own' }));
// Beside node_modules, where its own `import '@modelcontextprotocol/sdk'` resolves.
const nodeServer = path.join(dir, 'node-server.mjs');
fs.copyFileSync(path.join(root, 'verify', 'arena', 'node-server.mjs'), nodeServer);

const nodeArm = (engine) => [process.execPath, ['--experimental-vm-modules', '--no-warnings', nodeServer, `--engine=${engine}`]];
const arms = {
  ...(opt.old ? { 'aetox old': [opt.old, ['mcp', '--cwd', proj]], 'old --clean': [opt.old, ['mcp', '--clean', '--cwd', proj]] } : {}),
  'aetox': [bin, ['mcp', '--cwd', proj]],
  'aetox --clean': [bin, ['mcp', '--clean', '--cwd', proj]],
  'node import': nodeArm('import'),
  'node vm': nodeArm('vm'),
};

/** Resident MB of a process and everything under it. */
function treeRss(pid) {
  const rows = win
    ? JSON.parse(execFileSync('powershell', ['-NoProfile', '-Command', 'Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,WorkingSetSize | ConvertTo-Json -Compress'], { maxBuffer: 1 << 26 }))
        .map((p) => [p.ProcessId, p.ParentProcessId, p.WorkingSetSize])
    : execFileSync('ps', ['-eo', 'pid=,ppid=,rss=']).toString().trim().split('\n').map((l) => l.trim().split(/\s+/).map(Number)).map(([a, b, kb]) => [a, b, kb * 1024]);
  const tree = new Set([pid]);
  for (let grew = true; grew; ) {
    grew = false;
    for (const [p, parent] of rows) if (tree.has(parent) && !tree.has(p)) (tree.add(p), (grew = true));
  }
  return { mb: rows.filter(([p]) => tree.has(p)).reduce((n, r) => n + r[2], 0) / 1048576, procs: tree.size };
}

async function open([cmd, args]) {
  const t0 = performance.now();
  const child = spawn(cmd, args, { cwd: proj, stdio: ['pipe', 'pipe', 'ignore'] });
  const waiting = new Map();
  let id = 0;
  readline.createInterface({ input: child.stdout }).on('line', (l) => {
    const m = JSON.parse(l);
    waiting.get(m.id)?.(m);
  });
  const rpc = (method, params) => new Promise((resolve, reject) => {
    const late = setTimeout(() => reject(new Error(`${method}: no answer in 30 s`)), 30_000);
    waiting.set(++id, (m) => (clearTimeout(late), resolve(m)));
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  await rpc('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'mcp-calls', version: '1' } });
  const start = performance.now() - t0;
  child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
  const s = { start, ms: [], ran: 0, last: '', pid: child.pid };
  s.call = async (entry) => {
    const t = performance.now();
    const m = await rpc('tools/call', { name: 'run_js', arguments: { entry: `.bench-calls/${entry}` } });
    s.ms.push(performance.now() - t);
    const out = JSON.parse(m.result.content[0].text).stdout.trim();
    if (/^\d\.\d+/.test(out) && out !== s.last) s.ran++;
    s.last = out;
  };
  s.close = async () => {
    s.rss = treeRss(child.pid);
    child.stdin.end();
    await new Promise((r) => (child.exitCode === null ? (child.once('exit', r), setTimeout(() => child.kill(), 3000).unref()) : r()));
  };
  return s;
}

const pct = (xs, p) => [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * p))];
const med = (xs) => pct(xs, 0.5);
const names = Object.keys(arms);
if (opt.idle) {
  // A session that is connected and waiting: nothing has been called.
  const live = {};
  for (const n of names) live[n] = await open(arms[n]);
  await new Promise((r) => setTimeout(r, Number(opt.idle)));
  for (const n of names) live[n].idle = treeRss(live[n].pid);
  console.log(`tree MB of a session ${opt.idle} ms after it connected, no call made`);
  for (const n of names) console.log(`${n.padEnd(15)}${live[n].idle.mb.toFixed(1).padStart(9)}`);
  for (const n of names) await live[n].close();
}
console.log(`${rounds} rounds x ${calls} calls, ${think} ms before each, node ${process.version}, ${process.platform}`);
for (const entry of ['hello.mjs', 'zod.mjs', 'zod-own.mjs']) {
  const got = Object.fromEntries(names.map((a) => [a, []]));
  for (let r = 0; r < rounds; r++) {
    const live = {};
    for (const n of names) live[n] = await open(arms[n]);
    for (let i = 0; i < calls; i++) {
      for (let k = 0; k < names.length; k++) {
        if (think) await new Promise((r) => setTimeout(r, think));
        await live[names[(k + i + r) % names.length]].call(entry);
      }
    }
    for (const n of names) {
      await live[n].close();
      got[n].push(live[n]);
    }
  }
  console.log(`\n${entry}`);
  console.log(`${'arm'.padEnd(15)}${'ran'.padStart(9)}${'p50 ms'.padStart(9)}${'p10 ms'.padStart(9)}${'p90 ms'.padStart(9)}${'first ms'.padStart(10)}${'start ms'.padStart(10)}${'tree MB'.padStart(9)}  p50 per round`);
  for (const [name, rs] of Object.entries(got)) {
    const rest = rs.flatMap((r) => r.ms.slice(1));
    console.log(
      name.padEnd(15) + `${rs.reduce((n, r) => n + r.ran, 0)}/${rounds * calls}`.padStart(9) +
        med(rest).toFixed(2).padStart(9) + pct(rest, 0.1).toFixed(2).padStart(9) + pct(rest, 0.9).toFixed(2).padStart(9) +
        med(rs.map((r) => r.ms[0])).toFixed(1).padStart(10) + med(rs.map((r) => r.start)).toFixed(1).padStart(10) +
        med(rs.map((r) => r.rss.mb)).toFixed(1).padStart(9) + '  ' + rs.map((r) => med(r.ms.slice(1)).toFixed(2)).join(' '),
    );
  }
}
fs.rmSync(dir, { recursive: true, force: true });
