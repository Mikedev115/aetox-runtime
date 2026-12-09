import { createRequire } from "node:module";
const req = createRequire("D:/Aetox/Aetox/desktop/frontend/package.json");
const e = req("esbuild");
console.log("keys", JSON.stringify(Object.keys(e)));
console.log("names", JSON.stringify(Object.getOwnPropertyNames(e)));
console.log("transform desc", JSON.stringify(Object.getOwnPropertyDescriptor(e, "transform"), (k, v) => typeof v === "function" ? "fn" : v));
