// The gate of `aetox-rt cmake` (docs/adr/0006): it answers as cmake and GCC do.
//
//   node verify/cmake-lane.mjs [path of aetox-rt] [--only=TEXT]
//
// Small projects in C and C++, built with cmake alone and through the lane, in
// several folders. Needs cmake, ninja and GCC.
// exit 0 every case passed; 1 a case failed; 2 nothing to test here.
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const win = process.platform === 'win32', exe = win ? '.exe' : '';
for (const t of ['cmake', 'ninja', 'g++']) if (spawnSync(t, ['--version']).status !== 0) { console.log(`cmake-lane: no ${t} on PATH`); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const argv = process.argv.slice(2), only = argv.find((a) => a.startsWith('--only='))?.slice(7) ?? '';
const rt = path.resolve(argv.find((a) => !a.startsWith('--')) ?? path.join(root, 'bin', 'aetox-rt' + exe));
const work = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'aetox-cmake-')));
const base = { ...process.env, CC: 'gcc', CXX: 'g++' }; for (const k of Object.keys(base)) if (/^(CMAKE_|CCACHE_|CFLAGS|CXXFLAGS|CPATH)/.test(k)) delete base[k];
let passed = 0, failed = 0;
const check = (n, ok, why) => { ok ? passed++ : failed++; console.log(`${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : '\n' + String(typeof why === 'string' ? why : JSON.stringify(why, null, 1)).slice(0, 2500)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const run = (cmd, args, o = {}) => new Promise((done) => { const c = spawn(cmd, args, { ...o, windowsHide: true }); let out = '', err = ''; c.stdout.on('data', (d) => out += d); c.stderr.on('data', (d) => err += d); c.on('error', (e) => done({ code: -1, out, err: String(e) })); c.on('close', (code) => done({ code, out, err, all: out + err })); });

/// A cache of its own for each group of cases, so that a first build is one.
const group = (name) => {
  const home = path.join(work, name), cache = path.join(home, 'cache'), log = path.join(home, 'log'); fs.mkdirSync(cache, { recursive: true });
  const env = { ...base, AETOX_CC_LOG: log, ...(win ? { LOCALAPPDATA: cache } : { XDG_CACHE_HOME: cache }) };
  const g = {
    home, cache, env,
    dir: (n, files) => { const d = path.join(home, n); for (const [f, t] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(d, f)), { recursive: true }); fs.writeFileSync(path.join(d, f), t); } return d; },
    write: (d, f, t) => fs.writeFileSync(path.join(d, f), t),
    config: (d, more = [], b = path.join(d, 'build')) => run(rt, ['cmake', '-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Debug', '-S', d, '-B', b, ...more], { env }),
    plainConfig: (d, more = [], b = path.join(d, 'build')) => run('cmake', ['-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Debug', '-S', d, '-B', b, ...more], { env: base }),
    /// Builds, and what the lane did with each file.
    build: async (d, b = path.join(d, 'build'), more = []) => { fs.rmSync(log, { force: true }); await sleep(30); const r = await run(rt, ['cmake', '--build', b, ...more], { env }); r.did = {}; for (const l of fs.existsSync(log) ? fs.readFileSync(log, 'utf8').trim().split('\n') : []) { const [what, f] = l.split(' '); r.did[path.basename(f).replace(/\.(obj|o|exe)$/, '')] = what; } return r; },
    plainBuild: (d, b = path.join(d, 'build')) => run('cmake', ['--build', b], { env: base }),
    app: async (d, b = path.join(d, 'build')) => (await run(path.join(b, 'app' + exe), [])).out.replace(/\r/g, ''),
    obj: (b, n) => { const f = fs.readdirSync(b, { recursive: true }).map(String).find((f) => path.basename(f).startsWith(n + '.o')); return fs.readFileSync(path.join(b, f)); },
  };
  return g;
};
const objects = (did, ...not) => Object.entries(did).filter(([k]) => k !== 'app' && !not.includes(k)).map(([, v]) => v);
const all = (did, what, ...not) => { const v = objects(did, ...not); return v.length > 0 && v.every((x) => x === what); };
const fwd = (p) => p.replaceAll('\\', '/');

const small = {
  'CMakeLists.txt': 'cmake_minimum_required(VERSION 3.20)\nproject(p C CXX)\nset(CMAKE_CXX_STANDARD 17)\nconfigure_file(src/gen.h.in gen.h)\nadd_executable(app src/main.cpp src/b.cpp src/c.c)\ntarget_include_directories(app PRIVATE inc ${CMAKE_BINARY_DIR})\ntarget_compile_options(app PRIVATE -Wall)\n',
  'src/gen.h.in': '#define FROM_CMAKE "@PROJECT_NAME@"\n',
  'src/main.cpp': '#include <iostream>\n#include "b.h"\n#include "gen.h"\nextern "C" int c(int);\nint main() { std::cout << b(1) << " " << c(2) << " " << FROM_CMAKE << "\\n"; }\n',
  'src/b.cpp': '#include "b.h"\n#include <vector>\nint b(int x) { std::vector<int> v(3, x); int unused_here; return v.size() + ADD; }\n',
  'src/c.c': '#include "b.h"\nint c(int x) { return x * 10 + ADD; }\n',
  'inc/b.h': '#pragma once\n#define ADD 1\n#ifdef __cplusplus\nint b(int);\n#endif\n',
};

/// Slow enough for a head.
const inc = ['iostream', 'regex', 'map', 'functional'].map((h) => `#include <${h}>\n`).join('');
const slowly = { 'CMakeLists.txt': 'cmake_minimum_required(VERSION 3.20)\nproject(p CXX)\nadd_executable(app main.cpp)\ntarget_include_directories(app PRIVATE inc)\n', 'main.cpp': `// the head\n${inc}#include "own.h"\n#define SAY 1\nint main() { std::regex r("a+"); std::cout << std::regex_match("aaa", r) << OWN << SAY << "\\n"; }\n`, 'own.h': '#pragma once\n#define OWN 5\n', 'inc/none.h': '' };

const groups = {
  async common() {
    const g = group('common'), p = g.dir('plain', small), one = g.dir('one', small), two = g.dir('two', small);
    const [, c1, c2] = await Promise.all([g.plainConfig(p), g.config(one), g.config(two)]); check('it configures', c1.code === 0 && c2.code === 0, c1);
    const r0 = await g.plainBuild(p), r1 = await g.build(one), want = await g.app(p);
    check('the first build is the same program', r1.code === 0 && want === '4 21 p\n' && await g.app(one) === want && all(r1.did, 'kept'), r1);
    const warn = (r, d) => r.all.replaceAll(fwd(d), 'DIR').split('\n').filter((l) => /unused_here|warning/.test(l)).join('\n');
    check('and says what GCC says', warn(r0, p).includes('unused_here') && warn(r1, one) === warn(r0, p), [warn(r0, p), warn(r1, one)]);
    const r2 = await g.build(two);
    check('a second checkout takes every object', r2.code === 0 && all(r2.did, 'taken') && await g.app(two) === want, r2);
    check('with its warnings, about its own files', warn(r2, two) === warn(r0, p) && !r2.all.includes(fwd(one)), r2.all);
    const o = g.obj(path.join(two, 'build'), 'b.cpp').toString('latin1');
    check('and its own folder in the debug information', o.includes(fwd(two) + '/src') && !o.includes(fwd(one)) && !o.includes('AETOX-FOLDER'), o.match(/[\x20-\x7e]{30,}/g)?.slice(0, 20));
    if (spawnSync('gdb', ['--version']).status === 0) { const q = await run('gdb', ['-batch', '-ex', 'break b.cpp:3', '-ex', 'run', '-ex', 'info source', '-ex', 'list 3,3', path.join(two, 'build', 'app' + exe)]); check('gdb stops there and shows the source of this checkout', q.all.includes('std::vector<int> v(3, x)') && fwd(q.all).includes(fwd(two) + '/src/b.cpp') && !fwd(q.all).includes(fwd(one)), q.all); }
    const n = await g.build(two); check('then there is nothing to do', /no work to do/.test(n.all) && Object.keys(n.did).length === 0, n);
    g.write(two, 'inc/b.h', small['inc/b.h'].replace('ADD 1', 'ADD 5')); const h = await g.build(two);
    check('an edit of a header reaches every object that was taken', h.code === 0 && all(h.did, 'kept') && await g.app(two) === '8 25 p\n', h);
    const r3 = await g.build(one, undefined, ['--clean-first']); check('a clean build of the other one is not touched by it', all(r3.did, 'taken') && await g.app(one) === want, r3);
    g.write(two, 'inc/b.h', small['inc/b.h']); const back = await g.build(two); check('the edit taken back is taken from the cache', all(back.did, 'taken') && await g.app(two) === want, back);
    g.write(one, 'src/c.c', 'int c(int x) { return nothing; }\n'); g.write(p, 'src/c.c', 'int c(int x) { return nothing; }\n'); const e0 = await g.plainBuild(p), e1 = await g.build(one);
    const errs = (r, d) => r.all.replaceAll(fwd(d), 'DIR').split('\n').filter((l) => /^DIR|\^|\|/.test(l)).join('\n'); check('an error is GCC\'s', e1.code !== 0 && errs(e0, p).includes('nothing') && errs(e1, one) === errs(e0, p), [errs(e0, p), errs(e1, one)]);
    g.write(one, 'src/c.c', small['src/c.c']); const ok = await g.build(one); check('and mended it builds', ok.code === 0 && await g.app(one) === want, ok);
    const nin = await run('ninja', ['-C', path.join(one, 'build'), '-t', 'clean'], { env: g.env }).then(() => run('ninja', ['-C', path.join(one, 'build')], { env: g.env })); check('ninja by hand goes through it too', nin.code === 0 && await g.app(one) === want, nin);
  },
  async links() {
    const g = group('links'), d = g.dir('one', small), p = g.dir('plain', small); await Promise.all([g.config(d), g.plainConfig(p)]);
    const a = await g.build(d); check('the linked program runs', a.code === 0 && await g.app(d) === '4 21 p\n' && ['lld', 'plain'].includes(a.did.app), a); console.log(`     linked by: ${a.did.app}`);
    for (const x of [d, p]) g.write(x, 'src/c.c', 'int nowhere(int);\nint c(int x) { return nowhere(x); }\n'); const e = await g.build(d), f = await g.plainBuild(p);
    const say = (r) => r.all.split('\n').filter((l) => /undefined|nowhere/.test(l)).map((l) => l.replace(/^.*?(undefined)/, '$1')).join('\n'); check('a link error is their linker\'s, and said once', e.code !== 0 && say(f) !== '' && say(e) === say(f), [say(f), say(e)]);
    const own = g.dir('own', small); const c = await g.config(own, ['-DCMAKE_CXX_COMPILER_LAUNCHER=cmake;-E;env']), t = fs.readFileSync(path.join(own, 'build', 'CMakeCache.txt'), 'utf8'); check('a launcher of their own stays', c.code === 0 && /CXX_COMPILER_LAUNCHER:\w+=cmake;-E;env/.test(t), c);
  },
  async places() {
    const files = { ...small, 'src/c.c': '#include <assert.h>\n#include "b.h"\nint c(int x) { assert(x > 0); return x * 10 + ADD; }\n', 'src/b.cpp': '#include "b.h"\nconst char *where() { return __FILE__; }\nint b(int) { return 3 + ADD; }\n', 'src/main.cpp': small['src/main.cpp'].replace('int main() {', 'const char *where();\nint main() { std::cout << where() << "\\n";') };
    const g = group('places'), one = g.dir('one', files), two = g.dir('the second one', files), b2 = path.join(g.home, 'out of it');
    await Promise.all([g.config(one), g.config(two, [], b2)]); const r1 = await g.build(one); check('a file with its own name in it is tied to the folder', r1.code === 0 && r1.did['b.cpp'] === 'bound' && r1.did['c.c'] === 'bound' && r1.did['main.cpp'] === 'kept', r1);
    const r2 = await g.build(two, b2); check('so another folder, with spaces and the build outside, says its own', r2.code === 0 && (await g.app(two, b2)).startsWith(fwd(two) + '/src/b.cpp\n') && r2.did['b.cpp'] === 'bound', [r2, await g.app(two, b2)]);
    const m = path.join(g.home, 'gcc.o'); spawnSync('gcc', ['-Wall', '-I' + fwd(two) + '/inc', '-I' + fwd(b2), '-c', fwd(two) + '/src/c.c', '-o', m]); const bare = (f) => { spawnSync('objcopy', ['--strip-debug', f, f + '.bare']); return fs.readFileSync(f + '.bare'); }, l = path.join(g.home, 'lane.o'); fs.writeFileSync(l, g.obj(b2, 'c.c')); check('an assert moves to the other folder, as GCC compiles it there', r2.did['c.c'] === 'moved' && bare(m).includes(fwd(two) + '/src/c.c') && bare(m).equals(bare(l)), [r2.did, bare(m).length, bare(l).length]);
    const own = (n, files) => g.dir(n, { ...files, 'inc/b.h': small['inc/b.h'] + '#define WHERE (sizeof(__FILE__))\n', 'src/c.c': '#include <assert.h>\n#include "b.h"\nint c(int x) { assert(x > 0); return WHERE; }\n' }), o1 = own('own1', small), o2 = own('own number 2', small); await Promise.all([g.config(o1), g.config(o2)]); const w1 = await g.build(o1), w2 = await g.build(o2), len = (d) => (fwd(d) + '/src/c.c').length + 1; const mo = { ...small, 'inc/b.h': small['inc/b.h'] + '#define assert(x) ((x) ? sizeof(__FILE__) : 0)\n', 'src/c.c': '#include "b.h"\nint c(int x) { return assert(x); }\n' }, o3 = g.dir('own3', mo), o4 = g.dir('own number 4', mo); await Promise.all([g.config(o3), g.config(o4)]); const w3 = await g.build(o3), w4 = await g.build(o4);
    check('nor an assert of their own that does', w3.code === 0 && w4.code === 0 && await g.app(o3) === `4 ${len(o3)} p\n` && await g.app(o4) === `4 ${len(o4)} p\n`, [w3.did, w4.did, await g.app(o3), await g.app(o4)]);
    const third = g.dir('a third', mo); await g.config(third); const w5 = await g.build(third), w6 = await g.build(o4, undefined, ['--clean-first']); check('and what did not ask is taken by the third', w5.did['c.c'] === 'kept' && w5.did['main.cpp'] === 'taken' && all(w6.did, 'taken') && await g.app(third) === `4 ${len(third)} p\n` && await g.app(o4) === `4 ${len(o4)} p\n`, [w5.did, w6.did]);
    check('a macro that counts the letters of the path does not move', w1.did['c.c'] === 'bound' && w2.did['c.c'] === 'bound' && await g.app(o1) === `4 ${len(o1)} p\n` && await g.app(o2) === `4 ${len(o2)} p\n`, [w1.did, w2.did, await g.app(o1), await g.app(o2)]);
    const o = g.obj(b2, 'main.cpp').toString('latin1'); check('and what it took has both of its folders', r2.did['main.cpp'] === 'taken' && o.includes(fwd(two)) && fwd(o).includes(fwd(b2)) && !o.includes(fwd(one)), [r2.did, o.match(/[\x20-\x7e]{30,}/g)?.slice(0, 9)]);
    const again = await g.build(one, undefined, ['--clean-first']); check('in the same folder they are taken', all(again.did, 'taken') && (await g.app(one)).startsWith(fwd(one)), again);
    const n = await g.build(two, b2); check('ninja reads the dependencies with spaces', /no work to do/.test(n.all), n);
    g.write(two, 'inc/b.h', small['inc/b.h'].replace('ADD 1', 'ADD 2')); const h = await g.build(two, b2); check('and sees their header', h.code === 0 && (await g.app(two, b2)).endsWith('5 22 p\n'), [h, await g.app(two, b2)]);
  },
  async headers() {
    const files = { ...small, 'CMakeLists.txt': small['CMakeLists.txt'].replace('PRIVATE inc', 'PRIVATE first inc'), 'first/readme': '', 'src/c.c': '#include <b.h>\n#if __has_include("extra.h")\n#include "extra.h"\n#else\n#define EXTRA 0\n#endif\nint c(int x) { return x * 10 + ADD + EXTRA; }\n', 'src/b.cpp': '#include "b.h"\nint b(int) { return sizeof(__TIME__) + ADD; }\n' }, blob = (t) => ({ 'CMakeLists.txt': 'cmake_minimum_required(VERSION 3.20)\nproject(p C)\nadd_executable(app a.c)\ntarget_include_directories(app PRIVATE .)\n', 'a.c': '#include <stdio.h>\n__asm__(".globl blob\\nblob:\\n.incbin \\"' + 'BLOB' + '\\"\\n.byte 0\\n.text\\n");\nextern const char blob[];\nint main(void) { puts(blob); }\n', 'blob.txt': t });
    const g = group('headers'), one = g.dir('one', files), two = g.dir('two', { ...files, 'first/b.h': small['inc/b.h'].replace('ADD 1', 'ADD 7') }), three = g.dir('three', { ...files, 'inc/extra.h': '#define EXTRA 100\n' });
    await Promise.all([g.config(one), g.config(two), g.config(three)]); const r1 = await g.build(one); check('a file with the time in it is not kept', r1.code === 0 && r1.did['b.cpp'] === 'built' && r1.did['c.c'] === 'kept', r1);
    const r2 = await g.build(two); check('a header that comes before the known one is seen', r2.did['c.c'] === 'kept' && await g.app(two) === '16 27 p\n', [r2, await g.app(two)]);
    const r3 = await g.build(three); check('one that __has_include finds now is seen', r3.did['c.c'] === 'kept' && await g.app(three) === '10 121 p\n', [r3, await g.app(three)]);
    const x = g.dir('blob', blob('first')); g.write(x, 'a.c', fs.readFileSync(path.join(x, 'a.c'), 'utf8').replace('BLOB', fwd(x) + '/blob.txt')); await g.config(x); const i1 = await g.build(x), o1 = await g.app(x); g.write(x, 'blob.txt', 'second'); const i2 = await g.build(x, undefined, ['--clean-first']); check('a file that the assembler reads is not missed', i1.code === 0 && o1 === 'first\n' && i2.code === 0 && await g.app(x) === 'second\n', [i1, o1, i2, await g.app(x)]);
    const r4 = await g.config(one, ['-DCMAKE_C_FLAGS=-DEXTRA_ONE=1 -O1']).then(() => g.build(one)); check('other flags are another object', r4.did['c.c'] === 'kept', r4);
  },
  async modern() {
    const g = group('modern'), files = { ...small, 'CMakeLists.txt': small['CMakeLists.txt'].replace('3.20', '3.28').replace('STANDARD 17', 'STANDARD 20') }, one = g.dir('one', files), two = g.dir('two', files);
    await Promise.all([g.config(one), g.config(two)]); const r1 = await g.build(one), r2 = await g.build(two); check('C++20 as cmake 3.28 builds it is kept and taken', r1.code === 0 && r2.code === 0 && r2.did['b.cpp'] === 'taken' && r2.did['main.cpp'] === 'taken' && await g.app(two) === '4 21 p\n', [r1.did, r2]);
    const pch = { ...small, 'CMakeLists.txt': small['CMakeLists.txt'] + 'target_precompile_headers(app PRIVATE $<$<COMPILE_LANGUAGE:CXX>:<vector$<ANGLE-R>> inc/b.h)\n' }, x = g.dir('pch', pch); await g.config(x); const r3 = await g.build(x); g.write(x, 'inc/b.h', small['inc/b.h'].replace('ADD 1', 'ADD 3')); const r4 = await g.build(x); check('a precompiled header of the project is left to GCC', r3.code === 0 && r4.code === 0 && r3.did['b.cpp'] === 'plain' && await g.app(x) === '6 23 p\n', [r3, r4, await g.app(x)]);
  },
  async together() {
    const g = group('together'), dirs = ['a', 'b', 'c'].map((n) => g.dir(n, small)); await Promise.all(dirs.map((d) => g.config(d)));
    const r = await Promise.all(dirs.map((d) => run(rt, ['cmake', '--build', path.join(d, 'build')], { env: g.env }))); check('three builds at the same time', r.every((x) => x.code === 0) && (await Promise.all(dirs.map((d) => g.app(d)))).every((o) => o === '4 21 p\n'), r);
    const cc = path.join(g.cache, 'aetox-rt', 'cc'); for (const f of fs.readdirSync(cc, { recursive: true }).map(String)) if (f.endsWith('.o')) fs.writeFileSync(path.join(cc, f), 'torn'); else if (/^..[\\/]/.test(f) && fs.statSync(path.join(cc, f)).size % 2) fs.writeFileSync(path.join(cc, f), '[{"de');
    const t = await g.build(dirs[0], undefined, ['--clean-first']); check('a damaged cache costs a compile and no more', t.code === 0 && await g.app(dirs[0]) === '4 21 p\n', t);
    const r2 = await g.build(dirs[1], undefined, ['--clean-first']); check('and is mended', all(r2.did, 'taken'), r2);
  },
  async heads() {
    // An assert, as most projects have one: the folder is in the object.
    const files = { ...slowly, 'main.cpp': slowly['main.cpp'].replace('#define SAY', '#include <cassert>\n#define SAY').replace('int main() {', 'int main(int n, char **) { assert(n > 0);') };
    const g = group('heads'), d = g.dir('one', files), heads = path.join(g.cache, 'aetox-rt', 'cc', 'heads'); await g.config(d);
    const edit = (n) => g.write(d, 'main.cpp', files['main.cpp'].replace('SAY 1', 'SAY ' + n)); const a = await g.build(d); edit(2); const t = Date.now(), b = await g.build(d), took = Date.now() - t;
    const ok = () => fs.existsSync(heads) && fs.readdirSync(heads).some((h) => fs.existsSync(path.join(heads, h, 'ok'))); const early = ok(); const before = Date.now(); while (!ok() && Date.now() - before < 180000) await sleep(200);
    check('the second edit has a head made, and does not wait for it', a.did['main.cpp'] === 'bound' && b.did['main.cpp'] === 'bound' && !early && ok(), [a.did, b.did, took, early]); while (fs.existsSync(path.join(heads, 'lock'))) await sleep(100);
    edit(3); const c = await g.build(d); check('the third is compiled with it', c.code === 0 && c.did['main.cpp'] === 'headed' && await g.app(d) === '153\n', c);
    const p = path.join(d, 'plain.o'); spawnSync('g++', ['-g', '-I' + fwd(d) + '/inc', '-c', fwd(d) + '/main.cpp', '-o', p]); const code = (f) => { spawnSync('objcopy', ['--strip-debug', f, f + '.bare']); return fs.readFileSync(f + '.bare'); }; const mine = path.join(d, 'mine.o'); fs.writeFileSync(mine, g.obj(path.join(d, 'build'), 'main.cpp')); check('to the same code as without', code(p).length > 1000 && code(p).equals(code(mine)), [code(p).length, code(mine).length]);
    g.write(d, 'own.h', files['own.h'].replace('5', '6')); const e = await g.build(d); check('ninja and the lane see a header that is in the head', e.code === 0 && e.did['main.cpp'] === 'bound' && await g.app(d) === '163\n', [e, await g.app(d)]);
    g.write(d, 'own.h', files['own.h']); edit(2); await g.build(d); edit(8); await g.build(d); edit(9); const s2 = Date.now(); await g.build(d); while (!ok() && Date.now() - s2 < 180000) await sleep(200); while (fs.existsSync(path.join(heads, 'lock'))) await sleep(100);
    edit('nothing_here'); const x = await g.build(d), y = spawnSync('g++', ['-g', '-I' + fwd(d) + '/inc', '-c', fwd(d) + '/main.cpp', '-o', p], { encoding: 'utf8' }); check('an error with a head is GCC\'s', x.code !== 0 && x.did['main.cpp'] === 'failed' && y.stderr.includes('nothing_here') && x.all.replace(/\r/g, '').includes(y.stderr.replace(/\r/g, '').trim()), [x.all, y.stderr]);
    edit(4); const z = await g.build(d); check('and mended it runs', z.code === 0 && await g.app(d) === '154\n', z);
  },
  async twice() {
    const files = slowly, g = group('twice'), heads = path.join(g.cache, 'aetox-rt', 'cc', 'heads');
    // A header that says something else each time it is read, and a source that
    // looks at it only after the head could have been made.
    const twice = g.dir('twice', { ...files, 'own.h': '#ifndef N\n#define N 1\n#define OWN 1\n#else\n#undef OWN\n#define OWN 2\n#endif\n' }); await g.config(twice); const seen = []; for (const n of [1, 2, 3, 4]) { g.write(twice, 'main.cpp', files['main.cpp'].replace('SAY 1', 'SAY ' + n).replace('<< OWN', n < 3 ? '<< 1' : '<< OWN')); const r = await g.build(twice); seen.push([r.did['main.cpp'], await g.app(twice)]); await sleep(300); for (const t = Date.now(); Date.now() - t < 180000 && fs.existsSync(path.join(heads, 'lock'));) await sleep(100); }
    check('a header that is not the same twice is never in a head', seen.every(([w, o], i) => w === 'kept' && o === `11${i + 1}\n`), seen);
  },
};

// The two that wait for the background go last, when the computer is free.
const late = ['heads', 'twice'], chosen = Object.keys(groups).filter((n) => n.includes(only));
for (const part of [chosen.filter((n) => !late.includes(n)), chosen.filter((n) => late.includes(n))]) await Promise.all(part.map((n) => groups[n]().catch((e) => check(n, false, e.stack))));
for (let i = 0; i < 20; i++) try { fs.rmSync(work, { recursive: true, force: true }); break; } catch { await sleep(250); }
console.log(`cmake-lane: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
