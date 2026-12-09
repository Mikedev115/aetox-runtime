import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";
const APP = "D:/Aetox/Aetox/desktop/frontend";
const req = createRequire(APP + "/package.json");
const chokidar = req("chokidar");
const H = req(APP + "/node_modules/chokidar/handler.js");
const proto = H.NodeFsHandler.prototype;
for (const name of ["_handleDir", "_readdir", "_handleFile"]) {
  const orig = proto[name];
  if (typeof orig !== "function") { console.log("no " + name); continue; }
  proto[name] = async function (...a) {
    try {
      const r = await orig.apply(this, a);
      console.log(name + " ok " + (Array.isArray(r) ? "[" + r.length + "]" : typeof r));
      return r;
    } catch (e) {
      console.log(name + " THREW: " + String((e && e.stack) || e).split("\n").slice(0, 5).join(" | "));
      return undefined;
    }
  };
}
const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch4");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(dir + "/a.txt", "x");
const w = chokidar.watch(dir, { ignoreInitial: false });
w.on("error", (e) => console.log("WATCHER ERROR: " + ((e && e.message) || e)));
w.on("ready", () => console.log("READY"));
w.on("all", (ev, p) => console.log("EV " + ev + " " + path.basename(p)));
await new Promise((r) => setTimeout(r, 2500));
await w.close();
process.exit(0);
