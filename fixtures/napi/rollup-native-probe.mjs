// Which of the addon's exports answer, and with what type — the probe used to
// find the call a bundling run trips over, and kept because it is the shortest
// way to see the native surface at all.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
// The .node itself: the package's `main` *is* the addon, so there is no
// index.js to name.
const native = require('D:/Aetox/Aetox/desktop/frontend/node_modules/@rollup/rollup-win32-x64-msvc/rollup.win32-x64-msvc.node');

for (const name of Object.keys(native).sort()) {
  const fn = native[name];
  console.log('export', name, typeof fn);
}

const probe = (name, args) => {
  try {
    const r = native[name](...args);
    const shown = typeof r === 'string' ? JSON.stringify(r.slice(0, 60)) : typeof r;
    console.log(`call ${name}(${args.map((a) => (typeof a === 'string' ? JSON.stringify(a.slice(0, 20)) : typeof a)).join(', ')}) -> ${shown}`);
  } catch (e) {
    console.log(`call ${name} -> THREW ${String(e && e.message).split('\n')[0]}`);
  }
};

probe('parse', ['const a = 1;', false, false]);
try {
  const r = await native.parseAsync('const a = 1;', false, false);
  console.log('call parseAsync(3 args) ->', typeof r, r && r.constructor && r.constructor.name, r.length);
} catch (e) {
  console.log('call parseAsync(3 args) -> THREW', String(e && e.message).split('\n')[0]);
}
for (const [label, extra] of [
  ['undefined', undefined],
  ['null', null],
  ['signal-like', { aborted: false, addEventListener() {}, removeEventListener() {} }],
]) {
  try {
    const r = await native.parseAsync('const a = 1;', false, false, extra);
    console.log(`call parseAsync(4 args: ${label}) ->`, typeof r, r && r.constructor && r.constructor.name, r.length);
  } catch (e) {
    console.log(`call parseAsync(4 args: ${label}) -> THREW`, String(e && e.message).split('\n')[0]);
  }
}
probe('xxhashBase64Url', [Buffer.from('hello')]);
probe('xxhashBase36', [Buffer.from('hello')]);
probe('xxhashBase16', [Buffer.from('hello')]);
probe('xxhashBase64Url', ['hello']);
