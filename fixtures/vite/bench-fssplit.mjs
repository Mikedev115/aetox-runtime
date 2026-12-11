import fs from "node:fs";
import path from "node:path";
const root = "D:/Aetox/Aetox/desktop/frontend/src";
const files = [];
(function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else files.push(p); } })(root);
const many = files.concat(files, files, files);
const N = globalThis.__aetox;
function bench(label, fn) {
  fn(); // warm
  const t = Date.now();
  fn();
  console.log(label + ": " + (Date.now() - t) + " ms");
}
if (N) bench("N.stat raw       ", function () { for (const f of many) N.stat(f); });
bench("fs.statSync      ", function () { for (const f of many) fs.statSync(f); });
if (N) bench("N.exists raw     ", function () { for (const f of many) N.exists(f); });
bench("fs.existsSync    ", function () { for (const f of many) fs.existsSync(f); });
if (N) {
  const s = N.stat(many[0]);
  bench("JSON.parse only  ", function () { for (const f of many) JSON.parse(s); });
  const o = JSON.parse(s);
  bench("stat shape only  ", function () { for (const f of many) { const x = { size: o.size, mode: o.mode, mtimeMs: o.mtime, __t: o.type }; } });
}
bench("readFileSync     ", function () { for (const f of many) fs.readFileSync(f); });
bench("realpathSync     ", function () { for (const f of many) fs.realpathSync(f); });
