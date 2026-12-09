import fs from "node:fs";
const d = "D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch2";
const p = fs.promises;
for (const name of ["realpath", "stat", "lstat", "open", "readdir", "access"]) {
  console.log(name + ": " + typeof p[name]);
}
const guarded = async (label, fn) => {
  try { const v = await fn(); console.log(label + " ok " + (v && v.constructor && v.constructor.name)); }
  catch (e) { console.log(label + " THREW " + e.constructor.name + ": " + e.message + " code=" + e.code); }
};
await guarded("realpath", () => p.realpath(d));
await guarded("open", async () => { const fh = await p.open(d + "/a.txt", "r"); await fh.close(); return fh; });
await guarded("stat-bigint", () => p.stat(d, { bigint: true }));
