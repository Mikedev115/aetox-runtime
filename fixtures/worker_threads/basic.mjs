// A worker in another thread: the parent sends `{n, bytes}` and the worker
// answers with the square and the kind of the typed array it received.
import { Worker } from 'node:worker_threads';

const w = new Worker(new URL('./worker.mjs', import.meta.url));
w.on('message', (m) => {
  console.log('reply', m.square, m.kind);
});
w.on('exit', (code) => {
  console.log('exit', code);
});
w.postMessage({ n: 7, bytes: new Uint8Array([1, 2, 3]) });
