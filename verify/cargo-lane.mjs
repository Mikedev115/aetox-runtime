// The gate of `aetox-rt cargo` (docs/adr/0006), and what it gains.
//
//   node verify/cargo-lane.mjs [path of aetox-rt]
//
// Two checkouts of one small project with serde, serde_json and regex, built with
// cargo and through the lane, offline (the crates must be in cargo's cache once).
// exit 0 every case passed; 1 a case failed; 2 nothing to test here.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (spawnSync('cargo', ['--version']).status !== 0) { console.log('cargo-lane: no cargo on PATH'); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const rt = path.resolve(process.argv[2] ?? path.join(root, 'bin', process.platform === 'win32' ? 'aetox-rt.exe' : 'aetox-rt'));
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'aetox-cargo-'));
// A cache of its own, so that the first build is a first build.
const cache = path.join(work, 'cache'); fs.mkdirSync(cache);
const env = { ...process.env, CARGO_NET_OFFLINE: 'true', CARGO_TERM_COLOR: 'never' }; for (const k of ['RUSTC_WRAPPER', 'RUSTFLAGS', 'CARGO_TARGET_DIR']) delete env[k];
const laneEnv = process.platform === 'win32' ? { ...env, LOCALAPPDATA: cache } : { ...env, XDG_CACHE_HOME: cache };
const project = (name) => {
  const d = path.join(work, name); fs.mkdirSync(path.join(d, 'src'), { recursive: true });
  fs.writeFileSync(path.join(d, 'Cargo.toml'), '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n[features]\npretty = []\n[dependencies]\nserde = { version = "1", features = ["derive"] }\nserde_json = "1"\nregex = "1"\n[workspace]\n');
  fs.writeFileSync(path.join(d, 'src', 'main.rs'), 'use serde::{Deserialize, Serialize};\n#[derive(Serialize, Deserialize)]\nstruct P { x: i64, s: String }\nfn main() {\n    let p = P { x: 1, s: "ab1".into() };\n    println!("{} {}", serde_json::to_string(&p).unwrap(), regex::Regex::new(r"\\d").unwrap().is_match(&p.s));\n}\n#[cfg(test)]\nmod tests { #[test] fn t() { assert_eq!(serde_json::to_string(&1).unwrap(), "1"); } }\n');
  if (fs.existsSync(path.join(work, 'Cargo.lock'))) fs.copyFileSync(path.join(work, 'Cargo.lock'), path.join(d, 'Cargo.lock'));
  return d;
};
const run = (lane, d, args, more = {}) => { const t = performance.now(), r = spawnSync(lane ? rt : 'cargo', lane ? ['cargo', ...args] : args, { cwd: d, env: { ...(lane ? laneEnv : env), ...more }, encoding: 'utf8' }); return { code: r.status, out: r.stdout ?? '', err: r.stderr ?? '', s: (performance.now() - t) / 1000 }; };
const exe = (d, kind = 'debug') => spawnSync(path.join(d, 'target', kind, process.platform === 'win32' ? 'probe.exe' : 'probe'), { encoding: 'utf8' }).stdout;
const kept = () => { const h = path.join(cache, 'aetox-rt', 'crates'); return fs.existsSync(h) ? fs.readdirSync(h).length : 0; };
let failed = 0; const check = (n, ok, why) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : '\n' + String(why).slice(0, 1500)}`); };
const want = '{"x":1,"s":"ab1"} true\n', S = {};

const p0 = project('plain'); const a = run(false, p0, ['build']); if (a.code) { console.log('cargo-lane: the crates are not in cargo\'s cache\n' + a.err.slice(-400)); process.exit(2); }
fs.copyFileSync(path.join(p0, 'Cargo.lock'), path.join(work, 'Cargo.lock')); S['cargo, a new checkout'] = a.s;
const p1 = project('one'), p2 = project('two');
const b = run(true, p1, ['build']); S['lane, the first of all'] = b.s; check('the first build', b.code === 0 && exe(p1) === want && kept() > 3, JSON.stringify(b));
const n = kept(), c = run(true, p2, ['build']); S['lane, a new checkout'] = c.s; check('a second checkout takes them, and runs', c.code === 0 && exe(p2) === want && kept() === n, JSON.stringify([c, n, kept()]));
const d = run(true, p2, ['build', '-v']); check('nothing is built twice', d.code === 0 && !d.err.includes('Compiling') && !d.err.includes('Running'), d.err);
const e = run(false, p2, ['build', '-v']); check('plain cargo finds it all fresh too', e.code === 0 && !e.err.includes('Compiling'), e.err);
fs.appendFileSync(path.join(p2, 'src', 'main.rs'), '// edited\n'); const f = run(true, p2, ['build', '-v']); check('an edit builds the project and no crate', f.code === 0 && (f.err.match(/Compiling/g) ?? []).length === 1, f.err);
fs.rmSync(path.join(p2, 'target'), { recursive: true }); const g = run(true, p2, ['test']); check('tests after a clean', g.code === 0 && g.out.includes('1 passed'), JSON.stringify(g));
const h = run(true, p2, ['build', '--release']); check('another profile is another crate', h.code === 0 && kept() > n && exe(p2, 'release') === want, JSON.stringify(h));
const m = kept(), i = run(true, p2, ['build'], { RUSTFLAGS: '-Copt-level=1' }); check('other flags are another crate', i.code === 0 && kept() > m, JSON.stringify(i));
const k1 = run(false, p1, ['check']), k2 = run(true, p2, ['check']); check('check', k1.code === 0 && k2.code === 0, k2.err);
fs.writeFileSync(path.join(p1, 'src', 'main.rs'), 'fn main() { let x: i32 = "no"; }\n'); fs.copyFileSync(path.join(p1, 'src', 'main.rs'), path.join(p0, 'src', 'main.rs'));
const errs = (s) => s.split('\n').filter((l) => !/Compiling|Finished|warning: build failed/.test(l)).join('\n'); const l1 = run(false, p0, ['build']), l2 = run(true, p1, ['build']); check('an error is said as cargo says it', l1.code === l2.code && l1.code !== 0 && errs(l1.err) === errs(l2.err), l1.err + '\n---\n' + l2.err);
if (process.platform === 'win32') {
  // LLD links what is not optimised; what it cannot link, their own linker does.
  const main = path.join(p2, 'src', 'main.rs'), text = fs.readFileSync(main, 'utf8'), build = () => { fs.appendFileSync(main, '// again\n'); return run(true, p2, ['build', '-v']); };
  const o = build(); check('the program that LLD linked runs', o.code === 0 && exe(p2) === want, JSON.stringify(o));
  fs.writeFileSync(main, text.replace('fn main() {', 'unsafe extern "C" { fn nowhere_at_all(); }\nfn unused_one() {}\nfn main() { unsafe { nowhere_at_all() };'));
  const x = run(true, p2, ['build']), y = run(false, p2, ['build']); fs.writeFileSync(main, text);
  const count = (s, w) => s.split(w).length - 1;
  check('a link error is their linker\'s, and all is said once', x.code !== 0 && x.code === y.code && !/lld/i.test(x.err) && x.err.includes('nowhere_at_all') && count(x.err, 'unused_one') === count(y.err, 'unused_one') && count(x.err, 'linking with') === 1, x.err + '\n---\n' + y.err);
  const again = build(); check('and it builds again', again.code === 0 && exe(p2) === want, again.err);
}
fs.rmSync(work, { recursive: true, force: true }); for (const [k, v] of Object.entries(S)) console.log(`${k.padEnd(28)} ${v.toFixed(1)} s`);
console.log(`cargo-lane: ${failed} failed`); process.exit(failed ? 1 : 0);
