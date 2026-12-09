import { createRequire } from "node:module";
const req = createRequire("D:/Aetox/Aetox/desktop/frontend/package.json");
const { Readable } = req("node:stream");
console.log("_maybeRead source: " + String(Readable.prototype._maybeRead).replace(/\s+/g, " ").slice(0, 320));
