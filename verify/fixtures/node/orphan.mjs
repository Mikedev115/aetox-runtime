// N1 (c): the parent. It starts a detached child — a process the parent does
// not wait for and cannot reach with a plain process kill — and then spins like
// spin.mjs, so the only thing that can take the child down is the tree kill.
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const pidfile = process.argv[2];
if (!pidfile) {
  console.error('usage: node orphan.mjs <pidfile>');
  process.exit(2);
}
const child = spawn(process.execPath, [fileURLToPath(new URL('./orphan-child.mjs', import.meta.url)), pidfile], {
  detached: true,
  stdio: 'ignore',
});
child.unref();
console.log('spawned ' + child.pid);
while (true) {}
