import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";
const APP = "D:/Aetox/Aetox/desktop/frontend";
const req = createRequire(APP + "/package.json");
const chokidar = req("chokidar");
const log = [];
const wrapP = (name) => {
  const orig = fs.promises[name];
  if (typeof orig !== "function") return;
  fs.promises[name] = function (...a) {
    log.push(">" + name + "(" + String(a[0]).slice(-28) + ")");
    const out = orig.apply(this, a);
    if (out && out.then) out.then(() => log.push("<" + name), (e) => log.push("!" + name + " " + (e && e.code)));
    return out;
  };
};
for (const n of ["readdir", "stat", "lstat", "realpath", "open", "access", "readlink", "mkdtemp", "rm"]) wrapP(n);
const H = req(APP + "/node_modules/chokidar/handler.js");
const proto = H.NodeFsHandler.prototype;
const orig = proto._handleDir;
proto._handleDir = async function (...a) {
  log.push("[_handleDir in " + path.basename(String(a[0])) + "]");
  const r = await orig.apply(this, a);
  log.push("[_handleDir out]");
  return r;
};
const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch5");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(dir + "/a.txt", "x");
const w = chokidar.watch(dir, { ignoreInitial: false });
w.on("all", (ev, p) => log.push("EV " + ev + " " + path.basename(p)));
await new Promise((r) => setTimeout(r, 2000));
console.log(log.join(" "));
await w.close();
process.exit(0);
