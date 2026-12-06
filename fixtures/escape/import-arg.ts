const target = process.argv[1];
const m = await import(target);
console.log('IMPORTED', JSON.stringify(m.leaked ?? null));
