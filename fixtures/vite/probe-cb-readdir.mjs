import fs from "node:fs";
const d = "D:/Aetox/aetox-runtime/fixtures/vite/.wtest/ch2";
await new Promise((res) => {
  fs.readdir(d, { withFileTypes: true }, (err, ents) => {
    console.log("cb err:", err && err.message, "n:", ents && ents.length, "type:", ents && typeof ents[0].isDirectory);
    res();
  });
  setTimeout(() => { console.log("cb never fired"); res(); }, 1500);
});
await new Promise((res) => {
  fs.stat(d, { bigint: true }, (err, st) => {
    console.log("stat bigint err:", err && err.message, "mtime:", st && typeof st.mtimeMs, "isDir:", st && st.isDirectory());
    res();
  });
  setTimeout(() => { console.log("stat never fired"); res(); }, 1500);
});
