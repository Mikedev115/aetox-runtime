// Does the Svelte compiler itself spin on this component? If it does, the build
// stall is a JS-level loop in the compiler under this runtime; if it returns,
// the stall is somewhere later in the pipeline.
import fs from "node:fs";

const file = process.argv[2] ?? "D:/Aetox/Aetox/desktop/frontend/src/lib/Capability.svelte";
const t0 = Date.now();
console.log("read " + file);
const code = fs.readFileSync(file, "utf8");
console.log("chars " + code.length);

const svelte = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/svelte/src/compiler/index.js");
console.log("compiler loaded " + (Date.now() - t0) + "ms");

const warnings = [];
const out = svelte.compile(code, {
  filename: file,
  generate: "client",
  dev: false,
  warningFilter: (w) => {
    warnings.push(w.code);
    return false;
  },
});
console.log("compiled in " + (Date.now() - t0) + "ms, js " + out.js.code.length + " chars, warnings " + warnings.length);
process.exit(0);
