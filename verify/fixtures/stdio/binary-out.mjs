// Every byte value, 4096 times: 1 MiB that is not valid UTF-8 anywhere, so a
// write that re-encodes it — or that turns it into a JSON string — is a
// different file, and its sha256 says so.
const buf = Buffer.alloc(256 * 4096);
for (let i = 0; i < 4096; i++) {
  for (let b = 0; b < 256; b++) buf[i * 256 + b] = b;
}
process.stdout.write(buf);
