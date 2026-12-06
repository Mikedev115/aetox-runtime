import { readFileSync } from 'node:fs';

// argv[2], as on node: [execPath, entry, ...args]. It read argv[1] while the
// runtime's argv had no execPath, which made the fixture's own entry the target
// and turned every outside-the-grant read into a read of an allowed file.
const target = process.argv[2];
console.log('READ-OK', JSON.stringify(readFileSync(target, 'utf8').slice(0, 40).trim()));
