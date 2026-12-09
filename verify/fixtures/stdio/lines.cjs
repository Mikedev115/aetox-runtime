// readline over a pipe: every line, in order, joined with `|` on one line.
const readline = require('node:readline');
const rl = readline.createInterface({ input: process.stdin });
const lines = [];
rl.on('line', (l) => lines.push(l));
rl.on('close', () => {
  process.stdout.write(lines.join('|') + '\n');
});
