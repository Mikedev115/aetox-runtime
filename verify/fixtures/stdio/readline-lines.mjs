// readline over process.stdin: 'line' events, and the interface's async
// iterator is the promises module's (readline-promises.mjs). One stream, one
// reader: this file reads it through the callback interface only.
import readline from 'node:readline';

const rl = readline.createInterface({ input: process.stdin, terminal: false });
const seen = [];
rl.on('line', (line) => seen.push(line));
await new Promise((resolve) => rl.on('close', resolve));
process.stdout.write('callback ' + seen.length + ': ' + seen.join('|') + '\n');
