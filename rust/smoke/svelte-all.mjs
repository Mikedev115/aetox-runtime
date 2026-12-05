// rt-core: compile every svelte fixture and print its js.code length.
// Same source under Node and under aetox-rt; the two outputs must match.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { compile } from 'svelte/compiler';

const dir = fileURLToPath(new URL('../../fixtures/svelte/', import.meta.url));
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
