import fs from "node:fs";
import path from "node:path";
const root = "D:/Aetox/Aetox/desktop/frontend/src";
const files = [];
(function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else files.push(p); } })(root);
let bad = 0;
for (const f of files) {
  try { fs.readFileSync(f, "utf8"); }
  catch (e) {
    bad++;
    if (bad <= 5) {
      console.log("THREW " + f + " : " + e.message);
      const b = fs.readFileSync(f);
      console.log("  bytes " + b.length + " first " + Array.prototype.slice.call(b, 0, 8).join(","));
    }
  }
}
console.log("bad files: " + bad + " of " + files.length);
