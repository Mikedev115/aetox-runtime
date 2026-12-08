// The names `node:crypto` exports, sorted, one per line. Run through both
// `node` and `aetox-rt` so the two lists can be diffed without guesswork.
import * as crypto from 'node:crypto';

console.log(Object.keys(crypto).sort().join('\n'));
