// N1 (b): a job that eats memory. It grows past the 256 MB cap in 50 MB steps
// and holds what it took, so the sampler sees the crossing and the peak it
// reports is the memory the job actually had.
const MB = 1024 * 1024;
const blocks = [];
for (let i = 0; i < 8; i++) {
  blocks.push(Buffer.alloc(50 * MB, 1));
  console.log('allocated ' + (i + 1) * 50 + ' MB'); // Fill the pages: an untouched allocation is not resident.
}
setInterval(() => { blocks.fill(1, 0, 1); }, 1000); // Holds the memory until the host takes it away.
