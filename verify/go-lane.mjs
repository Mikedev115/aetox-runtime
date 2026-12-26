// The gate of `aetox-rt go` (docs/adr/0006): every line answers as `go` does.
//
//   node verify/go-lane.mjs [path of aetox-rt]
//   ONLY=long node verify/go-lane.mjs ...      the cases with that in their name
//
// Each case runs once with go and once through the lane on the same module, and
// output (times aside), streams and exit code must be equal. Needs go on PATH.
// exit 0 every case passed; 1 a case failed; 2 no go here.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (spawnSync('go', ['version']).status !== 0) { console.log('go-lane: no go on PATH'); process.exit(2); }
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const rt = path.resolve(process.argv[2] ?? path.join(root, 'bin', process.platform === 'win32' ? 'aetox-rt.exe' : 'aetox-rt'));
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'aetox go lane-'));     // with a space, on purpose
const put = (f, s) => { fs.mkdirSync(path.dirname(path.join(work, f)), { recursive: true }); fs.writeFileSync(path.join(work, f), s); };
const env = { ...process.env }; for (const k of ['GOGC', 'GOMAXPROCS', 'GOMEMLIMIT', 'GOFLAGS']) delete env[k];
put('go.mod', 'module example.com/lane // a comment\n\ngo 1.21\n');
put('ok/a.go', 'package ok\n\nfunc Two() int { return 2 }\n');
put('ok/a_test.go', `package ok
import ("fmt"; "os"; "runtime"; "runtime/debug"; "testing"; "time")
func TestTwo(t *testing.T) { if Two() != 2 { t.Fatal("no") } }
func TestPrints(t *testing.T) { fmt.Println("a line"); fmt.Fprintln(os.Stderr, "an error line"); t.Log("a log") }
func TestFails(t *testing.T) { if os.Getenv("FAIL") != "" { t.Fatal("it failed") } }
func TestPanics(t *testing.T) { if os.Getenv("PANIC") != "" { panic("boom") } }
func TestExits(t *testing.T) { if os.Getenv("EXIT") != "" { os.Exit(5) } }
func TestExitsZero(t *testing.T) { if os.Getenv("EXIT0") != "" { os.Exit(0) } }
func TestSlow(t *testing.T) { if os.Getenv("SLOW") != "" { time.Sleep(time.Minute) } }
func TestSkips(t *testing.T) { t.Skip("not today") }
func TestSettings(t *testing.T) { gc := debug.SetGCPercent(100); wd, _ := os.Getwd(); fmt.Println(runtime.GOMAXPROCS(0) == runtime.NumCPU(), gc, os.Getenv("GOGC")+os.Getenv("GOMEMLIMIT")+os.Getenv("GOMAXPROCS") == "", wd, os.Getenv("PWD")) }
func TestStdin(t *testing.T) { n, err := os.Stdin.Read(make([]byte, 1)); fmt.Println(n, err) }
`);
put('none/a.go', 'package none\n');
put('broken/a.go', 'package broken\n'); put('broken/a_test.go', 'package broken\nimport "testing"\nfunc TestX(t *testing.T) { undefinedThing() }\n');
put('vet/a.go', 'package vet\n'); put('vet/a_test.go', 'package vet\nimport ("fmt"; "testing")\nfunc TestX(t *testing.T) { fmt.Printf("%d\\n", "x") }\n');
put('ext/a.go', 'package ext\nfunc One() int { return 1 }\n'); put('ext/a_test.go', 'package ext_test\nimport ("testing"; "example.com/lane/ext")\nfunc TestX(t *testing.T) { if ext.One() != 1 { t.Fatal() } }\n');
put('cmd/hi/main.go', `package main
import ("bufio"; "fmt"; "os"; "runtime"; "runtime/debug"; "strconv")
func main() { l, _ := bufio.NewReader(os.Stdin).ReadString('\\n'); fmt.Println("hi", os.Args[1:], l, runtime.GOMAXPROCS(0) == runtime.NumCPU(), debug.SetGCPercent(100), os.Getenv("GOGC")); if len(os.Args) > 1 { n, _ := strconv.Atoi(os.Args[1]); os.Exit(n) } }
`);
put('one.go', 'package main\nfunc main() { println("one") }\n');

