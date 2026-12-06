// AETOX-RT-CORE §2.4: a module this runtime does not implement must name
// itself in the error and offer Node. This file exits 0 on node, which is what
// makes that offer real rather than a slogan.
import { Worker } from 'node:worker_threads';

console.log('worker_threads:', typeof Worker);
