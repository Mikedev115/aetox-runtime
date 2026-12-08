// Which asynchronous fs call never calls back? chokidar's `ready` never fires
// under this runtime while fs.watch itself is fine, so the scan before the
// watchers are attached is the half that stalls. Each line prints when its
// callback runs; a line that never appears is the answer.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\vite\probe-fs-async.mjs
import fs from "node:fs";
import fsp from "node:fs/promises";
import path from "node:path";

const dir = "D:/Aetox/aetox-runtime/fixtures/vite/.wtest/probe";
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(path.join(dir, "a.txt"), "x");

const say = (name) => (err, v) => {
  if (err) return console.log("FAIL " + name + " -> " + err.message);
  let detail = typeof v;
  if (Array.isArray(v)) detail = v.length + " entries";
  else if (v && typeof v.isFile === "function") detail = v.isFile() ? "file" : "dir";
  else if (v && typeof v.size === "number") detail = "size " + v.size;
  console.log("ok   " + name + " -> " + detail);
};

fs.readdir(dir, say("readdir"));
fs.readdir(dir, { withFileTypes: true }, say("readdir withFileTypes"));
fs.stat(path.join(dir, "a.txt"), say("stat"));
fs.lstat(path.join(dir, "a.txt"), say("lstat"));
fs.realpath(dir, say("realpath"));
fs.access(path.join(dir, "a.txt"), say("access"));
fs.open(path.join(dir, "a.txt"), "r", say("open"));

fsp.readdir(dir).then(
  (v) => console.log("ok   promises.readdir -> " + v.length + " entries"),
  (e) => console.log("FAIL promises.readdir -> " + ((e && e.message) || e))
);
fsp.readdir(dir, { withFileTypes: true }).then(
  (v) => console.log("ok   promises.readdir withFileTypes -> " + v.length + " entries"),
  (e) => console.log("FAIL promises.readdir withFileTypes -> " + ((e && e.message) || e))
);
fsp.stat(path.join(dir, "a.txt")).then(
  (v) => console.log("ok   promises.stat -> size " + v.size),
  (e) => console.log("FAIL promises.stat -> " + ((e && e.message) || e))
);

setTimeout(() => {
  fs.rmSync(dir, { recursive: true, force: true });
  console.log("done waiting");
  process.exit(0);
}, 2500);
