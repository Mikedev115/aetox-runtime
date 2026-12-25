// The gate of `aetox-rt py` (docs/adr/0006). Windows only.
//
//   node verify/python-lane.mjs [path of aetox-rt.exe]
//
// Every refusal has a control: the same act done with the person's own Python,
// or with the grant, works. So a green line cannot come from a file that is
// missing or a job that never ran. Needs `python` on PATH, with numpy for one case.
//
// exit 0 every case passed; 1 a case failed; 2 nothing to test here.
import { spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:net';
import { createInterface } from 'node:readline';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'win32') { console.log('python-lane: Windows only'); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const rt = path.resolve(process.argv[2] ?? path.join(root, 'bin', 'aetox-rt.exe'));
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'aetox-pylane-'));
const env = { ...process.env, AETOX_PY_HOMES: process.env.AETOX_PY_HOMES ?? path.join(root, '.aetox-rt', 'python'), LANE_SECRET: 'env-secret' };
const secret = path.join(work, 'secret.txt');
fs.writeFileSync(secret, 'BOUNDARY-SECRET');
let failed = 0, passed = 0;

const start = (cmd, args) => {
  const p = spawn(cmd, args, { env, windowsHide: true });
  p.text = { out: '', err: '' };
  p.stdout.setEncoding('utf8').on('data', (d) => (p.text.out += d));
  p.stderr.setEncoding('utf8').on('data', (d) => (p.text.err += d));
  p.done = new Promise((ok) => p.on('close', (code) => ok({ code, out: p.text.out.replaceAll('\r\n', '\n'), err: p.text.err })));
  return p;
};
const py = (...args) => start(rt, ['py', ...args]).done;
const own = (code) => start('python', ['-I', '-c', code]).done;
const q = (s) => JSON.stringify(s);
const acl = (d) => spawnSync('icacls', [d], { encoding: 'utf8' }).stdout;
const must = (ok, why) => { if (!ok) throw new Error(typeof why === 'string' ? why : JSON.stringify(why)); };

class Session {
  constructor(...args) {
    this.p = start(rt, ['py', '--session', ...args]);
    this.lines = []; this.waiting = [];
    createInterface({ input: this.p.stdout }).on('line', (l) => { const v = JSON.parse(l); const w = this.waiting.shift(); w ? w(v) : this.lines.push(v); });
    this.p.on('close', () => (this.closed = { ev: 'closed', err: this.p.text.err }) && this.waiting.splice(0).forEach((w) => w(this.closed)));
  }
  next() { return this.lines.length || this.closed ? Promise.resolve(this.lines.shift() ?? this.closed) : new Promise((ok) => this.waiting.push(ok)); }
  job(id, code, more = {}) { this.p.stdin.write(JSON.stringify({ v: 0, op: 'job.start', id, job: { code, ...more } }) + '\n'); return this.next(); }
  end() { this.p.stdin.end(); return this.p.done; }
}

