// F18 step 1 — preprocess every harness component ONCE, on node, so both
// runtimes then compile the same bytes (harness-svelte-compile.mjs).
//
// The preprocessing is the harness's own: svelte-preprocess with no options,
// exactly what svelte.config.js hands vite, run with the frontend as cwd so
// the project's tsconfig is the one it reads. It is node-only on purpose:
// svelte-preprocess loads the TypeScript compiler, which is far outside this
// runtime's surface, and a driver that needed it could not run on aetox-rt.
//
//   node harness-svelte-pre.mjs <src-dir> <out-dir>
//
// The relative path is kept, so the compile step prints the same key for every
// file as it would from the source tree; `<out-dir>` is created as needed.
import { mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { preprocess } from 'svelte/compiler';
import sveltePreprocess from 'svelte-preprocess';

const src = process.argv[2];
const out = process.argv[3];
if (!src || !out) {
  console.log('usage: harness-svelte-pre.mjs <src-dir> <out-dir>');
  process.exit(2);
}

const names = [];
function walk(dir, prefix) {
  for (const name of readdirSync(dir).sort()) {
    const full = dir + '/' + name;
    const rel = prefix ? prefix + '/' + name : name;
    if (statSync(full).isDirectory()) walk(full, rel);
    else if (name.endsWith('.svelte')) names.push(rel);
  }
}
walk(src, '');
names.sort();

for (const rel of names) {
  const done = await preprocess(readFileSync(src + '/' + rel, 'utf8'), sveltePreprocess(), {
    filename: src + '/' + rel,
  });
  const slash = rel.lastIndexOf('/');
  if (slash > 0) mkdirSync(out + '/' + rel.slice(0, slash), { recursive: true });
  writeFileSync(out + '/' + rel, done.code);
}
console.log('preprocessed ' + names.length);
