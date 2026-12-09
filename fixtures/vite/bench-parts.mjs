// The two primitives the output phase is made of, timed on their own so the
// build's last nine seconds can be attributed: gzip at the level vite reports
// chunk sizes with, and an esbuild transform of the size the big chunks have.
// Run under both runtimes; the ratio per part is the number to fix.
//
//   node fixtures/vite/bench-parts.mjs
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=300s \
//     fixtures\vite\bench-parts.mjs
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { createRequire } from "node:module";

const root = "D:/Aetox/Aetox/desktop/frontend";
const esbuild = createRequire(root + "/package.json")("esbuild");

// The build's own output, as the pipe sees it: about 18 MB of JavaScript in
// chunks that range from a few kB to nearly 4 MB.
const dir = "D:/Aetox/aetox-runtime/fixtures/vite/dist-node/assets";
const js = fs
  .readdirSync(dir)
  .filter((f) => f.endsWith(".js"))
  .map((f) => fs.readFileSync(path.join(dir, f)));
const total = js.reduce((n, b) => n + b.length, 0);
console.log("input: " + js.length + " chunks, " + Math.round(total / 1024) + " kB");

let t = Date.now();
let bytes = 0;
for (const b of js) bytes += zlib.gzipSync(b, { level: 9 }).length;
const gzipMs = Date.now() - t;
console.log("gzip level 9: " + gzipMs + " ms, " + bytes + " B out");

// One transform per chunk, the way `renderChunk` does it, with the source map
// off because the app does not ask for one.
t = Date.now();
const big = js.slice().sort((a, b) => b.length - a.length).slice(0, 40);
const swapped = [];
for (const b of big) {
  // `esnext`, because vite's own target comes from the app's config and the
  // entry it left has a top-level await in it.
  const r = await esbuild.transform(b.toString("utf8"), {
    loader: "js",
    minify: true,
    target: "esnext",
  });
  swapped.push(r.code.length);
}
const esbMs = Date.now() - t;
console.log(
  "esbuild minify: " + esbMs + " ms over " + big.length + " chunks, " +
    Math.round(big.reduce((n, b) => n + b.length, 0) / 1024) + " kB in"
);
// The read the module graph is built from: every source file the app has, as
// text, the way rollup's `load` asks for it.
const files = [];
(function walk(d) {
  for (const e of fs.readdirSync(d, { withFileTypes: true })) {
    const p = path.join(d, e.name);
    if (e.isDirectory()) {
      if (e.name === "node_modules" || e.name.startsWith(".")) continue;
      walk(p);
    } else files.push(p);
  }
})(root + "/src");
t = Date.now();
let chars = 0;
for (const f of files) chars += fs.readFileSync(f, "utf8").length;
console.log(
  "readFileSync: " + (Date.now() - t) + " ms over " + files.length + " files, " +
    Math.round(chars / 1024) + " kB"
);

esbuild.stop();
process.exit(0);
