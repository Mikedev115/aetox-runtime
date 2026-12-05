// F7: allocate 16 MB chunks with a short busy wait between them until ~1.2 GB.
// The runtime's RSS cap (256 MB) must kill this job, alone, with reason "rss".
const CHUNK: number = 16 * 1024 * 1024;
const chunks: Uint8Array[] = [];
let totalMB = 0;
while (totalMB < 1200) {
  const c = new Uint8Array(CHUNK);
  // Touch every page of the chunk: a fresh Uint8Array is zero-filled on demand,
  // so writing two bytes commits two pages and the job's RSS never climbs. The
  // cap has to be tested against memory the job really holds, so fill it.
  c.fill(1);
  chunks.push(c);
  totalMB += 16;
  const until = Date.now() + 20;
  while (Date.now() < until) {
    /* busy wait: keeps the allocator paced so the watchdog can see the growth */
  }
}
console.log('budget hog: reached ' + totalMB + ' MB');