const plain = (s) => s.replaceAll('\r\n', '\n').replace(/\b\d+\.\d+s\b/g, 'T').replace(/\t\(cached\)/g, '\tT').replace(/0x[0-9a-f]+/g, '0xN').replace(/goroutine \d+/g, 'goroutine N').replace(/running tests:\n.*\n/g, 'running tests\n').replace(/\(\d+m?s\)/g, '(T)').replace(/^\t.*\.go:\d+.*$/gm, '\tFILE').replace(/, \d+ minutes/g, '');
const go = (via, args, more = {}) => {
  const r = spawnSync(via ? rt : 'go', via ? ['go', ...args] : args, { cwd: path.join(work, more.cwd ?? ''), env: { ...env, ...more.env }, input: more.input ?? '', encoding: 'utf8' });
  return { code: r.status, out: plain(r.stdout ?? ''), err: plain(r.stderr ?? ''), raw: r.stdout };
};
let failed = 0, passed = 0;
const check = (name, ok, why) => { if (ok) { passed++; console.log(`PASS ${name}`); } else { failed++; console.log(`FAIL ${name}\n${String(why).slice(0, 1500)}`); } };
const only = process.env.ONLY;
const same = (name, args, more = {}) => {
  if (only && !name.includes(only)) return;
  const a = go(false, args, more), b = go(true, args, more), pick = (r) => JSON.stringify(more.lines ? { code: r.code, out: (r.out.match(more.lines) ?? []).slice(0, 4) } : { code: r.code, out: r.out, err: r.err }, null, 1);
  check(name, pick(a) === pick(b) && (more.has === undefined || (a.out + a.err).includes(more.has)), `go:   ${pick(a)}\nlane: ${pick(b)}`);
};
for (const c of [['-count=1'], ['-count=1', '-v'], []]) {
  const t = c.join(' ') || 'no flag';
  same(`${t}: a test that passes`, ['test', ...c, '-run', 'TestTwo', './ok'], { has: 'ok  \texample.com/lane/ok' });
  same(`${t}: a test that prints`, ['test', ...c, '-run', 'TestPrints|TestSkips', './ok']);
  same(`${t}: a test that fails`, ['test', ...c, '-run', 'TestFails|TestTwo', './ok'], { env: { FAIL: '1' }, has: 'FAIL' });
  same(`${t}: a panic`, ['test', ...c, '-run', 'TestPanics', './ok'], { env: { PANIC: '1' }, lines: /^(panic: .*|FAIL.*|exit status.*|--- FAIL.*)$/gm });
  same(`${t}: an exit code`, ['test', ...c, '-run', 'TestExits$', './ok'], { env: { EXIT: '1' }, has: 'FAIL' });
  same(`${t}: os.Exit(0) in a test`, ['test', ...c, '-run', 'TestExitsZero', './ok'], { env: { EXIT0: '1' }, lines: /^(panic: .*|FAIL.*|exit status.*)$/gm });
  same(`${t}: no test of that name`, ['test', ...c, '-run', 'Nothing', './ok'], { has: '[no tests to run]' });
  same(`${t}: a package without tests`, ['test', ...c, './none'], { has: '[no test files]' });
  same(`${t}: a build that fails`, ['test', ...c, './broken'], { has: '[build failed]' });
  same(`${t}: a line vet refuses`, ['test', ...c, './vet'], { has: 'FAIL' });
  same(`${t}: a test package beside the package`, ['test', ...c, './ext'], { has: 'ok' });
}
same('the test keeps its GOMAXPROCS, GOGC, folder and PWD', ['test', '-count=1', '-v', '-run', 'TestSettings', './ok'], { has: 'true 100 true' });
same('the same without -count, where go starts the test', ['test', '-v', '-run', 'TestSettings', './ok'], { has: 'true 100 true' });
same('stdin is empty', ['test', '-count=1', '-v', '-run', 'TestStdin', './ok'], { input: 'x\n', has: '0 EOF' });
same('a test at its timeout', ['test', '-count=1', '-timeout=1s', '-run', 'TestSlow', './ok'], { env: { SLOW: '1' }, lines: /^(panic: .*|FAIL.*|exit status.*)$/gm });
same('all packages', ['test', '-count=1', './ok', './ext', './none']); same('./...', ['vet', './ok/...', './ext/...']);
same('from inside the package', ['test', '-count=1', '.'], { cwd: 'ok', has: 'example.com/lane/ok' }); same('no package named', ['test', '-run', 'TestTwo'], { cwd: 'ok' });
same('a flag this lane does not know', ['test', '-count=1', '-json', '-run', 'TestTwo', './ok'], { lines: /"Action":"(pass|fail)"/g });
same('a wrong flag', ['test', '-nosuchflag', './ok']); same('a package that is not there', ['test', '-count=1', './nothere']);
same('run: arguments, stdin, settings', ['run', './cmd/hi', '0', 'x y'], { input: 'line\n', has: 'true 100' }); same('run: exit code', ['run', './cmd/hi', '3'], { input: '\n' }); same('run: a file', ['run', 'one.go']); same('run: a build that fails', ['run', './broken']);
same('build', ['build', './...']); same('version', ['version']); same('env', ['env', 'GOMOD']);
{ // what is kept is never older than the source
  const t = ['test', '-count=1', '-run', 'TestTwo', './ok']; go(true, t); go(true, t); put('ok/a.go', 'package ok\n\nfunc Two() int { return 3 }\n'); const a = go(true, t); put('ok/a.go', 'package ok\n\nfunc Two() int { return 2 }\n'); const b = go(true, t);
  check('an edit is seen, and its undoing', a.code === 1 && b.code === 0, JSON.stringify([a, b]));
  const c = go(false, ['test', '-run', 'TestTwo', './ok']), d = go(true, ['test', '-run', 'TestTwo', './ok']); check("the lane reads go's cached results", c.code === 0 && d.raw.includes('(cached)'), JSON.stringify([c.raw, d.raw]));
  const e = go(true, ['test', '-count=1', '-ldflags=-X main.a=b', '-run', 'TestTwo', './ok']); check('own -ldflags', e.code === 0, JSON.stringify(e));
}
{ // a package big enough to be cut: 60 test files that one test does not need
  const filler = Array.from({ length: 700 }, (_, i) => `func fill_N_${i}(a int) int { return a + ${i} }`).join('\n');
  put('big/a.go', 'package big\n\nvar Seen []string\n\ntype T struct{}\n\nfunc Name(v any) string { if n, ok := v.(interface{ Nick() string }); ok { return n.Nick() }; return "none" }\n');
  for (let i = 0; i < 60; i++) put(`big/f${i}_test.go`, `package big\nimport "testing"\nfunc TestFill${i}(t *testing.T) { if fill_${i}_1(1) != 2 { t.Fatal() } }\n${filler.replaceAll('_N_', `_${i}_`)}\n`);
  put('big/init_test.go', 'package big\nfunc init() { Seen = append(Seen, "init") }\n'); put('big/var_test.go', 'package big\nvar made = register("var")\n'); put('big/reg_test.go', 'package big\nfunc register(s string) int { Seen = append(Seen, s); return 1 }\n');
  put('big/nick_test.go', 'package big\nfunc (T) Nick() string { return "nick" }\n');
  put('big/main_test.go', 'package big\nimport ("os"; "testing")\nfunc TestMain(m *testing.M) { Seen = append(Seen, "main"); os.Exit(m.Run()) }\n');
  put('big/x_test.go', 'package big\nimport ("fmt"; "sort"; "testing")\nfunc TestSeen(t *testing.T) { sort.Strings(Seen); fmt.Println(Seen, Name(T{})); help(t) }\n'); put('big/help_test.go', 'package big\nimport "testing"\nfunc help(t *testing.T) { t.Helper(); t.Log("helped") }\n');
  for (const c of [['-count=1', '-v'], ['-v']]) {
    const t = `cut, ${c.join(' ')}`;
    same(`${t}: init, TestMain, variables and methods of files -run does not name`, ['test', ...c, '-run', 'TestSeen', './big'], { has: '[init main var] nick' });
    same(`${t}: a test in another file`, ['test', ...c, '-run', '^TestFill7$', './big'], { has: '--- PASS: TestFill7' }); same(`${t}: tests in several`, ['test', ...c, '-run', 'TestFill1$|TestSeen', './big']); same(`${t}: no such test`, ['test', ...c, '-run', 'TestNope', './big']);
    put('big/f59_test.go', 'package big\nimport "testing"\nfunc TestFill59(t *testing.T) { gone() }\n'); same(`${t}: a file that is left out does not compile`, ['test', ...c, '-run', 'TestSeen', './big'], { has: '[build failed]' });
    put('big/f59_test.go', 'package big\nimport ("fmt"; "testing")\nfunc TestFill59(t *testing.T) { fmt.Printf("%d\\n", "x") }\n'); same(`${t}: vet refuses a file that is left out`, ['test', ...c, '-run', 'TestSeen', './big'], { has: 'FAIL' });
    put('big/f59_test.go', 'package big\nimport "testing"\nfunc TestFill59(t *testing.T) { x := 1 }\n'); same(`${t}: a variable not used in a file that is left out`, ['test', ...c, '-run', 'TestSeen', './big'], { has: 'declared and not used' });
    put('big/f59_test.go', 'package big\n');
  }
  const a = go(true, ['test', '-run', 'TestFill3$', './big']), b = go(true, ['test', '-run', 'TestFill3$', './big']); check("cut: go's cache answers the second time", a.code === 0 && b.raw.includes('(cached)'), JSON.stringify([a.raw, b.raw]));
}
{ // more names of files than one command line of Windows holds: go hands its tools a file then, also through the lane
  const name = (i) => `a_rather_long_name_of_a_source_file_so_that_few_of_them_are_enough_${i}`, all = Array.from({ length: 420 }, (_, i) => i);
  put('long/a.go', 'package long\n'); for (const i of all) put(`long/${name(i)}_test.go`, `package long\nimport "testing"\nfunc TestF${i}(t *testing.T) {}\n// ${'x'.repeat(2600)}\n`);
  put('longcmd/main.go', 'package main\nfunc main() { println(F7()) }\n'); for (const i of all) put(`longcmd/${name(i)}.go`, `package main\nfunc F${i}() int { return ${i} }\n`);
  let n = 0; const edit = () => { n++; put('long/a.go', `package long\n\nconst n = ${n}\n`); put('longcmd/n.go', `package main\n\nconst n = ${n}\n`); };    // or it is compiled already, and there is no command line
  const cold = (name, args, more) => { if (only && !`long: ${name}`.includes(only)) return; edit(); const a = go(false, args); edit(); const b = go(true, args); check(`long: ${name}`, a.code === b.code && a.out === b.out && a.err === b.err && (a.out + a.err).includes(more), JSON.stringify([a, b])); };
  cold('a package', ['test', './long'], 'ok  \texample.com/lane/long'); cold('./...', ['test', './long/...', './ext/...'], 'ok  \texample.com/lane/long');
  cold('-count=1', ['test', '-count=1', './long'], 'ok  \t'); cold('-cover', ['test', '-cover', './longcmd', './long'], 'coverage'); cold('-run of two', ['test', '-count=1', '-v', '-run', 'TestF7$|TestF300$', './long'], '--- PASS: TestF300');
  cold('run', ['run', '-gcflags=-e', './longcmd'], '7'); cold('run with a flag the lane does not know', ['run', '-x=false', './longcmd'], '7');
  put(`long/${name(3)}_test.go`, 'package long\nimport "testing"\nfunc TestF3(t *testing.T) { gone() }\n'); cold('an error is the compiler\'s own', ['test', './long'], 'undefined: gone');
}
fs.rmSync(work, { recursive: true, force: true });
console.log(`go-lane: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
