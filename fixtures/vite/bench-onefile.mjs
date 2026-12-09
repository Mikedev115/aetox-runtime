import fs from "node:fs";
const f = "D:/Aetox/Aetox/desktop/frontend/src/main.ts";
const N = 6000;
function bench(label, fn) { fn(); const t = Date.now(); fn(); console.log(label + ": " + (Date.now() - t) + " ms"); }
console.log("size " + fs.statSync(f).size);
bench("statSync x" + N + "     ", function () { for (let i = 0; i < N; i++) fs.statSync(f); });
bench("existsSync x" + N + "   ", function () { for (let i = 0; i < N; i++) fs.existsSync(f); });
bench("readFileSync x" + N + " ", function () { for (let i = 0; i < N; i++) fs.readFileSync(f); });
bench("openSync+close x" + N, function () { for (let i = 0; i < N; i++) { const fd = fs.openSync(f, "r"); fs.closeSync(fd); } });
