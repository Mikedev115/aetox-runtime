// Does esbuild answer many requests at once? The build stalls with ~211 `.ts`
// modules waiting on `vite:esbuild`, so this sends the app's own `.ts` files
// through `esbuild.transform` the way vite does and prints how far it gets.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=120s \
//     fixtures\vite\probe-esbuild-bulk.mjs [count]
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const root = "D:/Aetox/Aetox/desktop/frontend";
const want = Number(process.argv[2] || 0);
const esbuild = createRequire(root + "/package.json")("esbuild");

// The app's own sources, in a stable order so two runs compare.
const files = [];
(function walk(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name === "node_modules" || e.name.startsWith(".")) continue;
      walk(p);
    } else if (e.name.endsWith(".ts") && !e.name.endsWith(".d.ts")) {
      files.push(p);
    }
  }
})(root + "/src");
files.sort();
const take = want > 0 ? files.slice(0, want) : files;
console.log("transforming " + take.length + " files of " + files.length);

const t0 = Date.now();
let ok = 0;
let failed = 0;
const timer = setInterval(() => {
  console.log("  " + (Date.now() - t0) + " ms: " + ok + " ok, " + failed + " failed");
}, 5000);

// Sequential first, then the whole list at once: vite keeps about twenty in
// flight, and a request that never answers shows up as a count that stops.
const results = [];
let i = 0;
for (const f of take) {
  const code = fs.readFileSync(f, "utf8");
  const t = Date.now();
  console.log("[" + i + "] " + code.length + " B " + f);
  i++;
  try {
    const r = await esbuild.transform(code, {
      loader: "ts",
      sourcemap: true,
      sourcefile: f,
      target: "es2020",
    });
    ok++;
    results.push(r.code.length);
    const ms = Date.now() - t;
    if (ms > 200) console.log("  slow: " + ms + " ms, out " + r.code.length + " B");
  } catch (e) {
    failed++;
    console.log("  FAILED " + f + ": " + String(e && e.message).split("\n")[0]);
  }
}
clearInterval(timer);
console.log(
  "sequential done: " + ok + " ok, " + failed + " failed in " + (Date.now() - t0) + " ms"
);

const t1 = Date.now();
const all = await Promise.all(
  take.map((f) =>
    esbuild.transform(fs.readFileSync(f, "utf8"), {
      loader: "ts",
      sourcemap: true,
      sourcefile: f,
      target: "es2020",
    })
  )
);
console.log("parallel done: " + all.length + " in " + (Date.now() - t1) + " ms");
esbuild.stop();
process.exit(0);
