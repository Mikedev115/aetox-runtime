// The CommonJS spelling of the same refusal: require() finds the module and the
// constructor names what is missing.
const { Worker } = require('node:worker_threads');

const worker = new Worker('./fixtures/namedapi/worker-child.cjs');
worker.on('online', () => {
  console.log('worker_threads: online');
  worker.terminate();
});
