// F13 golden generator — RUN-01 §6.
//
// Compiles every NN-*.svelte in this folder with svelte@5.60.2's compiler and
// prints one line per fixture plus a final aggregate line:
//
//   01-markup.svelte "import ..."          <- basename, space, JSON.stringify(js.code)
//   ...
//   digest 145213                          <- total UTF-8 bytes of the 20 js.code strings
//
// Why this shape: no hashing. RUN-01 §5 lists crypto.randomUUID, getRandomValues
// and randomBytes — createHash is not in the surface, and a fixture does not get
// to grow the surface. It costs nothing: JSON.stringify escapes every newline
// and quote, so each compiled module stays on ONE physical line and the whole
// text is compared byte for byte, which is strictly stronger than comparing a
// hash of it. The digest line is only a cheap aggregate and a hand-edit tripwire;
// probe.py recomputes it from the 20 lines above before trusting the golden.
//
// Printing uses console.log (a §5 name), not process.stdout.write: §5's
// `process` entry is argv/env/exit/cwd/platform/versions only, so a spec-faithful
// runtime must reject process.stdout. For a single string argument the bytes on
// stdout are identical either way.
//
// Nothing else goes to stdout. _child.svelte is a child component, not a
// fixture, so it is excluded by the NN- prefix rule.
//
// Run against the golden tree:
//   cd .aetox-rt/node-svelte && ../../.tools/node/bin/node ../../fixtures/svelte/compile.mjs
// Run against the runtime, from the repo root:
//   bin/aetox-rt run --allow-fs=$PWD fixtures/svelte/compile.mjs
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { compile } from 'svelte/compiler';

const dir = fileURLToPath(new URL('.', import.meta.url));
const utf8 = new TextEncoder();

const names = readdirSync(dir)
  .filter((f) => /^\d{2}-.*\.svelte$/.test(f))
  .sort();

let total = 0;
for (const name of names) {
  const source = readFileSync(join(dir, name), 'utf8');
  const { js } = compile(source, {
    filename: name,
    generate: 'client',
    css: 'injected',
    dev: false,
  });
  total += utf8.encode(js.code).length;
  console.log(name + ' ' + JSON.stringify(js.code));
}
console.log('digest ' + total);
