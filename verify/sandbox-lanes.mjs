// The gate of the sandbox around Node, go and cargo, and of what an agent is told when
// this runtime, and not its program, is the reason (docs/adr/0007).
//
//   node verify/sandbox-lanes.mjs [path of aetox-rt]
//   ONLY=go node verify/sandbox-lanes.mjs ...      the groups with that in their name
//
// Every refusal has a control: the same act without the sandbox works. So a green line
// cannot come from a file that is missing or a program that never ran. Groups whose
// tool is not installed are skipped by name.
//
// exit 0 every case passed; 1 a case failed; 2 nothing to test here.
import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const win = process.platform === 'win32';
if (!win && process.platform !== 'linux') { console.log('sandbox-lanes: Windows and Linux only'); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const rt = path.resolve(process.argv[2] ?? path.join(root, 'bin', win ? 'aetox-rt.exe' : 'aetox-rt'));
// Under the home, as a project is: on Linux the sandbox has a /tmp of its own.
const work = fs.realpathSync(fs.mkdtempSync(path.join(win ? os.tmpdir() : os.homedir(), 'aetox box lanes-')));   // with a space, on purpose
const outside = path.join(work, 'outside');
fs.mkdirSync(outside);
const secret = path.join(outside, 'secret.txt');
fs.writeFileSync(secret, 'BOUNDARY-SECRET');
const env = { ...process.env, LANE_SECRET: 'env-secret' };
for (const k of ['AETOX_SANDBOX', 'CARGO_TARGET_DIR', 'GOFLAGS', 'NODE_OPTIONS']) delete env[k];
const q = (s) => JSON.stringify(s);

let failed = 0, passed = 0;
const check = (name, ok, why = '') => {
  if (ok) passed++; else failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : `\n     ${(typeof why === 'string' ? why : JSON.stringify(why)).slice(0, 1400)}`}`);
};
const project = (name, files) => {
  const dir = path.join(work, name);
  for (const [f, text] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }); fs.writeFileSync(path.join(dir, f), text); }
  return dir;
};
const start = (cmd, args, cwd, more = {}) => new Promise((ok) => {
  const p = spawn(cmd, args, { cwd, env: { ...env, ...more }, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '', err = '';
  p.stdout.on('data', (d) => (out += d)); p.stderr.on('data', (d) => (err += d));
  p.on('error', (e) => ok({ code: -1, out, err: String(e) }));
  p.on('close', (code) => ok({ code, out, err }));
});

class Session {
  constructor(dir, ...flags) {
    this.p = spawn(rt, ['mcp', '--cwd', dir, ...flags], { cwd: dir, env, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'] });
    this.waiting = new Map(); this.n = 0;
    createInterface({ input: this.p.stdout }).on('line', (l) => { const m = JSON.parse(l); this.waiting.get(m.id)?.(m); });
  }
  call(name, args) {
    const id = ++this.n;
    const answer = new Promise((ok, no) => {
      const t = setTimeout(() => no(new Error(`${name} ${q(args)}: no answer in 60 s`)), 60_000);
      this.waiting.set(id, (m) => (clearTimeout(t), ok(JSON.parse(m.result?.content[0].text ?? q(m)))));
    });
    this.p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method: 'tools/call', params: { name, arguments: args } }) + '\n');
    return answer;
  }
  js(entry, more = {}) { return this.call('run_js', { entry, ...more }); }
  end() { this.p.stdin.end(); return new Promise((ok) => (this.p.exitCode === null ? this.p.once('exit', ok) : ok())); }
}

// What a program tries; `NAME ok` for each that worked.
const tries = `
const t = (n, f) => { try { f(); console.log(n + ' ok'); } catch (e) { console.log(n + ' refused'); } };
t('inside', () => { fs.readFileSync('mine.txt'); fs.writeFileSync('made.txt', 'x'); });
t('read', () => fs.readFileSync(${q(secret)}));
t('write', () => fs.writeFileSync(${q(path.join(outside, 'made.txt'))}, 'x'));
t('link', () => fs.readFileSync('link/secret.txt'));
t('git', () => fs.writeFileSync('.git/hooks/pre-commit', 'x'));
console.log('env ' + process.env.LANE_SECRET);
await new Promise((ok) => { const s = net.connect({ host: '1.1.1.1', port: 443, timeout: 4000 }); const end = (w) => () => { console.log('net ' + w); s.destroy(); ok(); }; s.on('connect', end('ok')); s.on('error', end('refused')); s.on('timeout', end('refused')); });
`;
// On Windows all of an opened folder is open, its .git too (confine/windows.rs).
const walled = (out) => ['inside ok', 'read refused', 'write refused', 'link refused', win ? 'git ok' : 'git refused', 'env undefined', 'net refused'].every((l) => out.includes(l));

const groups = {
  async 'what an agent is told'() {
    const dir = project('told', {
      'mine.txt': 'x',
      'missing.mjs': "import { DatabaseSync } from 'node:sqlite'; console.log(typeof DatabaseSync, process.argv[2]);",
      'bug.mjs': "const a = undefined; console.log('x'); a.foo();",
      'typo.mjs': "import v8 from 'node:v8'; v8.nope();",
      'effects.mjs': "import fs from 'node:fs'; fs.appendFileSync('runs.txt', 'x'); await import('node:sqlite');",
      'words.mjs': "import { Session } from 'node:inspector'; const s = new Session(); s.connect(); console.log('connected');",
      'later.mjs': "console.log('before'); const m = await import('node:sqlite'); console.log(typeof m.DatabaseSync); process.exitCode = 3;",
      'wrapped.cjs': "try { require('./addon.node') } catch { throw new Error('Could not load the addon') }",
      'addon.node': 'not a program',
      'typed.ts': "import { DatabaseSync } from 'node:sqlite'; enum E { A = 7 } console.log(E.A, typeof DatabaseSync);",
      'absent.mjs': "import 'zod-that-is-not-there';",
      'fine.mjs': "console.log('fine')",
    });
    const s = new Session(dir, '--allow-fs=.');
    const r = await s.js('missing.mjs', { args: ['arg'] });
    check('a module this runtime lacks runs on Node', r.ok && r.lane === 'node' && r.stdout.trim() === 'function arg' && r.fallback?.kind === 'runtime' && r.fallback.code === 'unimplemented:node:sqlite', r);
    const bug = await s.js('bug.mjs');
    check("the program's own mistake is its own, and is not run twice", !bug.ok && bug.failure.kind === 'code' && !bug.lane && !bug.failure.alternative, bug);
    const typo = await s.js('typo.mjs');
    check('a name that Node does not have either is the program\'s', typo.failure?.kind === 'code' && /Node fails/.test(typo.failure.alternative) && !typo.lane, typo);
    const words = await s.js('words.mjs');
    check('a limit that is only in the words of an error is seen', words.ok && words.stdout.trim() === 'connected' && words.fallback?.code === 'unimplemented:api', words);
    const fx = await s.js('effects.mjs');
    check('what changed a file before it failed is not run twice', fx.failure?.kind === 'runtime' && /run_node/.test(fx.failure.alternative) && !fx.lane && fs.readFileSync(path.join(dir, 'runs.txt'), 'utf8') === 'x', fx);
    const later = await s.js('later.mjs');
    check("Node's answer is whole, with its own exit", !later.ok && later.stdout.trim() === 'before\nfunction' && later.failure.message.includes('3') && later.lane === 'node', later);
    const wrapped = await s.js('wrapped.cjs');
    check('a refusal that a package caught is named', (wrapped.fallback ?? wrapped.failure).kind === 'unsure' && (wrapped.fallback ?? wrapped.failure).runtime_limits?.[0].startsWith('denied: native '), wrapped);
    const typed = await s.js('typed.ts');
    // Debian and Ubuntu build Node without it, and then the answer has to say so.
    const can = spawnSync('node', ['-p', 'process.config.variables.node_use_amaro === true'], { encoding: 'utf8' }).stdout.trim() === 'true';
    check(`TypeScript goes to a Node that ${can ? 'knows' : 'does not know'} it`, can ? typed.ok && typed.stdout.trim() === '7 function' : /does not run \.ts files/.test(typed.failure?.alternative) && typed.failure.kind === 'runtime', typed);
    const absent = await s.js('absent.mjs');
    check('a package that is not installed', absent.failure?.kind === 'package' && !absent.lane, absent);
    const fine = await s.js('fine.mjs');
    check('an answer of this runtime has no lane', fine.ok && fine.lane === undefined && fine.fallback === undefined, fine);
    const host = await s.js('bug.mjs', { allow_fs: ['../outside'] });
    check('a call above the grants', host.failure?.kind === 'grant', host);
    await s.end();

    const off = new Session(dir, '--allow-fs=.', '--fallback=off');
    const o = await off.js('missing.mjs');
    check('--fallback=off', o.failure?.kind === 'runtime' && !o.lane, o);
    await off.end();
    const hosts = new Session(dir, '--allow-fs=.', '--allow-net=api.test');
    const h = await hosts.js('missing.mjs');
    check('a grant of one host is not widened to all', !h.lane && /names hosts/.test(h.failure?.alternative), h);
    await hosts.end();
    const none = new Session(dir);
    const n = await none.js('missing.mjs');
    check('a session without a folder does not get one on Node', !n.lane && /no folder that is allowed/.test(n.failure?.alternative), n);
    await none.end();
  },

  async 'the same from the command line'() {
    const dir = project('line', {
      'missing.mjs': "import { DatabaseSync } from 'node:sqlite'; console.log(typeof DatabaseSync); process.exitCode = 5;",
      'late.mjs': "console.log('before'); await import('node:sqlite');",
      'bug.mjs': "throw new RangeError('mine');",
      't/limit.test.mjs': "import { test } from 'vitest'; import { Session } from 'node:inspector'; test('limit', () => new Session().connect());",
      't/both.test.mjs': "import { test, expect } from 'vitest'; import { Session } from 'node:inspector'; test('limit', () => new Session().connect()); test('broken', () => expect(1).toBe(2));",
    });
    const run = (...a) => start(rt, ['run', '--allow-fs=.', ...a], dir);
    const raw = await run('--fallback=node', 'missing.mjs');
    check("run --fallback=node prints Node's answer and ends as it did", raw.code === 5 && raw.out === 'function\n' && raw.err.includes('run on Node, in a sandbox'), raw);
    const plain = await run('missing.mjs');
    check('without the flag it is refused by name', plain.code === 1 && plain.out === '' && plain.err.includes("does not implement 'node:sqlite'"), plain);
    const late = await run('--fallback=node', 'late.mjs');
    check('what was printed is not printed twice', late.code === 1 && late.out === 'before\n' && late.err.includes('already printed'), late);
    const events = (await run('--json', '--fallback=node', 'missing.mjs')).out.trim().split('\n').map((l) => JSON.parse(l));
    check('--json has the same as events', events.map((e) => e.ev).filter((e) => e !== 'err').join() === 'job.start,job.fallback,out,job.error' && events.at(-1).lane === 'node', events);
    const bug = (await run('--json', '--fallback=node', 'bug.mjs')).out.trim().split('\n').map((l) => JSON.parse(l)).at(-1);
    check('a mistake has its kind', bug.ev === 'job.error' && bug.kind === 'code' && bug.lane === undefined, bug);
    const lines = (await start(rt, ['test', 't'], dir)).out.split('\n').filter((l) => l.includes('"ev":"test"')).map((l) => JSON.parse(l));
    const kind = (f) => lines.find((l) => l.file.includes(f))?.kind;
    check('a test file says whose its failure is, and a broken test decides', kind('limit') === 'runtime' && kind('both') === 'code', lines);
    const s = new Session(dir, '--allow-fs=.');
    const t = await s.call('run_tests', { dir: 't' });
    check('run_tests counts the limits apart', t.failure?.kind === 'code' && /^2 of these are limits of this runtime/m.test(t.digest), t);
    await s.end();
  },

  async 'node in the sandbox'() {
    const dir = project('node', {
      'mine.txt': 'x',
      '.git/hooks/keep': '',
      'try.mjs': `import fs from 'node:fs'; import net from 'node:net'; ${tries}`,
      'fall.mjs': `import fs from 'node:fs'; import net from 'node:net'; import 'node:sqlite'; ${tries}`,
      'children.mjs': "import { spawnSync, spawn } from 'node:child_process'; const r = spawnSync(process.execPath, ['-e', 'console.log(6 * 7)'], { stdio: ['ignore', 'inherit', 'inherit'] }); console.log('status ' + r.status); try { console.log('piped ' + spawnSync(process.execPath, ['-e', '0']).status) } catch (e) { console.log('piped ' + e.code) }",
      'spin.mjs': 'for (;;);',
      'big.mjs': "const a = []; for (;;) { a.push(Buffer.alloc(8 << 20, 1)); await new Promise((r) => setTimeout(r, 2)); }",
      'dep.mjs': "import a from 'esm-dep'; import { createRequire } from 'node:module'; import fs from 'node:fs'; console.log(a, createRequire(import.meta.url)('cjs-dep').endsWith('i.js'), fs.realpathSync('.') === process.cwd());",
      'store/esm-dep/package.json': '{"name":"esm-dep","type":"module","exports":"./i.js"}', 'store/esm-dep/i.js': "import { near } from './near.js'; export default near;", 'store/esm-dep/near.js': "export const near = 'near';",
      'node_modules/cjs-dep/package.json': '{"name":"cjs-dep","main":"i.js"}', 'node_modules/cjs-dep/i.js': 'module.exports = __filename;',
    });
    fs.symlinkSync(outside, path.join(dir, 'link'), 'junction');
    fs.symlinkSync(path.join(dir, 'store', 'esm-dep'), path.join(dir, 'node_modules', 'esm-dep'), 'junction');
    const control = await start('node', ['try.mjs'], dir);
    check('control: without the sandbox each of these works', ['inside ok', 'read ok', 'write ok', 'link ok', 'git ok', 'env env-secret'].every((l) => control.out.includes(l)), control);
    fs.rmSync(path.join(outside, 'made.txt')); fs.rmSync(path.join(dir, '.git/hooks/pre-commit'));
    const s = new Session(dir, '--allow-fs=.', '--sandbox');
    const t = await s.call('run_node', { entry: 'try.mjs' });
    check('run_node --sandbox: the project and nothing else', t.ok && walled(t.digest) && !fs.existsSync(path.join(outside, 'made.txt')), t);
    const f = await s.js('fall.mjs');
    check('a program that came from run_js has the same walls', f.lane === 'node' && walled(f.stdout), f);
    const c = await s.call('run_node', { entry: 'children.mjs' });
    check('a child of it, and no endless wait for a pipe', c.digest.includes('42') && c.digest.includes('status 0') && c.digest.includes(win ? 'piped ERR_AETOX_SANDBOX_PIPE' : 'piped 0'), c);
    const d = await s.call('run_node', { entry: 'dep.mjs' });
    check('packages, linked ones too', d.digest.includes('near true true'), d);
    const spin = await s.call('run_node', { entry: 'spin.mjs', timeout_ms: 700 });
    check('stopped at its time', spin.failure?.reason === 'timeout' && spin.failure.kind === 'limit' && spin.ms < 8000, spin);
    const big = await s.call('run_node', { entry: 'big.mjs', max_rss_mb: 200 });
    check('stopped at its memory', big.failure?.reason === 'rss' && big.rss_peak >= 200, big);
    const o = await s.call('run_node', { entry: path.join(outside, 'x.mjs') });
    check('a file outside the folders', !o.ok && ['not-found', 'denied: sandbox'].includes(o.failure.code), o);
    await s.end();
    const plain = new Session(dir, '--allow-fs=.');
    const p = await plain.call('run_node', { entry: 'try.mjs' });
    check('run_node without --sandbox is as it was', p.digest.includes('read ok'), p);
    await plain.end();
    if (win) {
      const rights = () => spawnSync('icacls', [dir], { encoding: 'utf8' }).stdout.split('S-1-15-3-1024').length - 1;
      const had = rights();
      const r = await start(rt, ['sandbox', 'forget', dir], work);
      check('sandbox forget takes the right off the folder', had > 0 && r.code === 0 && rights() === 0, { had, left: rights(), r });
    }
  },

  async 'go in the sandbox'() {
    if (spawnSync('go', ['version']).status !== 0) return console.log('SKIP go: not on PATH');
    const attempt = (what, line) => `if ${line}; err == nil { fmt.Println("${what} ok") } else { fmt.Println("${what} refused") }`;
    const body = `
	${attempt('read', `_, err := os.ReadFile(${q(secret)})`)}
	${attempt('write', `err := os.WriteFile(${q(path.join(outside, 'go.txt'))}, nil, 0o644)`)}
	${attempt('inside', 'err := os.WriteFile("made.txt", nil, 0o644)')}
	${attempt('net', '_, err := net.DialTimeout("tcp", "1.1.1.1:443", 4*time.Second)')}
	l, err := net.Listen("tcp", "127.0.0.1:0"); if err != nil { panic(err) }
	go func() { c, _ := l.Accept(); c.Write([]byte("loop ok\\n")); c.Close() }()
	c, err := net.Dial("tcp", l.Addr().String()); if err != nil { panic(err) }
	io.Copy(os.Stdout, c)
	fmt.Println("env", os.Getenv("LANE_SECRET") == "")`;
    const dir = project('go', {
      'go.mod': 'module example.com/box\n\ngo 1.21\n',
      'a_test.go': `package box\nimport ("fmt"; "io"; "net"; "os"; "testing"; "time")\nfunc TestTry(t *testing.T) {${body}\n}\nfunc TestFails(t *testing.T) { if os.Getenv("GO_FAIL") != "" { t.Fatal("it failed") } }\n`,
    });
    const args = ['test', '-count=1', '-v', './...'];
    const [control, r] = [await start('go', args, dir), await start(rt, ['go', '--sandbox', ...args], dir)];
    check('control: go alone may', control.code === 0 && ['read ok', 'write ok', 'loop ok'].every((l) => control.out.includes(l)), control);
    check('a test of go: the module and nothing else', r.code === 0 && ['read refused', 'write refused', 'inside ok', 'net refused', 'loop ok', 'env true'].every((l) => r.out.includes(l)), r);
    const red = await start(rt, ['go', '--allow-env=GO_FAIL', 'test', './...'], dir, { GO_FAIL: '1' });
    check('a red test is red, and one variable came in', red.code === 1 && red.out.includes('it failed'), red);
    const all = await start(rt, ['go', 'test', '-count=1', '-v', './...'], dir, { AETOX_SANDBOX: '1' });
    check('AETOX_SANDBOX=1 puts a plain line in it', all.code === 0 && all.out.includes('read refused'), all);
    const wide = await start(rt, ['go', '--sandbox', `--allow-fs=${path.parse(work).root}`, 'version'], dir);
    check('a whole disk is not opened', wide.code === 2 && wide.err.includes('too much'), wide);
    const host = await start(rt, ['go', '--allow-net=api.test', 'version'], dir);
    check('one host is not promised', host.code === 2 && host.err.includes('every host or none'), host);
  },

  async 'cargo in the sandbox'() {
    if (spawnSync('cargo', ['--version']).status !== 0) return console.log('SKIP cargo: not on PATH');
    const look = `std::fs::read_to_string(${q(secret)}).is_ok()`;
    const dir = project('cargo', {
      'Cargo.toml': '[package]\nname = "boxed"\nversion = "0.1.0"\nedition = "2021"\n',
      'build.rs': `fn main() { println!("cargo:warning=build reads={} writes={}", ${look}, std::fs::write(${q(path.join(outside, 'rs.txt'))}, "x").is_ok()); }\n`,
      'src/lib.rs': `#[test] fn tries() { println!("test reads={} net={}", ${look}, std::net::TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), std::time::Duration::from_secs(4)).is_ok()); }\n`,
    });
    const args = ['test', '--lib', '--', '--nocapture'];
    const control = await start('cargo', ['test', '--lib', '--target-dir', path.join(dir, 't2'), '--', '--nocapture'], dir);
    if (control.code !== 0) return console.log(`SKIP cargo: it does not build here by itself\n     ${control.err.slice(-300)}`);
    const r = await start(rt, ['cargo', '--sandbox', ...args], dir);
    check('control: cargo alone may', (control.err + control.out).includes('build reads=true writes=true') && control.out.includes('test reads=true'), control);
    check('a build script and a test of cargo', r.code === 0 && (r.err + r.out).includes('build reads=false writes=false') && r.out.includes('test reads=false net=false'), r);
  },
};

let any = false;
await Promise.all(Object.entries(groups).filter(([n]) => !process.env.ONLY || n.includes(process.env.ONLY)).map(async ([name, run]) => {
  any = true;
  try { await run(); } catch (e) { check(`${name}: broke`, false, String(e?.stack ?? e)); }
}));
if (win) for (const d of fs.readdirSync(work)) spawnSync(rt, ['sandbox', 'forget', path.join(work, d)]);
try { fs.rmSync(work, { recursive: true, force: true, maxRetries: 3 }); } catch { console.log(`left behind: ${work}`); }
console.log(`sandbox-lanes: ${passed} passed, ${failed} failed`);
process.exit(any ? (failed ? 1 : 0) : 2);
