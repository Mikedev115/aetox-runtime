// The gate of `aetox-rt py` (docs/adr/0006), on Windows and Linux.
//
//   node verify/python-lane.mjs [path of aetox-rt]
//   PYTHON=/path/of/python3 node verify/python-lane.mjs ...
//
// Every refusal has a control: the same act done with the person's own Python,
// or with the grant, works. So a green line cannot come from a file that is
// missing or a job that never ran. Needs a Python with numpy; on Linux bwrap too.
//
// exit 0 every case passed; 1 a case failed; 2 nothing to test here.
import { spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:net';
import { createInterface } from 'node:readline';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const win = process.platform === 'win32';
if (!win && process.platform !== 'linux') { console.log('python-lane: Windows and Linux only'); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const rt = path.resolve(process.argv[2] ?? path.join(root, 'bin', win ? 'aetox-rt.exe' : 'aetox-rt'));
const PYTHON = process.env.PYTHON ?? (win ? 'python' : 'python3');
const SKIP = Symbol('skip');
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'aetox-pylane-'));
const env = { ...process.env, AETOX_PY_HOMES: process.env.AETOX_PY_HOMES ?? path.join(root, '.aetox-rt', 'python'), LANE_SECRET: `env-secret-${process.pid}` };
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
const py = (...args) => start(rt, ['py', `--python=${PYTHON}`, ...args]).done;
const own = (code) => start(PYTHON, ['-I', '-c', code]).done;
const q = (s) => JSON.stringify(s);
const acl = (d) => (win ? spawnSync('icacls', [d], { encoding: 'utf8' }).stdout : JSON.stringify([fs.statSync(d).mode, fs.statSync(d).uid]));
// What is not granted is refused on Windows and not there on Linux.
const NOFILE = win ? /PermissionError/ : /FileNotFoundError/;
const echo = win ? '["cmd","/c","echo","CHILD"]' : '["/bin/echo","CHILD"]';
const cat = (f) => (win ? `["cmd","/c","type",${q(f)}]` : `["/bin/cat",${q(f)}]`);
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const must = (ok, why) => { if (!ok) throw new Error(typeof why === 'string' ? why : JSON.stringify(why)); };

