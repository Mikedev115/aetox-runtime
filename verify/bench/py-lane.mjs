// What `aetox-rt py` costs and gains against the person's own `python -I -c`.
//
//   node verify/bench/py-lane.mjs [aetox-rt] [--rounds=9] [--think=1200]
//   PYTHON=/path/of/python3 node verify/bench/py-lane.mjs ...
//
// The rounds are interleaved, so a machine doing other work slows every row.
// Every answer is checked. "with a pause" leaves the session --think ms between
// two jobs, as an agent does; "one after the other" does not, and then a job
// waits for the imports of its own process.
import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(path.dirname(fileURLToPath(import.meta.url))));
const win = process.platform === 'win32', PYTHON = process.env.PYTHON ?? (win ? 'python' : 'python3');
const opt = (k, d) => Number(process.argv.find((a) => a.startsWith(`--${k}=`))?.split('=')[1] ?? d);
const rt = process.argv.slice(2).find((a) => !a.startsWith('--')) ?? path.join(root, 'bin', win ? 'aetox-rt.exe' : 'aetox-rt');
const rounds = opt('rounds', 9), think = opt('think', 1200);
const env = { ...process.env, AETOX_PY_HOMES: process.env.AETOX_PY_HOMES ?? path.join(root, '.aetox-rt', 'python') };
const code = 'import numpy as np; print(np.arange(10).sum())', want = '45';
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const once = (cmd, args) => new Promise((ok, no) => {
  const t = performance.now(), p = spawn(cmd, args, { env, windowsHide: true }); let out = '';
  p.stdout.on('data', (d) => (out += d)); p.stderr.on('data', (d) => (out += d));
  p.on('close', () => (out.trim() === want ? ok(performance.now() - t) : no(new Error(out))));
});
const session = async () => {
  const p = spawn(rt, ['py', `--python=${PYTHON}`, '--session'], { env, windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] });
  const lines = [], waiting = [];
  createInterface({ input: p.stdout }).on('line', (l) => { const w = waiting.shift(); w ? w(JSON.parse(l)) : lines.push(JSON.parse(l)); });
  const next = () => (lines.length ? Promise.resolve(lines.shift()) : new Promise((ok) => waiting.push(ok)));
  await next(); let id = 0;
  return { p, async job() { const t = performance.now(); p.stdin.write(JSON.stringify({ op: 'job.start', id: ++id, job: { code } }) + '\n'); const r = await next(); if (r.stdout?.trim() !== want) throw new Error(JSON.stringify(r)); return performance.now() - t; } };
};
await once(rt, ['py', `--python=${PYTHON}`, '-c', code]);                                 // the private home is made once, and not counted
const s = await session(), R = {}; await s.job(); await s.job();     // it learns what these jobs import
const add = (k, v) => (R[k] ??= []).push(v);
for (let i = 0; i < rounds; i++) {
  await sleep(think); add('session, with a pause', await s.job());
  add('session, one after the other', await s.job());
  add('python -I -c, unconfined', await once(PYTHON, ['-I', '-c', code]));
  add('aetox-rt py -c, confined', await once(rt, ['py', `--python=${PYTHON}`, '-c', code]));
}
await sleep(think);
const mem = !win ? spawnSync('sh', ['-c', `p=${s.p.pid}; while [ -n "$p" ]; do ps -o comm=,rss= -p $p; p=$(pgrep -d, -P $p); done`], { encoding: 'utf8' }).stdout.trim() + ' (KB resident)' : spawnSync('powershell', ['-NoProfile', '-c', `Get-CimInstance Win32_Process | ? { $_.ParentProcessId -eq ${s.p.pid} -or $_.ProcessId -eq ${s.p.pid} } | ? Name -ne 'conhost.exe' | % { $_.Name + ' ' + [math]::Round($_.WorkingSetSize/1MB,1) + ' MB resident, ' + [math]::Round($_.PageFileUsage/1KB,1) + ' MB committed' }`], { encoding: 'utf8' }).stdout.trim();
s.p.stdin.end();
for (const [k, v] of Object.entries(R)) { v.sort((a, b) => a - b); console.log(`${k.padEnd(32)} median ${v[v.length >> 1].toFixed(1).padStart(7)} ms   min ${v[0].toFixed(1).padStart(7)}   max ${v.at(-1).toFixed(1).padStart(7)}   n=${v.length}`); }
console.log('waiting session:\n' + mem);
