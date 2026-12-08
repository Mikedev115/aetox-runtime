// esbuild on its own: no vite, no svelte, no build. The real build stalls with
// esbuild.exe as the one open child and `AETOX_BUILD_MINIFY=0` does not change
// it, so the question is whether the service answers at all from this runtime.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-run=* --allow-native=D:\Aetox\Aetox\desktop\frontend\node_modules --timeout=20s fixtures\vite\probe-esbuild.mjs
//
// Expect "service version 0.28.2", then the transformed code.
import { createRequire } from "node:module";

const APP = "D:/Aetox/Aetox/desktop/frontend";
const require = createRequire(import.meta.url);
const esbuild = require(APP + "/node_modules/esbuild");

console.log("esbuild version " + esbuild.version);
console.log("transform() returned " + typeof esbuild.transform);

const t0 = Date.now();
const out = await esbuild.transform("const x: number = 1;\nexport default x;", {
  loader: "ts",
  format: "esm",
});
console.log("answered after " + (Date.now() - t0) + " ms");
console.log(out.code.trim());
