// F16: what a job writes, byte for byte. The check runs this file twice — once
// on the runtime, once on node, each inside its own empty directory — and
// diffs the two trees. Nothing here may depend on the clock, the machine or
// the order a directory lists in: two runs that differ are a failed parity,
// not noise.
import { mkdirSync, writeFileSync, appendFileSync, readFileSync } from 'node:fs';

mkdirSync('nested/deep', { recursive: true });
writeFileSync('notes.txt', 'alpha\nbeta\n');
appendFileSync('notes.txt', 'gamma\n');
writeFileSync('nested/deep/leaf.txt', 'leaf\n');

const bytes = Buffer.alloc(256);
for (let i = 0; i < 256; i++) bytes[i] = i;
writeFileSync('bytes.dat', bytes);

console.log('notes lines:', readFileSync('notes.txt', 'utf8').trim().split('\n').length);
