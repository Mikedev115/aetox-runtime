// readline/promises over process.stdin: `for await` yields the lines, and
// `question()` resolves with the next one. The promise interface is the
// callback interface behind a promise, so this is the same read as
// readline-lines.mjs with the other API on top.
import readlinePromises from 'node:readline/promises';

const rl = readlinePromises.createInterface({ input: process.stdin, terminal: false });
const seen = [];
for await (const line of rl) seen.push(line);
process.stdout.write('promises ' + seen.length + ': ' + seen.join('|') + '\n');
