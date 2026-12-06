const p = process;
console.log('api process: platform=' + p.platform);
console.log('api process: cwd-is-string=' + (typeof p.cwd() === 'string' && p.cwd().length > 0));
console.log('api process: argv-is-array=' + Array.isArray(p.argv));
// The shape, not the machine: node is [execPath, entry, ...args], so a script
// reads its own arguments from slice(2). Lengths and suffixes are the same on
// every machine; the paths themselves are not, and printing one would break
// the parity rule F12 relies on.
console.log('api process: argv-len=' + p.argv.length);
console.log('api process: argv[1]-is-file=' + String(p.argv[1]).endsWith('.ts'));
console.log('api process: argv[0]-nonempty=' + (String(p.argv[0]).length > 0));
console.log('api process: env-is-object=' + (typeof p.env === 'object' && Object.keys(p.env).length > 0));
console.log('api process: exit-is-function=' + (typeof p.exit === 'function'));
console.log('api process: versions-has-v8=' + (typeof p.versions === 'object' && typeof p.versions.v8 === 'string'));
