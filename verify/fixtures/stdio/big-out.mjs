// 50 MB through a pipe, in 64 KiB writes: the wall-clock case for raw stdout.
// Node writes each of these to fd 1 as it is given it (synchronously on
// Windows, for a pipe as much as for a file), so the time is the write calls
// plus the reader on the other end — which is what the comparison measures.
const line = Buffer.alloc(64 * 1024, 0x61); // 'a'
line[line.length - 1] = 0x0a;
for (let i = 0; i < 800; i++) process.stdout.write(line);
