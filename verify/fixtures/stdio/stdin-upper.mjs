process.stdin.setEncoding('utf8');
let d = '';
process.stdin.on('data', (c) => (d += c));
process.stdin.on('end', () => {
  process.stdout.write(d.toUpperCase());
});
