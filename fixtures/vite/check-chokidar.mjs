// chokidar is how a Vite dev server learns that a file changed; chokidar is
// built on `fs.watch`, so this is the end of that chain and the thing that has
// to be true before HMR can push anything.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\vite\check-chokidar.mjs
//
// The directory is written to, not just watched: a watcher that reports the
// events it was told about proves nothing.
import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";

const APP = "D:/Aetox/Aetox/desktop/frontend";
const require = createRequire(import.meta.url);
const chokidar = require(APP + "/node_modules/chokidar");

const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/chokidar");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failed = 0;
const check = (what, cond, detail) => {
  console.log((cond ? "ok   " : "FAIL ") + what + (detail ? "  " + detail : ""));
  if (!cond) failed++;
};

fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });

const seen = [];
const watcher = chokidar.watch(dir, { ignoreInitial: true, depth: 1 });
watcher.on("all", (ev, file) => seen.push(ev + ":" + path.basename(file)));

await new Promise((resolve) => watcher.on("ready", resolve));
console.log("watcher ready on " + dir);

const file = path.join(dir, "made.txt");
fs.writeFileSync(file, "one");
await sleep(400);
fs.writeFileSync(file, "two");
await sleep(400);
fs.writeFileSync(path.join(dir, "other.txt"), "x");
await sleep(400);
fs.unlinkSync(file);
await sleep(600);

check("add reported", seen.some((e) => e.startsWith("add:")), seen.join(" "));
check("change reported", seen.some((e) => e.startsWith("change:")), seen.join(" "));
check("unlink reported", seen.some((e) => e.startsWith("unlink:")), seen.join(" "));

await watcher.close();
fs.rmSync(dir, { recursive: true, force: true });
console.log(failed ? "chokidar: " + failed + " FAILED" : "chokidar: all checks passed");
process.exit(failed ? 1 : 0);
