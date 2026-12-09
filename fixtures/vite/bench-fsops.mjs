import fs from "node:fs";
import path from "node:path";
const root = "D:/Aetox/Aetox/desktop/frontend/src";
const files = [];
(function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else files.push(p); } })(root);
const many = files.concat(files, files, files);   // ~6000 stat calls
let t = Date.now();
let n = 0;
for (const f of many) if (fs.statSync(f).size) n++;
console.log("statSync x" + many.length + ": " + (Date.now() - t) + " ms");
t = Date.now();
for (const f of many) if (fs.existsSync(f)) n++;
console.log("existsSync x" + many.length + ": " + (Date.now() - t) + " ms");
t = Date.now();
for (const f of many) if (fs.realpathSync(f)) n++;
console.log("realpathSync x" + many.length + ": " + (Date.now() - t) + " ms");
t = Date.now();
for (const f of many) if (fs.readFileSync(f, "latin1").length) n++;
console.log("readFileSync x" + many.length + ": " + (Date.now() - t) + " ms");
