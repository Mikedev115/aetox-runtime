const p = process;
console.log('api process: platform=' + p.platform);
console.log('api process: cwd-is-string=' + (typeof p.cwd() === 'string' && p.cwd().length > 0));
console.log('api process: argv-is-array=' + Array.isArray(p.argv));
console.log('api process: env-is-object=' + (typeof p.env === 'object' && Object.keys(p.env).length > 0));
console.log('api process: exit-is-function=' + (typeof p.exit === 'function'));
console.log('api process: versions-has-v8=' + (typeof p.versions === 'object' && typeof p.versions.v8 === 'string'));
