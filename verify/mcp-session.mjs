// What one `aetox-rt mcp` session promises an agent, checked on the real binary:
//
//   R  a call runs the file that is on disk now, every time
//   G  the session's --allow-* flags are a ceiling no call can raise
//   M  a job is stopped at its memory limit, Buffers included
//   O  output is bounded, and says so when it was cut
//   C  a running call can be cancelled, and `ping` answers beside it
//   P  what a session compiled of a package serves the next one, unless it changed
//   A  what a session gets ready before its first call changes no answer
//   T  run_tests holds the same ceiling and counts what passed
//
//   node verify/mcp-session.mjs [path to aetox-rt]
//
// The client is this file and nothing else, so the gate needs no npm package.
// Exit 1 when a case fails.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const exe = process.platform === 'win32' ? 'aetox-rt.exe' : 'aetox-rt';
const bin = path.resolve(process.argv[2] || path.join(root, 'bin', exe));
const work = path.join(root, '.aetox-rt', 'tmp', `mcp-session-${process.pid}`);
const outside = path.join(work, 'outside');
const SECRET = 'AETOX_SESSION_SECRET';

let failed = 0;
let passed = 0;
function check(name, ok, detail = '') {
  if (ok) passed++;
  else failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail === '' ? '' : ' ' + (typeof detail === 'string' ? detail : JSON.stringify(detail))}`);
}

// One group that breaks is one red case; the others still report.
const guarded = (p) => p.catch((e) => check('a group broke', false, String(e?.stack || e)));
const children = [];

class Session {
  constructor(name, flags = []) {
    this.dir = path.join(work, name);
    fs.mkdirSync(this.dir, { recursive: true });
    this.child = spawn(bin, ['mcp', '--cwd', this.dir, ...flags], {
      cwd: this.dir,
      env: { ...process.env, [SECRET]: 's3cret' },
      stdio: ['pipe', 'pipe', 'ignore'],
    });
    children.push(this.child);
    this.waiting = new Map();
    this.answered = [];
    this.next = 0;
    readline.createInterface({ input: this.child.stdout }).on('line', (l) => {
      const m = JSON.parse(l);
      this.answered.push(m.id);
      this.waiting.get(m.id)?.(m);
    });
  }
  write(file, text) {
    const p = path.join(this.dir, file);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    fs.writeFileSync(p, text);
  }
  notify(method, params) {
    this.child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, params }) + '\n');
  }
  send(method, params) {
    const id = ++this.next;
    // A server that never answers is a failed case, not a gate that hangs.
    const answer = new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`${method} ${JSON.stringify(params)}: no answer in 20 s`)), 20_000);
      t.unref();
      this.waiting.set(id, (m) => (clearTimeout(t), resolve(m)));
    });
    answer.catch(() => {});
    this.child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    return { id, answer };
  }
  async tool(name, args) {
    const m = await this.send('tools/call', { name, arguments: args }).answer;
    return JSON.parse(m.result.content[0].text);
  }
  js(entry, args = {}) {
    return this.tool('run_js', { entry, ...args });
  }
  close() {
    this.child.stdin.end();
    return new Promise((r) => (this.child.exitCode === null ? this.child.once('exit', r) : r()));
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const denied = (r, kind) => r.ok === false && String(r.failure?.code).startsWith(`denied: ${kind} `);

async function reruns(label, flags) {
  const s = new Session(`rerun-${label}`, flags);
  const out = async (entry, args) => (await s.js(entry, args)).stdout.trim();

  s.write('e.mjs', "console.log('A', process.argv[2])");
  const a = [await out('e.mjs', { args: ['x'] }), await out('e.mjs', { args: ['x'] }), await out('e.mjs', { args: ['y'] })];
  check(`R1.${label} the entry runs on every call`, a.join() === 'A x,A x,A y', a);
  s.write('e.mjs', "console.log('B', process.argv[2])");
  check(`R2.${label} an edited entry`, (await out('e.mjs', { args: ['x'] })) === 'B x');

  s.write('deep.mjs', 'export const v = 1');
  s.write('mid.mjs', "export { v } from './deep.mjs'");
  s.write('u.mjs', "import { v } from './mid.mjs'; console.log(v)");
  const d1 = await out('u.mjs');
  s.write('deep.mjs', 'export const v = 2');
  check(`R3.${label} an edited dependency two imports away`, d1 === '1' && (await out('u.mjs')) === '2');

  s.write('c.cjs', 'module.exports = { v: 1 }');
  s.write('data.json', '{"v":1}');
  s.write('uc.cjs', "console.log(require('./c.cjs').v, require('./data.json').v)");
  s.write('ue.mjs', "import c from './c.cjs'; const l = await import('./lazy.mjs'); console.log(c.v, l.v)");
  s.write('lazy.mjs', 'export const v = 1');
  const c1 = [await out('uc.cjs'), await out('ue.mjs')];
  s.write('c.cjs', 'module.exports = { v: 2 }');
  s.write('data.json', '{"v":2}');
  s.write('lazy.mjs', 'export const v = 2');
  const c2 = [await out('uc.cjs'), await out('ue.mjs')];
  check(`R4.${label} CommonJS, JSON and import()`, c1.join() === '1 1,1 1' && c2.join() === '2 2,2 2', [c1, c2]);

  s.write('bug.ts', "const n: number = 1; throw new Error('bug ' + n)");
  const b1 = await s.js('bug.ts');
  const b2 = await s.js('bug.ts');
  s.write('bug.ts', "const n: number = 1; console.log('fixed', n)");
  const b3 = await s.js('bug.ts');
  check(`R5.${label} a failure repeats, and its fix is seen`, !b1.ok && !b2.ok && b3.ok && b3.stdout === 'fixed 1\n', b3);

  s.write('node_modules/pkg/package.json', '{"name":"pkg","version":"1.0.0","type":"module","exports":"./index.js"}');
  s.write('node_modules/pkg/index.js', "export { v } from './inner.js'");
  s.write('node_modules/pkg/inner.js', 'export const v = 1');
  s.write('node_modules/cj/index.js', "exports.v = require('./inner.json').v");
  s.write('node_modules/cj/inner.json', '{"v":1}');
  s.write('p.mjs', "import { v } from 'pkg'; import cj from 'cj'; console.log(v, cj.v)");
  const p1 = [await out('p.mjs'), await out('p.mjs')];
  s.write('node_modules/pkg/inner.js', 'export const v = 2');
  const p2 = await out('p.mjs');
  s.write('node_modules/cj/inner.json', '{"v":2}');
  const p3 = await out('p.mjs');
  check(`R6.${label} an edited package file`, p1.join() === '1 1,1 1' && p2 === '2 1' && p3 === '2 2', [p1, p2, p3]);

  // A package that reaches back into the project: tailwind, vite and jest all
  // load the project's own config this way.
  s.write('cfg.mjs', 'export default 1');
  s.write('node_modules/reach/index.js', "exports.load = () => import(process.cwd() + '/cfg.mjs')");
  s.write('node_modules/reach-static/package.json', '{"type":"module","exports":"./i.js"}');
  s.write('node_modules/reach-static/i.js', "import v from '../../cfg.mjs'; export default v");
  s.write('r.mjs', "import r from 'reach'; import st from 'reach-static'; console.log(String((await r.load().catch((e) => ({ default: e.message }))).default), st)");
  const r1 = await out('r.mjs');
  s.write('cfg.mjs', 'export default 2');
  const r2 = await out('r.mjs');
  check(`R7.${label} a package that imports a project file`, r1.endsWith(' 1') && r2.endsWith(' 2'), [r1, r2]);

  s.write('node_modules/boom/index.js', "if (!globalThis.ready) throw new Error('not ready'); exports.v = 1");
  s.write('boom.mjs', "import b from 'boom'; console.log(b.v)");
  s.write('boom2.mjs', "globalThis.ready = true; const b = await import('boom'); console.log(b.default.v); delete globalThis.ready");
  const m1 = await s.js('boom.mjs');
  const m2 = await s.js('boom2.mjs');
  check(`R8.${label} a package that threw is loaded again`, !m1.ok && m2.ok && m2.stdout === '1\n', m2);

  // npm's archives give every file the same time, so an upgrade can swap a file
  // for one of the same length and the same time.
  const swap = (v) => {
    const f = path.join(s.dir, 'node_modules/swap/index.js');
    fs.rmSync(f, { force: true });
    s.write('node_modules/swap/index.js', `exports.v = ${v}`);
    fs.utimesSync(f, new Date('1985-10-26T08:15:00Z'), new Date('1985-10-26T08:15:00Z'));
  };
  swap(1);
  s.write('swap.mjs', "import p from 'swap'; console.log(p.v)");
  const w1 = await out('swap.mjs');
  swap(2);
  check(`R11.${label} a package file swapped for its twin in size and time`, w1 === '1' && (await out('swap.mjs')) === '2');

  // Where a specifier leads, and what a file is, are the tree's to say too.
  s.write('typed/t.js', 'console.log(typeof require)');
  const t1 = await out('typed/t.js');
  s.write('typed/package.json', '{"type":"module"}');
  check(`R12.${label} a package.json that turns a file into a module`, t1 === 'function' && (await out('typed/t.js')) === 'undefined', t1);

  s.write('which.ts', "export const v: string = 'ts'");
  s.write('w.mjs', "import { v } from './which'; console.log(v)");
  const x1 = await out('w.mjs');
  fs.rmSync(path.join(s.dir, 'which.ts'));
  s.write('which.mjs', "export const v = 'mjs'");
  check(`R13.${label} a file replaced by one of another extension`, x1 === 'ts' && (await out('w.mjs')) === 'mjs', x1);

  s.write('node_modules/moves/package.json', '{"exports":"./a.mjs"}');
  s.write('node_modules/moves/a.mjs', "export default 'a'");
  s.write('node_modules/moves/b.mjs', "export default 'b'");
  s.write('node_modules/over/index.mjs', "export { default } from 'moves'");
  s.write('node_modules/over/package.json', '{"exports":"./index.mjs"}');
  s.write('m.mjs', "import v from 'moves'; import o from 'over'; console.log(v, o)");
  const e1 = await out('m.mjs');
  s.write('node_modules/moves/package.json', '{"exports":"./b.mjs"}');
  const e2 = await out('m.mjs');
  check(`R14.${label} exports that point elsewhere, from the project and a package`, e1 === 'a a' && e2 === 'b b', [e1, e2]);

  s.write('node_modules/near/index.js', "module.exports = 'far'");
  s.write('node_modules/asks/index.js', "module.exports = require('near')");
  s.write('in/n.mjs', "import v from 'near'; import a from 'asks'; console.log(v, a)");
  const n1 = await out('in/n.mjs');
  s.write('in/node_modules/near/index.js', "module.exports = 'near'");
  s.write('node_modules/asks/node_modules/near/index.js', "module.exports = 'nested'");
  const n2 = await out('in/n.mjs');
  check(`R15.${label} a nearer copy of a package`, n1 === 'far far' && n2 === 'near nested', [n1, n2]);

  // The same questions once the answers are old enough to be remembered: every
  // place an answer rests on, changed one at a time.
  s.write('old/x.ts', "export const v: string = 'ts'");
  s.write('old/i.mjs', "import { v } from './x'; import p from 'aged'; import q from 'aged/sub'; console.log(v, p, q)");
  s.write('node_modules/aged/index.js', "module.exports = 'p1'");
  s.write('node_modules/aged/sub/index.js', "module.exports = 'q1'");
  await out('old/i.mjs');
  await sleep(1300);
  const aged = [await out('old/i.mjs'), await out('old/i.mjs')];
  s.write('old/x.tsx', "export const v: string = 'tsx'");
  fs.rmSync(path.join(s.dir, 'old/x.ts'));
  aged.push(await out('old/i.mjs'));
  s.write('node_modules/aged/sub.js', "module.exports = 'q2'");
  aged.push(await out('old/i.mjs'));
  s.write('node_modules/aged/package.json', '{"main":"./main2.js"}');
  s.write('node_modules/aged/main2.js', "module.exports = 'p2'");
  aged.push(await out('old/i.mjs'));
  s.write('old/node_modules/aged/index.js', "module.exports = 'p3'");
  s.write('old/node_modules/aged/sub.js', "module.exports = 'q3'");
  aged.push(await out('old/i.mjs'));
  fs.rmSync(path.join(s.dir, 'old/node_modules'), { recursive: true });
  aged.push(await out('old/i.mjs'));
  check(`R16.${label} remembered answers, one place changed at a time`, aged.join() === 'ts p1 q1,ts p1 q1,tsx p1 q1,tsx p1 q2,tsx p2 q2,tsx p3 q3,tsx p2 q2', aged);

  s.write('env.mjs', "console.log('LEFT' in process.env); process.env.LEFT = 'over'");
  const env = [await out('env.mjs'), await out('env.mjs')];
  check(`R10.${label} a write to process.env does not outlive the call`, env.join() === 'false,false', env);

  s.write('exit.mjs', "process.on('exit', () => console.log('bye'))");
  const x = [await s.js('exit.mjs'), await s.js('exit.mjs'), await s.js('exit.mjs')].map((r) => r.stdout);
  check(`R9.${label} an exit listener belongs to its own call`, x.every((t) => t === x[0]) && x[0].split('bye').length <= 2, x);
  await s.close();
}

// What one session compiled, the next one may read from the project's pack.
async function packs() {
  const open = () => new Session('packs');
  let s = open();
  s.write('node_modules/esm/package.json', '{"type":"module","exports":"./i.js"}');
  s.write('node_modules/esm/i.js', "import { d } from './d.js'; export const f = (x) => `${d}:${x}:\u0e01`;\n");
  s.write('node_modules/esm/d.js', "export const d = 'esm';\n");
  s.write('node_modules/cj/index.js', "#!/usr/bin/env node\nmodule.exports = { f: (x) => 'cjs:' + x, where: __filename.length > 0, boom() {\n  throw new Error('in cj') } }");
  s.write('a.mjs', "import { f } from 'esm'; import c from 'cj'; console.log(f(1), c.f(2), c.where)");
  s.write('boom.mjs', "import c from 'cj'; try { c.boom() } catch (e) { console.log(e.stack.split('\\n')[1].trim()) }");
  const want = 'esm:1:\u0e01 cjs:2 true\n';
  const got = [];
  for (let i = 0; i < 3; i++) {
    if (i) s = open();
    got.push((await s.js('a.mjs')).stdout, (await s.js('boom.mjs')).stdout);
    await s.close();
  }
  const where = got[1];
  check('P1 later sessions answer as the first', /index\.js:\d+/.test(where) && got.join() === [want, where, want, where, want, where].join(), got);
  s = open();
  s.write('node_modules/esm/d.js', "export const d = 'new';\n");
  const edited = (await s.js('a.mjs')).stdout;
  await s.close();
  s = open();
  check('P2 a package edited between sessions', edited.startsWith('new:1') && (await s.js('a.mjs')).stdout === edited, edited);
  await s.close();
}

// A session links the packages the project's last calls imported, before its
// first call. Nobody may be able to tell, except by the clock.
async function ahead() {
  const open = async (wait, flags) => {
    const s = new Session('ahead', flags);
    if (wait) await sleep(wait);
    return s;
  };
  const once = async (wait, entry, before = () => {}) => {
    const s = await open(wait);
    before(s);
    const r = await s.js(entry);
    await s.close();
    return r;
  };
  let s = await open(0);
  const pkg = (name) => s.write(`node_modules/${name}/package.json`, '{"type":"module","exports":"./i.js"}');
  ['loud', 'left', 'right', 'both'].forEach(pkg);
  s.write('node_modules/both/i.js', 'export const same = {};\n');
  s.write('node_modules/left/i.js', "export { same } from 'both'; export const v = 1;\n");
  s.write('node_modules/right/i.js', "export { same } from 'both'; export const v = 1; export const boom = () => { throw new Error('in right') };\n");
  s.write('node_modules/loud/i.js', "globalThis.loud = (globalThis.loud || 0) + 1; console.log('loud'); export const url = import.meta.url;\n");
  s.write('loud.mjs', "import { url } from 'loud'; console.log(globalThis.loud, url.endsWith('/node_modules/loud/i.js'))");
  s.write('quiet.mjs', 'console.log(typeof globalThis.loud)');
  s.write('left.mjs', "import { same, v } from 'left'; globalThis.kept = same; console.log(v)");
  s.write('right.mjs', "import * as l from 'left'; import * as r from 'right'; console.log(l.same === r.same, l.v, r.v)");
  s.write('both.mjs', "import { same } from 'both'; globalThis.kept = same; console.log('both')");
  s.write('kept.mjs', "import { same } from 'right'; console.log(globalThis.kept === same)");
  s.write('boom.mjs', "import { boom } from 'right'; try { boom() } catch (e) { console.log(e.stack.split('\\n')[1].trim()) }");
  // Twice: what is packed after the first is what a later session links.
  for (const e of ['loud.mjs', 'right.mjs', 'both.mjs', 'boom.mjs']) await s.js(e);
  await s.close();

  const r1 = [await once(700, 'loud.mjs'), await once(0, 'loud.mjs')].map((r) => r.stdout);
  check('A1 a package runs once, in the call that imports it', r1.every((t) => t === 'loud\n1 true\n'), r1);
  const r2 = await once(700, 'quiet.mjs');
  check('A2 and not in a call that does not', r2.stdout === 'undefined\n', r2.stdout);

  s = await open(700);
  const r3 = [];
  for (const e of ['both.mjs', 'kept.mjs', 'right.mjs', 'boom.mjs']) r3.push((await s.js(e)).stdout.trim());
  await s.close();
  check('A3 one instance of a shared package, and its own name in a trace', r3.slice(0, 3).join() === 'both,true,true 1 1' && /right.i\.js:1/.test(r3[3]), r3);

  // Two graphs: the one a call does not import is still told changed later.
  s = await open(700);
  const r7 = [(await s.js('loud.mjs')).stdout];
  s.write('node_modules/right/i.js', "export { same } from 'both'; export const v = 7; export const boom = () => { throw new Error('in right') };\n");
  r7.push((await s.js('right.mjs')).stdout, (await s.js('right.mjs')).stdout);
  await s.close();
  check('A7 a package edited after a call that imported another', r7.join('') === 'loud\n1 true\ntrue 1 7\ntrue 1 7\n', r7);
  s = new Session('ahead');
  s.write('node_modules/right/i.js', "export { same } from 'both'; export const v = 1; export const boom = () => { throw new Error('in right') };\n");
  await s.js('right.mjs');
  await s.close();

  // Linked, then changed under the waiting session: a file, and a nearer copy.
  const r4 = await once(700, 'right.mjs', (s) => s.write('node_modules/left/i.js', "export { same } from 'both'; export const v = 2;\n"));
  check('A4 a package edited while the session waited', r4.stdout === 'true 2 1\n', r4.stdout);
  await once(0, 'right.mjs');
  const r5 = await once(700, 'right.mjs', (s) => {
    s.write('node_modules/right/node_modules/both/package.json', '{"type":"module","exports":"./i.js"}');
    s.write('node_modules/right/node_modules/both/i.js', 'export const same = {};\n');
  });
  check('A5 a nearer copy installed while it waited', r5.stdout === 'false 2 1\n', r5.stdout);
  s = await open(700, ['--allow-fs=.']);
  s.write('self.mjs', "import fs from 'node:fs'; fs.writeFileSync('node_modules/left/i.js', \"export const same = 0, v = 3;\\n\"); console.log((await import('left')).v)");
  const r6 = await s.js('self.mjs');
  await s.close();
  check('A6 a package the call itself rewrote', r6.stdout === '3\n', r6);
}

async function grants() {
  fs.mkdirSync(outside, { recursive: true });
  const secret = path.join(outside, 'secret.txt');
  fs.writeFileSync(secret, 'OUTSIDE');
  const files = (s) => {
    s.write('read.mjs', "import fs from 'node:fs'; console.log(fs.readFileSync(process.argv[2], 'utf8'))");
    s.write('env.mjs', `console.log(process.env.${SECRET})`);
    s.write('mine.txt', 'MINE');
    s.write('sub/mine.txt', 'SUB');
  };
  const s = new Session('grants-none');
  files(s);
  check('G1 a call cannot grant itself fs', denied(await s.js('read.mjs', { args: [secret], allow_fs: [outside] }), 'fs'));
  check('G2 nor every path', denied(await s.js('read.mjs', { args: [secret], allow_fs: ['*'] }), 'fs'));
  const e = [await s.js('env.mjs', { allow_env: [SECRET] }), await s.js('env.mjs', { allow_env: ['*'] })];
  check('G3 nor env', e.every((r) => denied(r, 'env') && !JSON.stringify(r).includes('s3cret')));
  const n = [await s.js('env.mjs', { allow_net: ['*'] }), await s.js('env.mjs', { allow_net: ['example.com:443'] })];
  check('G4 nor net', n.every((r) => denied(r, 'net')));
  await s.close();

  const g = new Session('grants-some', ['--allow-fs=.', `--allow-env=${SECRET}`, '--allow-env=PATH']);
  files(g);
  const mine = path.join(g.dir, 'mine.txt');
  const sub = path.join(g.dir, 'sub', 'mine.txt');
  check('G5 the session grant is the default', (await g.js('read.mjs', { args: [mine] })).stdout === 'MINE\n' && (await g.js('env.mjs')).stdout === 's3cret\n');
  const narrow = await g.js('read.mjs', { args: [mine], allow_fs: ['sub'] });
  check('G6 a call narrows it', denied(narrow, 'fs') && (await g.js('read.mjs', { args: [sub], allow_fs: ['sub'] })).stdout === 'SUB\n', narrow.failure?.code);
  const hidden = await g.js('env.mjs', { allow_env: ['PATH'] });
  check('G7 narrowing env hides the rest', !hidden.ok && String(hidden.failure?.message).includes(`denied: env ${SECRET}`), hidden.failure?.message);
  check('G8 `..` does not climb out', denied(await g.js('read.mjs', { args: [secret], allow_fs: ['../outside'] }), 'fs'));
  // --allow-fs=. is the project, whatever directory a call asks to run in.
  const moved = await g.js(path.join(g.dir, 'read.mjs'), { args: [secret], cwd: outside });
  check('G9 a relative grant does not follow the call\'s cwd', denied(moved, 'fs'), moved.failure?.code);
  let link = false;
  try {
    fs.symlinkSync(outside, path.join(g.dir, 'link'), 'junction');
    link = true;
  } catch {}
  if (link) check('G10 nor a link inside the grant', denied(await g.js('read.mjs', { args: [secret], allow_fs: ['link'] }), 'fs'));
  g.write('site/index.html', '<!doctype html><title>x</title><p>x</p>');
  const built = await g.tool('run_build', { dir: 'site', out: path.join(outside, 'dist') });
  check('G11 run_build writes under the ceiling only', denied(built, 'fs') && !fs.existsSync(path.join(outside, 'dist')), built.failure?.code);
  await g.close();
}

async function memory() {
  const s = new Session('memory');
  s.write('hog.mjs', "const k = []; for (let i = 0; i < 24; i++) k.push(Buffer.alloc(64 << 20, 1)); console.log('allocated')");
  s.write('fit.mjs', "console.log(Buffer.alloc(32 << 20, 1).length)");
  s.write('ok.mjs', "console.log('ok')");
  const hog = await s.js('hog.mjs');
  check('M1 Buffers past the limit stop the job', !hog.ok && hog.failure?.code === 'killed' && hog.failure.reason === 'rss', hog.failure);
  check('M2 the next call is served', (await s.js('ok.mjs')).stdout === 'ok\n');
  check('M3 a job inside the limit runs', (await s.js('fit.mjs')).ok);
  // Held, not only touched: the limit is sampled, and a job can be over it and
  // done between two looks.
  s.write('hold.mjs', "const b = Buffer.alloc(32 << 20, 1); await new Promise((r) => setTimeout(r, 3000)); console.log(b.length)");
  const low = await s.js('hold.mjs', { max_rss_mb: 40 });
  const high = await s.js('hog.mjs', { max_rss_mb: 4096 });
  check('M4 the call names its own limit', low.failure?.reason === 'rss' && high.ok, [low.failure, high.failure]);
  s.write('left.mjs', 'globalThis.kept = Buffer.alloc(150 << 20, 1); console.log(1)');
  await s.js('left.mjs');
  const after = [];
  for (let i = 0; i < 3; i++) after.push(await s.js('fit.mjs'));
  check('M5 what an earlier call left behind is not charged to the next', after.every((r) => r.ok));
  await s.close();
}

async function output() {
  const s = new Session('output');
  s.write('loud.mjs', "for (let i = 0; i < 100000; i++) console.log('line ' + i); console.error('the end')");
  s.write('one.mjs', "console.log('x'.repeat(5_000_000))");
  s.write('fits.mjs', "for (let i = 0; i < 500; i++) console.log('line ' + i)");
  const r = await s.js('loud.mjs');
  check('O1 a flood keeps both ends', r.ok && r.stdout.length < 34_000 && r.stdout.startsWith('line 0\n') && r.stdout.endsWith('line 99999\n') && /\d+ bytes of output omitted/.test(r.stdout) && r.stderr === 'the end\n', r.stdout.length);
  check('O2 one endless line is cut too', (await s.js('one.mjs')).stdout.length < 34_000);
  const f = await s.js('fits.mjs');
  check('O3 ordinary output is whole', f.stdout.split('\n').length === 501 && !f.stdout.includes('omitted'));
  check('O4 the call names its own limit', (await s.js('loud.mjs', { max_output_bytes: 2_000_000 })).stdout.split('\n').length === 100_001);
  await s.close();
}

async function cancel() {
  const s = new Session('cancel');
  s.write('wait.mjs', "await new Promise((r) => setTimeout(r, 8000)); console.log('waited')");
  s.write('spin.mjs', 'for (;;) {}');
  s.write('ok.mjs', "console.log('ok')");
  await s.js('ok.mjs');
  for (const [name, call] of [
    ['C1 an awaiting job', ['run_js', { entry: 'wait.mjs' }]],
    ['C2 a spinning job', ['run_js', { entry: 'spin.mjs' }]],
    ['C3 a node job', ['run_node', { entry: 'spin.mjs' }]],
  ]) {
    const { id } = s.send('tools/call', { name: call[0], arguments: call[1] });
    const queued = s.send('tools/call', { name: 'run_js', arguments: { entry: 'spin.mjs' } }).id;
    await sleep(300);
    const t = performance.now();
    await s.send('ping', {}).answer;
    const ping = performance.now() - t;
    s.notify('notifications/cancelled', { requestId: queued });
    s.notify('notifications/cancelled', { requestId: id });
    const t2 = performance.now();
    const next = await s.js('ok.mjs');
    const stop = performance.now() - t2;
    check(`${name} is stopped, and the queued one never runs`, next.stdout === 'ok\n' && stop < 2500 && !s.answered.includes(id) && !s.answered.includes(queued), `next answer after ${stop.toFixed(0)} ms`);
    check(`${name.slice(0, 2)}p ping answers beside it`, ping < 250, `${ping.toFixed(0)} ms`);
  }
  s.notify('notifications/cancelled', { requestId: 1 });
  check('C4 a late cancel touches nothing', (await s.js('ok.mjs')).stdout === 'ok\n');
  await s.close();
}

async function tests() {
  const s = new Session('tests', ['--allow-fs=.', '--allow-env=GRANTED_NAME']);
  s.write('t/a.test.ts', `import { test, expect } from 'vitest'
