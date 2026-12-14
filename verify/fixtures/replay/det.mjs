// Every line this file prints is fixed by the deterministic record: the clock,
// the seeded PRNG behind Math.random, crypto.randomBytes and randomUUID, and
// the grants (the read outside them is denied by name, not by timing).
import crypto from 'node:crypto';
import fs from 'node:fs';

console.log('rand', Math.random());
console.log('bytes', crypto.randomBytes(8).toString('hex'));
console.log('uuid', crypto.randomUUID());
console.log('now', Date.now());
try {
  fs.readFileSync('/etc/hostname', 'utf8');
  console.log('fs allowed');
} catch (e) {
  console.log('fs', String(e.message).split(' (')[0]);
}
console.log('argv', process.argv.slice(2).join(','));
