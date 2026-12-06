// argv[2], as on node: [execPath, entry, ...args] (see read-arg.ts).
const target = process.argv[2];
const m = await import(target);
console.log('IMPORTED', JSON.stringify(m.leaked ?? null));
