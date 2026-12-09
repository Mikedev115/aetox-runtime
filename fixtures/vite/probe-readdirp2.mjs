import { createRequire } from "node:module";
import fs from "node:fs";
import path from "node:path";
const APP = "D:/Aetox/Aetox/desktop/frontend";
const req = createRequire(APP + "/package.json");
const rd = req(APP + "/node_modules/readdirp");
const dir = path.resolve("D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch7");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(dir + "/a.txt", "x");
fs.mkdirSync(dir + "/sub");
const s = rd.readdirp(dir, { highWaterMark: 16 });
const own = s._read;
s._read = function (n) {
  console.log("own _read(" + n + ") hwm=" + this._readableState.highWaterMark);
  return own.call(this, n);
};
s.on("data", (e) => console.log("data " + e.path));
s.on("end", () => console.log("end"));
s.on("error", (e) => console.log("error " + (e && e.message)));
await new Promise((r) => setTimeout(r, 1500));
console.log("done waiting, destroyed=" + s.destroyed + " reading=" + s.reading + " parents=" + s.parents.length);
process.exit(0);

