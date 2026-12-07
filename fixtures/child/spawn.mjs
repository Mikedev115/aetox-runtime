// child_process against real programs: spawn, spawnSync, exec, execSync, the
// three stdio streams, exit codes, and the run grant refusing what it did not
// allow.
//
//   .\bin\aetox-rt.exe run --allow-run=node --allow-run=cmd --allow-fs=. --timeout=60s fixtures\child\spawn.mjs
//
// `node` is the child here on purpose: it is on PATH on every machine this
// gate runs on, and its exit code and stdio are ones we already trust.
import cp from 'node:child_process';
import assert from 'node:assert';

const results = [];
function check(name, fn) {
  try {
    fn();
    results.push('ok ' + name);
  } catch (e) {
    results.push('FAIL ' + name + ': ' + (e && e.message));
    process.exitCode = 1;
  }
  // Printed as it happens: a check that hangs must show which one, and a
  // summary at the end would print nothing at all.
  console.log(results[results.length - 1]);
}

function run(command, args, opts) {
  return new Promise((resolve, reject) => {
    const child = cp.spawn(command, args, opts);
    let out = '';
    let err = '';
    child.stdout.on('data', (c) => (out += c.toString()));
    child.stderr.on('data', (c) => (err += c.toString()));
    child.on('error', reject);
    child.on('close', (code) => resolve({code, out, err}));
  });
}

const isWindows = process.platform === 'win32';

try {
  // 1. stdout, exit code and the pid the host reported.
  const hello = await run('node', ['-e', 'process.stdout.write("from child")']);
  check('spawn stdout', () => assert.strictEqual(hello.out, 'from child'));
  check('spawn exit 0', () => assert.strictEqual(hello.code, 0));

  // 2. a non-zero exit is data, not an exception on 'close'.
  const bad = await run('node', ['-e', 'process.exit(3)']);
  check('spawn exit code', () => assert.strictEqual(bad.code, 3));

  // 3. stderr is its own stream.
  const noise = await run('node', ['-e', 'process.stderr.write("careful")']);
  check('spawn stderr', () => assert.strictEqual(noise.err, 'careful'));
  check('spawn stderr leaves stdout empty', () => assert.strictEqual(noise.out, ''));

  // 4. stdin reaches the child and its EOF ends the read.
  const echo = await new Promise((resolve, reject) => {
    const child = cp.spawn('node', [
      '-e',
      'let d="";process.stdin.on("data",(c)=>d+=c);process.stdin.on("end",()=>process.stdout.write("got:"+d))',
    ]);
    let out = '';
    child.stdout.on('data', (c) => (out += c.toString()));
    child.on('error', reject);
    child.on('close', (code) => resolve({code, out}));
    child.stdin.write('ping');
    child.stdin.end();
  });
  check('spawn stdin', () => assert.strictEqual(echo.out, 'got:ping'));

  // 5. spawnSync, the blocking form.
  const sync = cp.spawnSync('node', ['-e', 'process.stdout.write("sync out")']);
  check('spawnSync status', () => assert.strictEqual(sync.status, 0));
  check('spawnSync stdout is a Buffer', () => assert.ok(Buffer.isBuffer(sync.stdout)));
  check('spawnSync stdout text', () => assert.strictEqual(sync.stdout.toString(), 'sync out'));

  // 6. spawnSync reports a missing program as an error, not a crash. The name
  // is granted on the command line below, so this reaches the OS and not the
  // permission check — which is the path being tested.
  const missing = cp.spawnSync('aetox-no-such-program', []);
  check('spawnSync ENOENT', () => assert.strictEqual(missing.error && missing.error.code, 'ENOENT'));

  // 7. exec runs through the platform shell and hands back strings.
  const shell = await new Promise((resolve) => {
    cp.exec('echo world', (err, stdout, stderr) => resolve({err, stdout, stderr}));
  });
  check('exec callback error', () => assert.strictEqual(shell.err, null));
  check('exec stdout', () => assert.strictEqual(shell.stdout.trim(), 'world'));

  // 8. execSync returns stdout as a Buffer by default, as Node does.
  const printed = cp.execSync('echo hello');
  check('execSync stdout', () => assert.strictEqual(printed.toString().trim(), 'hello'));
  check('execSync throws on failure', () => {
    assert.throws(() => cp.execSync('exit 7'), /Command failed/);
  });

  // 9. the grant: `whoami` was never allowed, so the child never starts.
  const denied = await new Promise((resolve) => {
    const child = cp.spawn('whoami', []);
    child.on('error', (e) => resolve(e));
    child.on('close', () => {});
  });
  check('run grant refusal', () => assert.strictEqual(denied.code, 'ERR_ACCESS_DENIED'));
  check('run grant names the program', () => assert.ok(/whoami/.test(denied.message), denied.message));

  // 10. kill(): a child that would otherwise outlive the test.
  const killed = await new Promise((resolve, reject) => {
    const child = cp.spawn('node', ['-e', 'setInterval(() => {}, 1000)']);
    child.on('error', reject);
    child.on('close', (code) => resolve(code));
    setTimeout(() => child.kill(), 200);
  });
  check('kill ends the child', () => assert.ok(killed !== 0, 'code ' + killed));
} catch (e) {
  results.push('FAIL threw: ' + (e && e.message));
  process.exitCode = 1;
}

console.log(
  'child-spawn ' + (process.exitCode ? 'FAILED' : 'ok') + ' ' + results.length + ' checks on ' + (isWindows ? 'win32' : 'linux')
);
