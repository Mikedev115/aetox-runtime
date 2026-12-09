import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";
const APP = "D:/Aetox/Aetox/desktop/frontend";
const req = createRequire(APP + "/package.json");
const chokidar = req("chokidar");
const rd = req(APP + "/node_modules/readdirp");
const P = Object.getPrototypeOf(Object.getPrototypeOf(rd.readdirp("D:/Aetox/aetox-runtime/fixtures/vite/.wtest")));
console.log("proto has _read:", typeof P._read, "own keys:", Object.getOwnPropertyNames(P).slice(0, 12).join(","));
const orig = P._read;
P._read = function (n) {
  console.log("_read(" + n + ") reading=" + this.reading + " parents=" + this.parents.length);
  const p = orig.call(this, n);
  if (p && p.then) p.then(() => console.log("_read resolved"), (e) => console.log("_read THREW " + (e && e.message)));
  return p;
};
const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch6");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(dir + "/a.txt", "x");
const w = chokidar.watch(dir, { ignoreInitial: false });
w.on("all", (ev, p) => console.log("EV " + ev + " " + path.basename(p)));
w.on("ready", () => console.log("READY"));
await new Promise((r) => setTimeout(r, 2500));
await w.close();
process.exit(0);

