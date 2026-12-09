// 256 KiB of every byte value, written as bytes: 0..255 repeated 4096 times.
// The point is that nothing on the way to fd 1 may decode, re-encode or split
// them — a JSON event line cannot carry them, and a string round-trip through
// JS would turn each 0x80..0xFF into two bytes.
const chunk = Buffer.alloc(256 * 4096);
for (let i = 0; i < chunk.length; i++) chunk[i] = i & 0xff;
process.stdout.write(chunk);
