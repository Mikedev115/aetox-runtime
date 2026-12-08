// Eight workers, each doing its own SHA-256 chain. The results are printed in
// worker order, so the output does not depend on which thread finished first.
import { Worker } from 'node:worker_threads';

const N = 8;
const ROUNDS = 20000;
const results = new Array(N);
let done = 0;

for (let i = 0; i < N; i++) {
  const w = new Worker(new URL('./eight-worker.mjs', import.meta.url), {
    workerData: { i: i, rounds: ROUNDS },
  });
  w.on('message', (m) => {
    results[m.i] = m.hex;
    done += 1;
    if (done === N) {
      for (let k = 0; k < N; k++) console.log(k, results[k]);
    }
  });
}
