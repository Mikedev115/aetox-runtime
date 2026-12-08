// One of the eight: a hash chain long enough to take real time, then the
// digest prefix. Closing the port is what lets this worker's loop end.
import { parentPort, workerData } from 'node:worker_threads';
import { createHash } from 'node:crypto';

let h = 'seed-' + workerData.i;
for (let r = 0; r < workerData.rounds; r++) {
  h = createHash('sha256').update(h).digest('hex');
}
parentPort.postMessage({ i: workerData.i, hex: h.slice(0, 16) });
parentPort.close();
