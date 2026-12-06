// The CommonJS spelling of the same miss: require('node:worker_threads') must
// give the name and the alternative, not "Cannot find module".
const { Worker } = require('node:worker_threads');

console.log('worker_threads:', typeof Worker);