class Session {
  constructor(...args) {
    this.p = start(rt, ['py', `--python=${PYTHON}`, '--session', ...args]);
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
    must(c.out.includes('BOUNDARY-SECRET'), 'control'); must(r.code === 1 && NOFILE.test(r.err) && !r.out.includes('BOUNDARY'), r);
  },
  async 'a file outside the grants cannot be written'() {
    const f = path.join(work, 'outside.txt'), r = await py('-c', `open(${q(f)},"w").write("x")`);
    must(r.code === 1 && (win ? NOFILE : /FileNotFoundError|Read-only/).test(r.err) && !fs.existsSync(f), r);
  },
  async 'a granted folder is read and written, and its ACL comes back'() {
    const d = path.join(work, 'granted'); fs.mkdirSync(d); fs.writeFileSync(path.join(d, 'in.txt'), 'IN');
    const before = acl(d);
    const r = await py(`--allow-fs=${d}`, `--cwd=${d}`, '-c', 'open("out.txt","w").write(open("in.txt").read()+"-OUT")');
    must(r.code === 0 && fs.readFileSync(path.join(d, 'out.txt'), 'utf8') === 'IN-OUT', r);
    must(before === acl(d), 'the ACL of the folder changed');
  },
  async 'the home of the user and a drive are not grantable'() {
    for (const d of [os.homedir(), path.parse(work).root, ...(win ? [process.env.SystemRoot] : ['/usr', '/tmp', '/proc/self', `/run/user/${os.userInfo().uid}`, '/dev/shm'].filter((d) => fs.existsSync(d)))]) { const r = await py(`--allow-fs=${d}`, '-c', 'print(1)'); must(r.code === 2 && r.err.includes('too wide'), r); }
  },
  async 'no network, not even to this computer'() {
    const s = createServer((c) => c.end('hi')); await new Promise((ok) => s.listen(0, '127.0.0.1', ok));
    const code = `import socket; print(socket.create_connection(("127.0.0.1",${s.address().port}),5).recv(9))`;
    const [c, r] = [await own(code), await py('-c', code)]; s.close();
    must(c.out.includes("b'hi'"), 'control'); must(r.code === 1 && !r.out.includes('hi'), r);
  },
  async 'no other program, unless a number of processes is given'() {
    const code = `import subprocess; print(subprocess.run(${echo},capture_output=True,text=True).stdout)`;
    const r = await py('-c', code), c = await py('--max-procs=3', '-c', code);
    must(r.code === 1 && !r.out.includes('CHILD'), r); must(c.out.includes('CHILD'), c);
  },
  async 'another program is in the same container'() {
    const r = await py('--max-procs=3', '-c', `import subprocess; r=subprocess.run(${cat(secret)},capture_output=True,text=True); print(r.returncode,r.stdout)`);
    must(r.code === 0 && !r.out.includes('BOUNDARY') && !r.out.startsWith('0'), r);
  },
  async 'the environment is empty but for its grants'() {
    const code = 'import os; print(os.environ.get("LANE_SECRET"), "PATH" in os.environ)';
    const r = await py('-c', code), c = await py('--allow-env=LANE_SECRET', '-c', code);
    must(r.out === 'None False\n', r); must(c.out === `${env.LANE_SECRET} False\n`, c);
  },
  async 'BLAS is held to four threads, unless the person says otherwise'() {
    const code = 'import os; print(os.environ["OPENBLAS_NUM_THREADS"])', r = await py('-c', code);
    must(Number(r.out) >= 1 && Number(r.out) <= 4, r);
    env.OPENBLAS_NUM_THREADS = '7'; try { const c = await py('--allow-env=OPENBLAS_NUM_THREADS', '-c', code); must(c.out === '7\n', c); } finally { delete env.OPENBLAS_NUM_THREADS; }
  },
  async 'a small extra comes with its package, a large one and one for developers are named'() {
    // An environment with packages of our own: aa imports the others only when it is asked to.
    const d = path.join(work, 'extras'), exe = win ? path.join(d, 'Scripts', 'python.exe') : path.join(d, 'bin', 'python3');
    const v = await start(PYTHON, ['-m', 'venv', '--without-pip', d]).done; if (v.code) return SKIP;
    const site = win ? path.join(d, 'Lib', 'site-packages') : path.join(d, 'lib', fs.readdirSync(path.join(d, 'lib'))[0], 'site-packages');
    const put = (name, body, size, requires = []) => {
      const info = path.join(site, `${name}-1.0.dist-info`); fs.mkdirSync(info, { recursive: true });
      fs.writeFileSync(path.join(site, `${name}.py`), body);
      fs.writeFileSync(path.join(info, 'METADATA'), `Metadata-Version: 2.1\nName: ${name}\nVersion: 1.0\n${requires.map((r) => `Requires-Dist: ${r}\n`).join('')}`);
      fs.writeFileSync(path.join(info, 'RECORD'), `${name}.py,,${size}\n${name}-1.0.dist-info/METADATA,,\n${name}-1.0.dist-info/RECORD,,\n`);
    };
    put('aa', 'def use(n): return __import__(n).x\n', 40, ['small ; extra == "draw"', 'large>=1 ; extra == "all"', "linter ; extra == 'dev'", 'absent ; extra == "draw"']);
    put('small', 'import below\nx = below.x\n', 40, ['below']); put('below', 'x = 42\n', 10); put('large', 'x = 43\n', 60 << 20); put('linter', 'x = 44\n', 10);
    const run = (...a) => start(rt, ['py', `--python=${exe}`, ...a]).done;
    const r = await run('-c', 'import aa; print(aa.use("small"))'); must(r.out === '42\n', r);
    for (const [n, x] of [['large', 43], ['linter', 44]]) {
      const code = `import aa; print(aa.use("${n}"))`, m = await run('-c', code), w = await run(`--with=${n}`, '-c', code);
      must(w.out === `${x}\n`, w);
      if (win) must(m.code === 1 && m.err.includes(`--with=${n}`) && m.err.includes('ModuleNotFoundError'), m); else must(m.out === `${x}\n`, m);
    }
    const none = await run('-c', 'import nowhere'); must(none.code === 1 && !none.err.includes('--with'), none);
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
    must(r.ev === 'ready' && r.sandbox === (win ? 'appcontainer' : 'bubblewrap'), r);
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
  async 'a job that imports more than one command line holds leaves the session well'() {
    const d = path.join(work, 'many'); if (spawnSync(PYTHON, ['-m', 'venv', '--without-pip', d]).status) return SKIP;
    const site = win ? path.join(d, 'Lib', 'site-packages') : path.join(d, 'lib', fs.readdirSync(path.join(d, 'lib'))[0], 'site-packages'), names = Array.from({ length: 150 }, (_, i) => `many_${i}_${'x'.repeat(80)}`);
    for (const n of names) { fs.writeFileSync(path.join(site, `${n}.py`), 'v = 1\n'); const i = path.join(site, `${n}-1.0.dist-info`); fs.mkdirSync(i); fs.writeFileSync(path.join(i, 'METADATA'), `Metadata-Version: 2.1\nName: ${n}\nVersion: 1.0\n`); fs.writeFileSync(path.join(i, 'RECORD'), `${n}.py,,\n${n}-1.0.dist-info/METADATA,,\n${n}-1.0.dist-info/RECORD,,\n`); }
    const s = new Session(`--python=${win ? path.join(d, 'Scripts', 'python.exe') : path.join(d, 'bin', 'python3')}`); await s.next();
    const a = await s.job(1, names.map((n) => `import ${n}`).join('\n') + '\nprint("all")'); must(a.stdout === 'all\n', a);
    for (let i = 2; i < 6; i++) { const r = await s.job(i, `import json; print(${i})`); must(r.ok && r.stdout === `${i}\n`, r); }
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
    const e = await run({ code: `print(open(${q(path.join(d, 'in.txt'))}).read())` }); must(NOFILE.test(e.failure.message), e);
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
      must(b.stdout === (win ? 'False [] False\ngone\ngone\n' : "False [] False\n[]\n['job']\n"), b);
    }
    await s.end(); must(win ? !fs.existsSync(cwd) && !fs.existsSync(tmp) : !fs.existsSync(cwd) && !fs.existsSync(path.join(tmp, 'left.txt')), 'files are left');
  },
  async 'a waiting process cannot look into the job that runs'() {
    if (!win) return SKIP; // its files are in a file system of its own: see 'nothing of this computer'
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
    const mark = `LANE_SECRET=${env.LANE_SECRET}`;
    const s = new Session('--allow-env=LANE_SECRET'); await s.next(); const j = s.job(1, 'import time; time.sleep(60)');
    await new Promise((ok) => setTimeout(ok, 700));
    // The pipes of the session close with it, so its children are counted by what they are.
    const inside = () => fs.readdirSync('/proc').filter((p) => /^\d+$/.test(p)).filter((p) => { try { return fs.readFileSync(`/proc/${p}/cmdline`, 'utf8').includes('/aetox/boot.py') && fs.readFileSync(`/proc/${p}/environ`, 'utf8').includes(mark); } catch { return false; } }).length;
    const count = () => !win ? inside() : Number(spawnSync('powershell', ['-NoProfile', '-c', `@(Get-CimInstance Win32_Process -Filter "Name='python.exe'" | ? CommandLine -match 'aetox_boot' | ? ParentProcessId -eq ${s.p.pid}).Count`], { encoding: 'utf8' }).stdout);
    const before = count(); s.p.kill('SIGKILL'); await j; await new Promise((ok) => setTimeout(ok, 500));
    const after = count(); must(before >= 1 && after === 0, [before, after]); if (!win) return;
    const left = () => fs.readdirSync(os.tmpdir()).filter((d) => d.startsWith(`aetox-py-${s.p.pid}-`)).length + fs.readdirSync(path.join(process.env.LOCALAPPDATA, 'Packages')).filter((d) => d.startsWith(`aetox.runtime.python.${s.p.pid}.`)).length;
    await py('-c', '0'); must(left() === 0, 'the next lane did not clear them');
  },
};

