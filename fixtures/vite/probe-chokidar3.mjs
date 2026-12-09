import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";
const APP = "D:/Aetox/Aetox/desktop/frontend";
const chokidar = createRequire(APP + "/package.json")("chokidar");
const log = [];
const wrap = (obj, name, label) => {
  const orig = obj[name];
  if (typeof orig !== "function") return;
  obj[name] = function (...args) {
    const cb = args[args.length - 1];
    log.push(">" + label);
    if (typeof cb === "function") {
      args[args.length - 1] = function (...res) { log.push("<" + label + (res[0] ? " ERR " + res[0].code : "")); return cb.apply(this, res); };
      try { return orig.apply(this, args); } catch (e) { log.push("!" + label + " " + e.message); throw e; }
    }
    if (orig.length >= 0 && name !== "watch") { /* promise form */ }
    const out = orig.apply(this, args);
    if (out && typeof out.then === "function") out.then(() => log.push("<" + label), (e) => log.push("<" + label + " ERR " + (e && e.code)));
    return out;
  };
};
for (const k of ["readdir", "stat", "lstat", "realpath", "open", "access", "watch"]) wrap(fs, k, "fs." + k);
for (const k of ["readdir", "stat", "lstat", "realpath", "open", "access"]) wrap(fs.promises, k, "fsp." + k);
const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch3");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(dir + "/a.txt", "x");
const w = chokidar.watch(dir, { ignoreInitial: false });
w.on("all", (ev, p) => log.push("EV " + ev + " " + path.basename(p)));
await new Promise((r) => setTimeout(r, 2500));
console.log(log.join(" "));
await w.close();
process.exit(0);
