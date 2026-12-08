// The worker side of basic.mjs. Its stdout is the parent job's output.
// Closing the port after the reply is what lets the worker's own loop end:
// an open `parentPort` with a 'message' listener is an open handle.
import { parentPort, isMainThread, threadId } from 'node:worker_threads';

parentPort.on('message', (msg) => {
  const kind = msg.bytes.constructor.name;
  console.log('got', kind, msg.bytes.length, isMainThread, threadId > 0);
  parentPort.postMessage({ square: msg.n * msg.n, kind });
  parentPort.close();
});
