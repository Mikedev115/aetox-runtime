// A worker that throws: the parent must see the same message Node gives and
// still exit 0 itself.
import { Worker } from 'node:worker_threads';

const w = new Worker(new URL('./thrower.mjs', import.meta.url));
w.on('error', (err) => {
  console.log('error', err.message);
});
w.on('exit', (code) => {
  console.log('exit', code);
});
