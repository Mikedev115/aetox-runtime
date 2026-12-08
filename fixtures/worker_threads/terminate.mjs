// A worker that never yields. Only a termination can stop this, and the
// parent must not hang waiting for it.
import { Worker } from 'node:worker_threads';

const w = new Worker(new URL('./spin.mjs', import.meta.url));
setTimeout(() => {
  w.terminate().then((code) => {
    console.log('terminated', code);
  });
}, 200);