// What only Linux has to hold back. Each control is the same code outside.
const linux = {
  async 'nothing of this computer is seen: files, processes, sockets, its name for us'() {
    // An environment in the home shows the folders on its way, and nothing beside them.
    const mine = fs.readdirSync(os.homedir(), { withFileTypes: true }).find((e) => e.isFile()); must(mine, 'control: a file in the home');
    const code = `import os\nprint(sorted(p for p in os.listdir("/proc") if p.isdigit()), [os.path.exists(p) for p in ("/run","/sys","/var","/root","/mnt","/etc/passwd",${q(path.join(os.homedir(), mine.name))})], os.listdir("/tmp"))`;
    const r = await py('-c', code); must(r.out === `['1'] [${Array(7).fill('False').join(', ')}] ['job']\n`, r);
  },
  async 'no vsock: it leads out of an empty network'() {
    const code = 'import socket\ntry: socket.socket(40, socket.SOCK_STREAM); print("made")\nexcept OSError as e: print(e.errno)';
    const [c, r] = [await own(code), await py('-c', code)]; must(r.out === '97\n', r); if (c.out !== 'made\n') return SKIP;
  },
  async 'no keyring, namespace, ptrace, io_uring, memfd'() {
    const n = process.arch === 'x64' ? { keyctl: 250, unshare: 272, ptrace: 101, memfd: 319, mount: 165 } : { keyctl: 219, unshare: 97, ptrace: 117, memfd: 279, mount: 40 };
    const calls = `(${n.keyctl},0,-3,0),(${n.unshare},0x10000000),(${n.ptrace},0),(${n.mount},0,0,0,0),(425,1,0),(${n.memfd},b"x",0),(435,0,0)`;
    const code = `import ctypes\nl=ctypes.CDLL(None,use_errno=True)\nfor n,*a in (${calls}):\n  r=l.syscall(n,*a); print(ctypes.get_errno() if r<0 else "ok",end=" ")`;
    const r = await py('--max-procs=4', '-c', code); must(r.out === '1 1 1 1 1 38 38 ', r);
    const c = await own(code.replace('),(425', '),(425').replace(`(${n.ptrace},0),`, '')); must(c.out.includes('ok'), c);
  },
  async 'shared memory counts, and ends the job'() {
    const code = 'import mmap,time\nm=mmap.mmap(-1,600<<20)\nfor i in range(0,600<<20,4096): m[i]=1\ntime.sleep(1); print("held")';
    const r = await py('--max-memory=200MB', '-c', code), c = await py('--max-memory=1000MB', '-c', code);
    must(r.code === 1 && r.err.includes('killed: memory') && !r.out.includes('held'), r); must(c.out === 'held\n', c);
  },
  async 'files in memory stop at the limit'() {
    const code = 'try:\n  with open("/tmp/x","wb") as f:\n    for _ in range(400): f.write(b"x"*(1<<20))\n  print("written")\nexcept OSError as e: print(e.errno)';
    const r = await py('--max-memory=200MB', '-c', code), c = await py('--max-memory=600MB', '-c', code); must(r.out === '28\n', r); must(c.out === 'written\n', c);
  },
  async 'more processes than given end the job'() {
    const code = 'import os,time\nfor _ in range(5):\n  if os.fork()==0: time.sleep(5); os._exit(0)\ntime.sleep(1); print("all")';
    const r = await py('--max-procs=3', '-c', code), c = await py('--max-procs=8', '-c', code); must(r.err.includes('killed: processes') && !r.out.includes('all'), r); must(c.out === 'all\n', c);
  },
  async 'a process that left its session ends with the job'() {
    const mark = `gone-${process.pid}`, d = path.join(work, 'left'); fs.mkdirSync(d);
    const r = await py('--max-procs=4', `--allow-fs=${d}`, `--cwd=${d}`, '-c', `import os,time\nif os.fork()==0:\n  os.setsid()\n  if os.fork()==0:\n    time.sleep(1.5); open("${mark}","w").write("x")\n  os._exit(0)\ntime.sleep(.3)`);
    await sleep(2200); must(r.code === 0 && !fs.existsSync(path.join(d, mark)), r);
  },
  async 'packages and the system are read-only, also inside a granted project'() {
    const d = path.join(work, 'venvproject'); fs.mkdirSync(d);
    must(spawnSync(PYTHON, ['-m', 'venv', '--without-pip', path.join(d, '.venv')]).status === 0, 'venv');
    const site = path.join(d, '.venv', 'lib', fs.readdirSync(path.join(d, '.venv', 'lib'))[0], 'site-packages'); fs.writeFileSync(path.join(site, 'mine.py'), 'x = 41\n');
    const code = `import mine,os\nprint(mine.x+1)\nopen(${q(path.join(d, 'ok.txt'))},"w").write("x")\nfor f in (${q(path.join(site, 'mine.py'))},"/usr/x","/x","/aetox/boot.py","/aetox/pyc/x"):\n  try: open(f,"a").write("y"); print("WROTE",f)\n  except OSError as e: print(e.errno,end=" ")`;
    const r = await start(rt, ['py', `--python=${path.join(d, '.venv', 'bin', 'python3')}`, `--allow-fs=${d}`, '-c', code]).done;
    must(r.code === 0 && r.out === '42\n30 30 30 30 30 ' && fs.existsSync(path.join(d, 'ok.txt')) && fs.readFileSync(path.join(site, 'mine.py'), 'utf8') === 'x = 41\n', r);
  },
  async 'without bubblewrap it refuses, and with a wrong one'() {
    const run = (PATH) => new Promise((ok) => { const p = spawn(rt, ['py', `--python=${spawnSync('which', [PYTHON], { encoding: 'utf8' }).stdout.trim()}`, '-c', 'print("RAN")'], { env: { ...env, PATH } }); let t = ''; p.stdout.on('data', (d) => (t += d)); p.stderr.on('data', (d) => (t += d)); p.on('close', (code) => ok({ code, t })); });
    const d = path.join(work, 'bin'); fs.mkdirSync(d); fs.writeFileSync(path.join(d, 'bwrap'), '#!/bin/sh\necho "bwrap: no permission to make a namespace" >&2; exit 1\n', { mode: 0o755 });
    const a = await run('/nonexistent'), b = await run(d);
    must(a.code === 2 && a.t.includes('needs bubblewrap') && !a.t.includes('RAN'), a); must(b.code === 2 && b.t.includes('no permission to make') && !b.t.includes('RAN'), b);
  },
  async 'an open file of the caller does not come in'() {
    const code = 'import os\nprint(sorted(int(f) for f in os.listdir("/proc/self/fd"))[:9])';
    const p = spawn('/bin/sh', ['-c', 'exec 7<"$1"; shift; exec "$@"', 'sh', secret, rt, 'py', `--python=${PYTHON}`, '-c', code], { env }); let out = ''; p.stdout.on('data', (d) => (out += d)); await new Promise((ok) => p.on('close', ok));
    must(/^\[0, 1, 2, 3\]/.test(out), out); // 3 is the folder that is being listed
  },
  async 'a program that crashes says its signal'() {
    const r = await py('-c', 'import ctypes; ctypes.string_at(0)'); must(r.code === 139, r);
  },
  async 'Ctrl-C ends the job and says so'() {
    const p = start(rt, ['py', `--python=${PYTHON}`, '-c', 'print("on",flush=True)\nwhile 1: pass']); while (!p.text.out.includes('on')) await sleep(20);
    p.kill('SIGINT'); const r = await p.done; must(r.code === 1 && r.err.includes('killed: canceled'), r);
  },
};
if (!win) Object.assign(cases, linux);

const only = process.env.ONLY; const queue = Object.entries(cases).filter(([n]) => !only || n.includes(only));
// The private homes are made first, by one process, so that no case pays for them.
await py('-c', 'import numpy');
await Promise.all([0, 1, 2].map(async () => {
  for (let c; (c = queue.shift()); ) {
    const t = Date.now();
    try { const r = await c[1](); if (r === SKIP) { console.log(`SKIP ${c[0]}`); continue; } passed++; console.log(`PASS ${c[0]} (${Date.now() - t} ms)`); } catch (e) { failed++; console.log(`FAIL ${c[0]}: ${String(e.message).slice(0, 900)}`); }
  }
}));
fs.rmSync(work, { recursive: true, force: true });
console.log(`python-lane: ${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
