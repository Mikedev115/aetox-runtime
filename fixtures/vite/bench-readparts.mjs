import fs from "node:fs";
import path from "node:path";
const root = "D:/Aetox/Aetox/desktop/frontend/src";
const files = [];
(function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else files.push(p); } })(root);
const N = globalThis.__aetox;
if (N) {
  let t = Date.now();
  for (const f of files) N.readFile(f);
  console.log("native readFile only: " + (Date.now() - t) + " ms (" + files.length + " files)");
}
let t = Date.now();
for (const f of files) fs.readFileSync(f);
console.log("fs.readFileSync: " + (Date.now() - t) + " ms");
const P = Object.create(Uint8Array.prototype);
t = Date.now();
for (let i = 0; i < files.length; i++) { const u = new Uint8Array(12000); Object.setPrototypeOf(u, P); }
console.log("setPrototypeOf x" + files.length + ": " + (Date.now() - t) + " ms");
t = Date.now();
for (let i = 0; i < files.length; i++) { new Uint8Array(12000); }
console.log("new Uint8Array only: " + (Date.now() - t) + " ms");
