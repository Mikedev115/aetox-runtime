// What vite's constants.ts chain asks of path/url, run on whichever runtime
// starts this file: `node fixtures/vite/smoke-path.mjs` and
// `bin/aetox-rt.exe run fixtures/vite/smoke-path.mjs` must print the same
// lines, because CLIENT_ENTRY (and so every asset URL) is built from them.
import path from "node:path";
import { fileURLToPath } from "node:url";

const base = new URL("./probe-logger.js", import.meta.url).href;
const u = new URL("../../../src/node/constants.ts", base);
console.log("url.href        ", u.href);
console.log("fileURLToPath   ", fileURLToPath(u));
console.log("resolve(abs,...)", path.resolve(fileURLToPath(u), "../../.."));
console.log("resolve(abs)    ", path.resolve("D:/x/y/z.js", "../../"));
console.log("resolve(only)   ", path.resolve("D:/x/y"));
console.log("join            ", path.join("D:/x/y", "c"));
console.log("dirname         ", path.dirname("D:/x/y/z.js"));
console.log("win32.sep       ", path.win32.sep);