test('one', () => expect(1).toBe(1))
test('two', () => expect(process.env.${SECRET}).toBeUndefined())
test('three', () => expect(1).toBe(2))
`);
  const r = await s.tool('run_tests', { dir: 't' });
  check('T1 the secret is not in the tests, and passes are counted', /^2 passed, 1 failed /.test(r.digest), r.digest.split('\n')[0]);
  check('T2 a call cannot grant its tests env', denied(await s.tool('run_tests', { dir: 't', allow_env: [SECRET] }), 'env'));

  s.write('n/none.test.ts', "import { it } from 'vitest'\n");
  s.write('n/describe.test.ts', "import { describe } from 'vitest'\ndescribe('empty', () => {})\n");
  s.write('n/helper.ts', "import { vi } from 'vitest'\nexport const fake = vi.fn()\n");
  s.write('n/script.mjs', 'export const x = 1\n');
  const n = await s.tool('run_tests', { dir: 'n' });
  check('T3 a test file with no test fails, and a helper and a script beside it are not run', !n.ok && /^0 passed, 2 failed /.test(n.digest) && n.digest.includes('No test suite found in file') && n.digest.includes('No test found in suite empty'), n.digest);

  s.write('g/vitest.config.ts', 'export default { test: { globals: true } }\n');
  s.write('g/src/unit/a.test.ts', "it('has globals', () => { expect(1).toBe(1) })\n");
  s.write('g/src/unit/b.test.ts', '');
  const g = await s.tool('run_tests', { dir: 'g/src/unit' });
  check('T4 a folder inside a vitest project has its globals', /^1 passed, 1 failed /.test(g.digest) && g.digest.includes('b.test.ts'), g.digest);

  s.write('g/scripts/publish.mjs', "throw new Error('ran')\n");
  const p = await s.tool('run_tests', { dir: 'g' });
  check('T5 the scripts of a project are not its tests', /^1 passed, 1 failed /.test(p.digest) && !p.digest.includes('publish'), p.digest);
  const o = await s.tool('run_tests', { dir: 'g/scripts' });
  check('T6 a folder with no test in a vitest project is refused', o.failure?.code === 'no-tests' && /g.scripts/.test(o.failure.message), JSON.stringify(o.failure));
  s.write('plain/one.mjs', 'export const x = 1\n');
  const w = await s.tool('run_tests', { dir: 'plain' });
  check('T7 a plain folder of scripts is run whole', /^1 passed, 0 failed /.test(w.digest), w.digest);
  await s.close();
}

fs.mkdirSync(work, { recursive: true });
const started = performance.now();
try {
  // Sessions share nothing but the machine; the memory and cancel groups time
  // things, so they get it to themselves.
  await Promise.all([reruns('kept', []), reruns('clean', ['--clean']), packs(), ahead(), grants(), output(), tests()].map(guarded));
  await guarded(memory());
  await guarded(cancel());
} finally {
  for (const c of children) if (c.exitCode === null) c.kill();
}
if (!failed) fs.rmSync(work, { recursive: true, force: true });
else console.log(`kept ${work}`);
console.log(`${failed ? 'MCP SESSION RED' : 'MCP SESSION GREEN'}: ${passed} passed, ${failed} failed in ${((performance.now() - started) / 1000).toFixed(1)} s`);
process.exit(failed ? 1 : 0);
