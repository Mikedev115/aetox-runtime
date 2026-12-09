import fs from "node:fs";
const d = "D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch2";
const t = (label, p) => Promise.race([p.then(v => label + " ok " + (v && v.length), e => label + " ERR " + e.message), new Promise(r => setTimeout(() => r(label + " NEVER SETTLED"), 1200))]);
console.log(await t("promises.readdir(no opts)", fs.promises.readdir(d)));
console.log(await t("promises.readdir(opts)", fs.promises.readdir(d, { withFileTypes: true })));
await new Promise((res) => {
  fs.readdir(d, (err, names) => { console.log("cb(no opts):", err && err.message, names && names.length); res(); });
  setTimeout(res, 1200);
});
