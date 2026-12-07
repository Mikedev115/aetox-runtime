// The same surface through CommonJS: a package that has not been converted to
// ESM still says require('events'), and it must get the same objects.
const { EventEmitter } = require('node:events');
const { Readable } = require('stream');
const util = require('util');
const os = require('os');
const { AsyncLocalStorage } = require('async_hooks');
const { createRequire } = require('module');

const e = new EventEmitter();
let got = null;
e.once('x', (v) => {
  got = v;
});
e.emit('x', 42);
console.log('cjs events', got);
console.log('cjs util.format', util.format('%s-%d', 'a', 1));
console.log('cjs os.platform', os.platform());
console.log('cjs require of a builtin from require', typeof createRequire(__filename)('node:path').join);
const als = new AsyncLocalStorage();
console.log('cjs als', als.run('s', () => als.getStore()));
const r = new Readable({ read() {} });
r.push('a');
r.push(null);
r.on('data', (c) => console.log('cjs stream data', String(c)));
