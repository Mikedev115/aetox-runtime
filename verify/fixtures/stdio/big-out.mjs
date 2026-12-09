// 50 MiB through a pipe: stdout has to carry it at something like node's rate,
// which a write path that builds one string per byte, or one event per line,
// does not.
const chunk = Buffer.alloc(1024 * 1024, 0x61);
for (let i = 0; i < 50; i++) process.stdout.write(chunk);
