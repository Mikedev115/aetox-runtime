// Where does the chokidar chain stop? The check next door reports nothing at
// all under this runtime, and a job that ends `ok` with no output says the
// script did not reach its first print. Each line here is a stage, and the
// timer at the end is what keeps the job alive long enough to see the last one.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\vite\probe-chokidar.mjs
import { createRequire } from "node:module";
import fs from "node:fs";

console.log("1 script started");
const require = createRequire(import.meta.url);
const chokidar = require("D:/Aetox/Aetox/desktop/frontend/node_modules/chokidar");
console.log("2 chokidar loaded: " + typeof chokidar.watch);

const dir = "D:/Aetox/aetox-runtime/fixtures/vite/.wtest/probe";
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });

const watcher = chokidar.watch(dir, { ignoreInitial: true, depth: 1 });
console.log("3 watcher created");
watcher.on("ready", () => console.log("4 ready"));
watcher.on("error", (e) => console.log("error " + ((e && e.message) || e)));
watcher.on("all", (ev, p) => console.log("event " + ev + " " + p));

setTimeout(() => {
  fs.writeFileSync(dir + "/a.txt", "x");
  console.log("5 wrote a file");
}, 1200);

setTimeout(async () => {
  console.log("6 done waiting");
  await watcher.close();
  fs.rmSync(dir, { recursive: true, force: true });
  process.exit(0);
}, 3000);