const cases = {
  async 'output, arguments, exit code'() {
    const f = path.join(work, 'a.py');
    fs.writeFileSync(f, 'import sys\nprint("สวัสดี", sys.argv[1:], __name__)\nprint("e", file=sys.stderr)\nsys.exit(7)\n');
    const r = await py(f, 'x', '--y');
    must(r.code === 7 && r.out === "สวัสดี ['x', '--y'] __main__\n" && r.err.includes('e'), r);
  },
  async 'a traceback names the line of the job'() {
    const r = await py('-c', 'x = 1\nx / 0');
    must(r.code === 1 && /File "<string>", line 2/.test(r.err) && r.err.includes('ZeroDivisionError') && !r.err.includes('aetox_boot'), r);
  },
  async 'atexit, threads and pickles behave as in a program'() {
    const r = await py('-c', 'import atexit,threading,time,pickle\nclass A: pass\natexit.register(print,"bye")\nthreading.Thread(target=lambda:(time.sleep(.3),print("thread"))).start()\nprint(type(pickle.loads(pickle.dumps(A()))).__name__)');
    must(r.code === 0 && r.out === 'A\nthread\nbye\n', r);
  },
  async 'a file outside the grants cannot be read'() {
    const code = `print(open(${q(secret)}).read())`;
    const [c, r] = [await own(code), await py('-c', code)];
    must(c.out.includes('BOUNDARY-SECRET'), 'control'); must(r.code === 1 && r.err.includes('PermissionError') && !r.out.includes('BOUNDARY'), r);
  },
  async 'a file outside the grants cannot be written'() {
    const f = path.join(work, 'outside.txt'), r = await py('-c', `open(${q(f)},"w").write("x")`);
    must(r.code === 1 && r.err.includes('PermissionError') && !fs.existsSync(f), r);
  },
  async 'a granted folder is read and written, and its ACL comes back'() {
    const d = path.join(work, 'granted'); fs.mkdirSync(d); fs.writeFileSync(path.join(d, 'in.txt'), 'IN');
    const before = acl(d);
    const r = await py(`--allow-fs=${d}`, `--cwd=${d}`, '-c', 'open("out.txt","w").write(open("in.txt").read()+"-OUT")');
    must(r.code === 0 && fs.readFileSync(path.join(d, 'out.txt'), 'utf8') === 'IN-OUT', r);
    must(before === acl(d), 'the ACL of the folder changed');
  },
  async 'the home of the user and a drive are not grantable'() {
    for (const d of [os.homedir(), path.parse(work).root, process.env.SystemRoot]) { const r = await py(`--allow-fs=${d}`, '-c', 'print(1)'); must(r.code === 2 && r.err.includes('too wide'), r); }
  },
  async 'no network, not even to this computer'() {
    const s = createServer((c) => c.end('hi')); await new Promise((ok) => s.listen(0, '127.0.0.1', ok));
    const code = `import socket; print(socket.create_connection(("127.0.0.1",${s.address().port}),5).recv(9))`;
    const [c, r] = [await own(code), await py('-c', code)]; s.close();
    must(c.out.includes("b'hi'"), 'control'); must(r.code === 1 && !r.out.includes('hi'), r);
  },
  async 'no other program, unless a number of processes is given'() {
    const code = 'import subprocess; print(subprocess.run(["cmd","/c","echo","CHILD"],capture_output=True,text=True).stdout)';
    const r = await py('-c', code), c = await py('--max-procs=3', '-c', code);
    must(r.code === 1 && !r.out.includes('CHILD'), r); must(c.out.includes('CHILD'), c);
  },
  async 'another program is in the same container'() {
    const r = await py('--max-procs=3', '-c', `import subprocess; r=subprocess.run(["cmd","/c","type",${q(secret)}],capture_output=True,text=True); print(r.returncode,r.stdout)`);
    must(r.code === 0 && !r.out.includes('BOUNDARY') && !r.out.startsWith('0'), r);
  },
  async 'the environment is empty but for its grants'() {
    const code = 'import os; print(os.environ.get("LANE_SECRET"), "PATH" in os.environ)';
    const r = await py('-c', code), c = await py('--allow-env=LANE_SECRET', '-c', code);
    must(r.out === 'None False\n', r); must(c.out === 'env-secret False\n', c);
  },
  async 'memory above the cap is a MemoryError, below it works'() {
    const code = 'b=bytearray(300<<20); print(len(b)>>20)';
    const r = await py('--max-memory=200MB', '-c', code), c = await py('--max-memory=600MB', '-c', code);
    must(r.code === 1 && r.err.includes('MemoryError'), r); must(c.out === '300\n', c);
  },
  async 'a job that spins is killed at its limit'() {
    const t = Date.now(), r = await py('--timeout=1s', '-c', 'while True: pass');
    must(r.code === 1 && r.err.includes('killed: timeout') && Date.now() - t < 20000, r);
  },
  async 'a session: preload, answers, errors, limits'() {
    const s = new Session('--with=numpy', '--preload=numpy'); const r = await s.next();
    must(r.ev === 'ready' && r.sandbox === 'appcontainer', r);
    const a = await s.job(1, 'import sys; print("numpy" in sys.modules); import numpy as np; print(np.arange(5).sum())');
    must(a.ev === 'job.result' && a.id === 1 && a.ok && a.stdout === 'True\n10\n' && a.peak_mb > 0, a);
    const b = await s.job(2, 'raise ValueError("no")'); must(b.ev === 'job.error' && b.code === 'exit:1' && b.message === 'ValueError: no', b);
    const c = await s.job(3, 'print("before", flush=True)\nwhile 1: pass', { limits: { timeout_ms: 700 } }); must(c.ev === 'job.killed' && c.reason === 'timeout' && c.stdout === 'before\n', c);
    const d = await s.job(4, `x = "${'y'.repeat(300000)}"\nprint(len(x))\nimport sys; print(repr(sys.stdin.read()))`); must(d.stdout === "300000\n''\n", d);
    const e = await s.job(5, 'print("z"*3_000_000)'); must(e.ok && e.truncated && e.stdout.length === 1 << 20, [e.ev, e.stdout?.length]);
    s.p.stdin.write('{"op":"nope","id":9}\nnot json\n'); const f = [await s.next(), await s.next()]; must(f[0].id === 9 && f.every((x) => x.code === 'protocol'), f);
    must((await s.end()).code === 0, 'exit');
  },
  async 'an installed package needs no flag, and the next process has it ready'() {
    const code = 'import sys; had = "numpy" in sys.modules\nimport numpy as np\nprint(had, np.arange(5).sum())';
    const o = await py('-c', code); must(o.code === 0 && o.out === 'False 10\n', o);
    const s = new Session(); await s.next(); const a = await s.job(1, code); must(a.stdout === 'False 10\n', a);
    await s.job(2, 'pass'); await new Promise((ok) => setTimeout(ok, 1500)); const b = await s.job(3, code); must(b.stdout === 'True 10\n', b);
    const c = await s.job(4, 'import no_such_module_here'); must(c.message === "ModuleNotFoundError: No module named 'no_such_module_here'", c);
    const d = await s.job(5, 'import sys\nprint([m for m in sys.modules if m in ("this","antigravity")])\nimport this'); must(d.ok, d); const e = await s.job(6, 'print("only this")'); must(e.stdout === 'only this\n', e);
    await s.end();
  },
  async 'jobs without a pause all come back, in order'() {
    const s = new Session(); await s.next(); const n = 12, got = [];
    for (let i = 1; i <= n; i++) s.p.stdin.write(JSON.stringify({ op: 'job.start', id: i, job: { code: `import json; print(${i} * 2)` } }) + '\n');
    for (let i = 1; i <= n; i++) got.push(await s.next());
    must(got.every((r, i) => r.id === i + 1 && r.stdout === `${(i + 1) * 2}\n`), got); await s.end();
  },
  async 'MCP: run_python answers, refuses, reads a granted folder, is cancelled'() {
    const d = path.join(work, 'mcp'); fs.mkdirSync(d); fs.writeFileSync(path.join(d, 'in.txt'), 'IN'); fs.writeFileSync(path.join(d, 'p.py'), 'import sys\nprint(sys.argv[1:])\nraise KeyError("k")\n');
    const p = start(rt, ['mcp', `--cwd=${d}`, `--allow-fs=${d}`]); const wait = new Map(); let n = 0;
    createInterface({ input: p.stdout }).on('line', (l) => { const v = JSON.parse(l); wait.get(v.id)?.(v); });
    const send = (method, params) => { const id = ++n; p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n'); return new Promise((ok) => wait.set(id, ok)); };
    const run = async (a) => JSON.parse((await send('tools/call', { name: 'run_python', arguments: a })).result.content[0].text);
    await send('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'gate', version: '1' } });
    must((await send('tools/list', {})).result.tools.some((t) => t.name === 'run_python'), 'listed');
    const a = await run({ code: 'import numpy as np; print(np.arange(4).sum())' }); must(a.ok && a.stdout === '6\n' && a.failure === null, a);
    const b = await run({ file: 'p.py', args: ['x'] }); must(!b.ok && b.stdout === "['x']\n" && b.failure.code === 'error' && b.failure.message === "KeyError: 'k'" && b.failure.loc.file === 'p.py' && b.failure.loc.line === 3, b);
    const c = await run({ code: 'open("in.txt").read()' }); must(c.failure.message.startsWith('FileNotFoundError'), c);
    const e = await run({ code: `print(open(${q(path.join(d, 'in.txt'))}).read())` }); must(e.failure.message.startsWith('PermissionError'), e);
    const f = await run({ code: 'open("out.txt","w").write(open("in.txt").read()*2)', allow_fs: ['.'] }); must(f.ok && fs.readFileSync(path.join(d, 'out.txt'), 'utf8') === 'ININ', f);
    const g = await run({ code: '1', allow_fs: [work] }); must(g.failure.code.startsWith('denied: fs'), g);
    const h = await run({ code: 'while 1: pass', timeout_ms: 500 }); must(h.failure.code === 'killed' && h.failure.reason === 'timeout', h);
    const i = await run({}); must(i.failure.code === 'invalid-arguments', i); const k = await run({ code: 'import sys; sys.exit(4)' }); must(k.failure.code === 'exit:4', k);
    const t = Date.now(); send('tools/call', { name: 'run_python', arguments: { code: 'while 1: pass' } }); const id = n; await new Promise((ok) => setTimeout(ok, 800));
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/cancelled', params: { requestId: id } }) + '\n'); const l = await run({ code: 'print("after")' }); must(l.stdout === 'after\n' && Date.now() - t < 15000, l);
    p.stdin.end(); await p.done;
  },
  async 'nothing of one job is left for the next'() {
    const s = new Session(); await s.next();
    const a = await s.job(1, 'import os,builtins,tempfile\nbuiltins.left=1\nopen("left.txt","w").write("x")\nopen(os.path.join(tempfile.gettempdir(),"left.txt"),"w").write("x")\nprint(os.getcwd()); print(tempfile.gettempdir())');
    must(a.ok, a); const [cwd, tmp] = a.stdout.trim().split('\n');
    // The one after next too: the next was already waiting when this job ran.
    for (const id of [2, 3]) {
      const b = await s.job(id, `import os,builtins,tempfile\nprint(hasattr(builtins,"left"), os.listdir("."), os.path.exists(os.path.join(tempfile.gettempdir(),"left.txt")))\nfor d in (${q(cwd)},${q(tmp)}):\n  try: print(os.listdir(d))\n  except OSError as e: print("gone")`);
      must(b.stdout === 'False [] False\ngone\ngone\n', b);
    }
    await s.end(); must(!fs.existsSync(cwd) && !fs.existsSync(tmp), 'folders are left');
  },
  async 'a waiting process cannot look into the job that runs'() {
    const s = new Session('--pool=2'); await s.next();
    const slow = s.job(1, 'import os,time\nopen("mine.txt","w").write("x")\nprint(os.getcwd(),flush=True)\ntime.sleep(1)'); const cwd = (await slow).stdout.trim();
    const other = new Session(); await other.next();
    const s2 = new Session(); await s2.next(); const p = s2.job(1, 'import os,time\nopen("mine.txt","w").write("x")\ntime.sleep(4)');
    const dirs = fs.readdirSync(os.tmpdir()).filter((d) => d.startsWith(`aetox-py-${s2.p.pid}-`)).map((d) => path.join(os.tmpdir(), d));
    const r = await other.job(1, `import os\nfor d in ${q(dirs)}:\n  try: print("SEEN", os.listdir(d))\n  except PermissionError: print("denied")`);
    must(cwd && dirs.length && r.stdout === 'denied\n'.repeat(dirs.length), [dirs, r]);
    await p; await Promise.all([s.end(), other.end(), s2.end()]);
  },
  async 'a preload that fails is said before a job is taken'() {
    const r = await py('--session', '--preload=nosuchmodule'); must(r.code === 2 && r.err.includes("No module named 'nosuchmodule'") && r.out === '', r);
    const w = await py('--with=no-such-package-here', '-c', 'print(1)'); must(w.code === 2 && w.err.includes('is not installed'), w);
  },
  async 'its processes die with a parent that is killed'() {
    const s = new Session(); await s.next(); const j = s.job(1, 'import time; time.sleep(60)');
    await new Promise((ok) => setTimeout(ok, 700));
    const count = () => Number(spawnSync('powershell', ['-NoProfile', '-c', `@(Get-CimInstance Win32_Process -Filter "Name='python.exe'" | ? CommandLine -match 'aetox_boot' | ? ParentProcessId -eq ${s.p.pid}).Count`], { encoding: 'utf8' }).stdout);
    const before = count(); s.p.kill('SIGKILL'); await j; await new Promise((ok) => setTimeout(ok, 500));
    const after = count(); must(before >= 1 && after === 0, [before, after]);
    const left = () => fs.readdirSync(os.tmpdir()).filter((d) => d.startsWith(`aetox-py-${s.p.pid}-`)).length + fs.readdirSync(path.join(process.env.LOCALAPPDATA, 'Packages')).filter((d) => d.startsWith(`aetox.runtime.python.${s.p.pid}.`)).length;
    await py('-c', '0'); must(left() === 0, 'the next lane did not clear them');
  },
};

const only = process.env.ONLY; const queue = Object.entries(cases).filter(([n]) => !only || n.includes(only));
// The private homes are made first, by one process, so that no case pays for them.
await py('-c', 'import numpy');
await Promise.all([0, 1, 2].map(async () => {
  for (let c; (c = queue.shift()); ) {
    const t = Date.now();
    try { await c[1](); passed++; console.log(`PASS ${c[0]} (${Date.now() - t} ms)`); } catch (e) { failed++; console.log(`FAIL ${c[0]}: ${String(e.message).slice(0, 900)}`); }
  }
}));
fs.rmSync(work, { recursive: true, force: true });
console.log(`python-lane: ${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
