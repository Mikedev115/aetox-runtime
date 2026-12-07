// A worker needs a second isolate, which this runtime does not start, so the
// constructor refuses by name and carries the code a screen branches on. On
// node the same file starts a worker and exits 0, which is what makes "run with
// node" an alternative instead of a slogan.
import { Worker } from 'node:worker_threads';

const worker = new Worker(new URL('./worker-child.mjs', import.meta.url));
worker.on('online', () => {
  console.log('worker_threads: online');
  worker.terminate();
});
