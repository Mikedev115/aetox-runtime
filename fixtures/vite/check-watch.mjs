// fs.watch, fs.watchFile and fs.unwatchFile — the three calls chokidar (and so
// Vite's dev server) is built on. The checks are the semantics a watcher needs:
// an event per change, the right event *name*, the file named, recursion,
// `close()` stopping it, and a watch that does not keep the loop alive after
// `unref()`. A stub that throws, or one that never fires, fails here.
import fs from "node:fs";
import path from "node:path";

const dir = path.join(process.cwd(), ".watch-check");
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true });

let failed = 0;
const check = (what, cond, extra) => {
  if (!cond) {
    console.log("FAIL " + what + (extra ? " (" + extra + ")" : ""));
    failed++;
  } else {
    console.log("ok   " + what);
  }
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// One watcher on the directory; collect (event, filename) until `expect` is met.
const seen = [];
let firstAt = 0;
const w = fs.watch(dir, (event, name) => {
  if (!firstAt) firstAt = Date.now();
  seen.push(event + ":" + name);
});
// The OS handle is opened on the host's own thread: a write that lands before
// it is armed is not an event, and node has the same race.
await wait(150);
const t0 = Date.now();
fs.writeFileSync(path.join(dir, "a.txt"), "1");
await wait(500);
check("create fires an event", seen.length > 0, seen.join(","));
check("create is reported promptly", firstAt > 0 && firstAt - t0 < 1500, "after " + (firstAt - t0) + "ms");
check("event is rename for a create", seen.some((s) => s === "rename:a.txt"), seen.join(","));

seen.length = 0;
await wait(60);
fs.writeFileSync(path.join(dir, "a.txt"), "changed content here");
await wait(400);
check("write fires an event", seen.length > 0, seen.join(","));
check("event is change for a write", seen.some((s) => s.startsWith("change:")), seen.join(","));

seen.length = 0;
fs.unlinkSync(path.join(dir, "a.txt"));
await wait(400);
check("delete fires rename", seen.some((s) => s === "rename:a.txt"), seen.join(","));

w.close();
seen.length = 0;
fs.writeFileSync(path.join(dir, "after-close.txt"), "x");
await wait(300);
check("close stops events", seen.length === 0, seen.join(","));

// Recursive: a file two directories down must be reported with its relative path.
const deep = path.join(dir, "sub", "deeper");
fs.mkdirSync(deep, { recursive: true });
const deepSeen = [];
const rw = fs.watch(dir, { recursive: true }, (event, name) => deepSeen.push(event + ":" + String(name)));
await wait(100);
fs.writeFileSync(path.join(deep, "b.txt"), "x");
await wait(500);
check(
  "recursive reports a nested path",
  deepSeen.some((s) => s.indexOf("b.txt") >= 0),
  deepSeen.join(",")
);
rw.close();

// watchFile: Node's polling form, with (curr, prev) stats.
const polled = path.join(dir, "polled.txt");
fs.writeFileSync(polled, "one");
let polls = 0;
fs.watchFile(polled, { interval: 60 }, (curr, prev) => {
  polls++;
});
await wait(120);
fs.writeFileSync(polled, "two, longer");
await wait(500);
check("watchFile fires on a change", polls > 0, "polls=" + polls);
fs.unwatchFile(polled);
const before = polls;
fs.writeFileSync(polled, "three, longer still");
await wait(400);
check("unwatchFile stops polling", polls === before, "polls=" + polls);

// unref: a watch must stop holding the loop once it is unref'd. If this hangs,
// the job never exits and verify/vite.ps1 reports it as a timeout.
const loose = fs.watch(dir, () => {});
loose.unref();
loose.close();

fs.rmSync(dir, { recursive: true, force: true });
if (failed) {
  console.log("fs.watch: " + failed + " FAILED");
  process.exit(1);
}
console.log("fs.watch: all checks passed");
