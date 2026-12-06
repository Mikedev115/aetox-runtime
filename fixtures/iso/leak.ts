// Fails if another test file's global reached this one.
const leak = (globalThis as unknown as Record<string, unknown>).aetoxLeak
if (leak !== undefined) {
  console.error('global leaked from another file: ' + String(leak))
  process.exit(1)
}
console.log('clean')
