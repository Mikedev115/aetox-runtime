// `for await (const chunk of process.stdin)`: the Readable's async iterator,
// with setEncoding so the chunks arrive as text.
const chunks = [];
process.stdin.setEncoding('utf8');
for await (const chunk of process.stdin) chunks.push(chunk);
process.stdout.write('for-await ' + chunks.length + ': ' + chunks.join('').trim() + '\n');
