// Which modules never finish? This runs the real app's `vite build` in process
// with a `pre` plugin that remembers every module whose transform started
// (`started`) and every one rollup reported as parsed (`parsed`), plus the
// last 200 events in a ring. When no event has arrived for four seconds it
// writes the difference -- the modules the build is still waiting for -- and
// ends the job, so the answer is a module id rather than a timeout.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=180s \
//     fixtures\vite\probe-stall.mjs
import fs from "node:fs";

const root = "D:/Aetox/Aetox/desktop/frontend";
const out = "D:/Aetox/aetox-runtime/fixtures/vite/stall.log";
const started = new Map(); // id -> the hook that started it
const parsed = new Set();
const ring = [];
let last = Date.now();
let total = 0;
const bump = () => {
  total++;
  last = Date.now();
};
const say = (s) => {
  bump();
  ring.push(total + " " + s);
  if (ring.length > 200) ring.shift();
};

const t0 = Date.now();
setInterval(() => {
  const quiet = Date.now() - last;
  if (quiet < 4000) return;
  const inflight = [];
  for (const [id, how] of started) {
    if (!parsed.has(id)) inflight.push("  " + how + " " + id);
  }
  const text =
    "nothing happened for " + quiet + " ms after " + total + " events, " +
    Math.round((Date.now() - t0) / 100) / 10 + " s in\n" +
    "started " + started.size + ", parsed " + parsed.size + ", in flight " +
    inflight.length + "\n" +
    (inflight.length ? inflight.join("\n") + "\n" : "") +
    "-- last 200 events --\n" + ring.join("\n") + "\n";
  try {
    fs.writeFileSync(out, text);
  } catch {}
  process.stderr.write("STALL after " + total + " events, " + inflight.length + " in flight\n");
  process.exit(3);
}, 1000);

const tracer = {
  name: "stall-probe",
  enforce: "pre",
  buildStart() {
    say("[buildStart]");
  },
  load(id) {
    bump();
    if (!started.has(id)) started.set(id, "L");
    return null;
  },
  transform(code, id) {
    bump();
    if (!started.has(id)) started.set(id, "T");
    return null;
  },
  moduleParsed(info) {
    bump();
    parsed.add(info.id);
    return null;
  },
  buildEnd(err) {
    say("[buildEnd] " + (err ? String(err.message).split("\n")[0] : "ok"));
  },
  renderStart() {
    say("[renderStart]");
  },
  generateBundle() {
    say("[generateBundle]");
  },
  writeBundle() {
    say("[writeBundle]");
  },
};

const vite = await import(root + "/node_modules/vite/dist/node/index.js");
say("[vite loaded " + vite.version + "]");
try {
  await vite.build({ logLevel: "warn", root, plugins: [tracer], clearScreen: false });
  say("[done]");
  fs.writeFileSync(out, "finished in " + (Date.now() - t0) + " ms, " + total + " events\n");
  process.exit(0);
} catch (e) {
  say("[threw] " + String(e && e.message).split("\n")[0]);
  fs.writeFileSync(out, "threw after " + (Date.now() - t0) + " ms\n" + ring.join("\n") + "\n");
  process.exit(1);
}
