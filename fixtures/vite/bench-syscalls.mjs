// How fast is the bottom of the stack? Vite's build makes tens of thousands of
// these calls, so a per-call cost that is "fine" in isolation is minutes in a
// build. Run on both runtimes and compare:
//   node fixtures/vite/bench-syscalls.mjs
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* fixtures\vite\bench-syscalls.mjs
import fs from "node:fs";
import path from "node:path";

const file = new URL("./bench-syscalls.mjs", import.meta.url);
const p = file.pathname.replace(/^\/([A-Za-z]:)/, "$1");

const bench = (name, n, fn) => {
  const t0 = process.hrtime.bigint();
  for (let i = 0; i < n; i++) fn(i);
  const ms = Number(process.hrtime.bigint() - t0) / 1e6;
  console.log(name.padEnd(22), n, "ops", ms.toFixed(1) + "ms", (ms / n * 1000).toFixed(2) + "us/op");
};

bench("statSync", 5000, () => fs.statSync(p));
bench("existsSync", 5000, () => fs.existsSync(p));
bench("readFileSync-4k", 2000, () => fs.readFileSync(p));
bench("path.resolve", 20000, (i) => path.resolve(p, "..", "x" + i));
bench("path.join", 20000, (i) => path.join(p, "..", "x" + i));
