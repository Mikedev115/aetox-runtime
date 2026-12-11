// M6(a): a job whose output a replay must reproduce byte for byte. It prints
// the three things a re-run would otherwise change — argv, a v4 UUID from
// crypto.randomUUID, Math.random and the clock — because those are exactly what
// the audit record has to carry (RUN-01 §4 `deterministic`, A1 §1 `args`).
// The gate checks the UUID's *shape*, not its value; the value only has to be
// the same one the replay produces.
import crypto from 'node:crypto';

console.log('argv', JSON.stringify(process.argv.slice(2)));
console.log('uuid', crypto.randomUUID());
console.log('rand', Math.random());
console.log('time', Date.now());
