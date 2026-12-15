// verify/sandbox.sh S2 fixture: a job spawns /bin/sh, which either reads or
// writes the path named on the command line: `read <path>` / `write <path>`.
// Run with --allow-run=sh and an fs grant — the child gets the job's grants
// and nothing wider (rust/src/native.rs child_argv).
import cp from 'node:child_process';

const [mode, target] = process.argv.slice(2);
const script = mode === 'write' ? 'printf "child-wrote\\n" > "$1"' : 'cat "$1"';
const r = cp.spawnSync('/bin/sh', ['-c', script, 'sh', target], { encoding: 'utf8' });
process.stdout.write('status=' + r.status + '\n');
process.stdout.write('out=' + JSON.stringify(r.stdout) + '\n');
process.stdout.write('err=' + JSON.stringify(r.stderr) + '\n');
