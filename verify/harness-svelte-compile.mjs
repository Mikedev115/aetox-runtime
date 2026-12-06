// F18 — every .svelte component of the harness frontend, compiled once per
// runtime and printed one line at a time, so two runtimes are compared by
// bytes: "<path> <JSON.stringify(js.code)>" per component, then
// "digest <total UTF-8 bytes of those lines>" — which `wc -c` can recompute
// from the lines themselves, so the aggregate cannot drift from them.
//
// The same file runs on node and on aetox-rt, so it uses only the surface both
// have: node:fs (readdirSync, statSync, readFileSync), process.argv/exit,
// console.log and TextEncoder. No crypto — the runtime has randomUUID,
// getRandomValues and randomBytes only, and a fixture does not get to grow the
// surface (the per-file hashes are the shell's, not this file's). No
// process.stdout: §5's process entry is argv/env/exit/cwd/platform/versions.
//
// <root> is a tree already preprocessed once by node (harness-svelte-pre.mjs):
// TypeScript in <script lang="ts"> never reaches svelte's parser, and the
// stripper is not what this line is about. Our build strips with esbuild, whose
// output is not byte-identical to the TypeScript compiler's; feeding both
// runtimes the same stripped bytes is what makes "node and aetox-rt compiled
// this component to the same module" a statement about the compiler.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { compile } from 'svelte/compiler';

const root = process.argv[2];
if (!root) {
  console.log('usage: harness-svelte-compile.mjs <preprocessed-root>');
  process.exit(2);
}

const files = [];
function walk(dir, prefix) {
  for (const name of readdirSync(dir).sort()) {
    const full = dir + '/' + name;
    const rel = prefix ? prefix + '/' + name : name;
    if (statSync(full).isDirectory()) walk(full, rel);
    else if (name.endsWith('.svelte')) files.push(rel);
  }
}
walk(root, '');
files.sort();

const utf8 = new TextEncoder();
let total = 0;
for (const rel of files) {
  const source = readFileSync(root + '/' + rel, 'utf8');
  const { js } = compile(source, {
    filename: rel,
    generate: 'client',
    css: 'injected',
    dev: false,
  });
  const line = rel + ' ' + JSON.stringify(js.code);
  total += utf8.encode(line).length + 1; // + the newline console.log adds
  console.log(line);
}
console.log('digest ' + total);
