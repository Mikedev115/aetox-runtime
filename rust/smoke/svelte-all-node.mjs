// Node side of the same 20-fixture run: the golden tree's own compiler,
// imported by absolute path so Node resolves it from that tree.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { compile } from '/mnt/d/Aetox/aetox-runtime/.aetox-rt/node-svelte/node_modules/svelte/src/compiler/index.js';

const dir = '/mnt/d/Aetox/aetox-runtime/fixtures/svelte/';
const names = readdirSync(dir)
  .filter((f) => /^\d{2}-.*\.svelte$/.test(f))
  .sort();

for (const name of names) {
  const { js } = compile(readFileSync(join(dir, name), 'utf8'), {
    filename: name,
    generate: 'client',
    css: 'injected',
    dev: false,
  });
  console.log(name + ' ' + js.code.length);
}
