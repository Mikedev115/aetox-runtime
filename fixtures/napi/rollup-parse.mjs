// The real test of the host: rollup's own package, its own prebuilt Windows
// addon, its own parseAst. The same file runs under node 22, so the two ASTs
// are comparable line for line.
//
//   node fixtures/napi/rollup-parse.mjs out-node.json
//   aetox-rt run --allow-fs=... --allow-native=... fixtures/napi/rollup-parse.mjs out-aetox.json
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';

const require = createRequire(import.meta.url);
// The package itself, which loads the prebuilt addon through dist/native.js,
// then the entry that exposes the parser it wraps.
// `dist/rollup.js` is the package's `main`: the same file `require('rollup')`
// picks, named directly because this runtime resolves a bare specifier through
// package.json but an absolute directory path by index.js only.
const rollup = require('D:/Aetox/Aetox/desktop/frontend/node_modules/rollup/dist/rollup.js');
// The file, not the `rollup/parseAst` subpath: an absolute path skips the
// package's exports map, in node and here alike.
const { parseAst } = require('D:/Aetox/Aetox/desktop/frontend/node_modules/rollup/dist/parseAst.js');

const source = [
  "import def, { named as alias } from './dep.js';",
  'export const a = 1 + 2 * 3;',
  'export function f(p, ...rest) {',
  '  for (const x of rest) { if (x) continue; else break; }',
  '  return p ? { a, b: [1, 2, 3] } : null;',
  '}',
  'class C extends Object { #p = 1; static s = 2; get v() { return this.#p; } }',
  'export default class D { async *gen() { yield await Promise.resolve(1); } }',
  'export const t = `a${a}b`;',
  'export const r = /x+/gu;',
].join('\n');

const ast = parseAst(source);
const out = process.argv[2];
const json = JSON.stringify(ast, null, 2);
if (out) writeFileSync(out, json);
console.log(
  `rollup ${rollup.VERSION} parseAst body=${ast.body.length} bytes=${json.length} start=${ast.start} end=${ast.end}`,
);
