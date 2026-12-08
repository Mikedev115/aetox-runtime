// Where a `vite build` of the real app spends its time, per rollup hook and
// per file, written to disk every few seconds so a build that never finishes
// still leaves the record behind. With the host's stack-on-timeout next to it,
// a run that is stopped says both where it was and what it had done.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=D:\Aetox\Aetox\desktop\frontend\node_modules \
//     --timeout=300s fixtures\vite\trace-build.mjs
import fs from "node:fs";

const root = "D:/Aetox/Aetox/desktop/frontend";
const out = "D:/Aetox/aetox-runtime/fixtures/vite/trace-report.json";
const t0 = performance.now();
const at = () => Math.round((performance.now() - t0) * 10) / 10;

const hooks = {}; // name -> {count, first, last}
const files = {}; // id -> ms spent between this transform and the next
let current = null; // {id, start}

const mark = (name) => {
  const now = at();
  const h = hooks[name] || (hooks[name] = { count: 0, first: now, last: now, max: 0 });
  if (h.last !== null) h.max = Math.max(h.max, now - h.last);
  h.count += 1;
  h.last = now;
};

const closeCurrent = () => {
  if (!current) return;
  const ms = at() - current.start;
  const prev = files[current.id] || { calls: 0, ms: 0 };
  files[current.id] = { calls: prev.calls + 1, ms: Math.round((prev.ms + ms) * 10) / 10 };
  current = null;
};

const write = (final) => {
  if (final) closeCurrent();
  const byMs = Object.entries(files).sort((a, b) => b[1].ms - a[1].ms);
  const order = Object.entries(hooks).sort((a, b) => a[1].first - b[1].first);
  const mem = process.memoryUsage();
  const report = {
    elapsed_ms: at(),
    heap_used_mb: Math.round((mem.heapUsed / 1048576) * 10) / 10,
    heap_total_mb: Math.round((mem.heapTotal / 1048576) * 10) / 10,
    hooks: order.map(([name, h]) => ({ name, count: h.count, first_ms: h.first, last_ms: h.last, longest_gap_ms: h.max })),
    files_measured: byMs.length,
    slowest_files: byMs.slice(0, 25).map(([id, v]) => ({ id, calls: v.calls, ms: v.ms })),
    total_between_transforms_ms: Math.round(byMs.reduce((s, [, v]) => s + v.ms, 0)),
  };
  fs.writeFileSync(out, JSON.stringify(report, null, 2));
  return report;
};

const probe = {
  name: "aetox-trace",
  buildStart() { closeCurrent(); mark("buildStart"); },
  options() { mark("options"); },
  buildEnd() { closeCurrent(); mark("buildEnd"); },
  renderStart() { closeCurrent(); mark("renderStart"); },
  generateBundle() { closeCurrent(); mark("generateBundle"); },
  writeBundle() { closeCurrent(); mark("writeBundle"); },
  closeBundle() { closeCurrent(); mark("closeBundle"); },
  load(id) { closeCurrent(); current = { id: "load:" + id, start: at() }; },
  transform(code, id) {
    closeCurrent();
    current = { id: id, start: at() };
    if (Object.keys(files).length < 1) mark("firstTransform");
    // Written every 20 files, not on a timer: a build heavy enough to hold the
    // loop never lets a timer run, and that is exactly the build worth
    // measuring. The heap number is what says leak or just a lot of work.
    if (Object.keys(files).length % 20 === 0) {
      const r = write(false);
      console.log(
        "[trace " + r.elapsed_ms + "ms] files " + r.files_measured +
          " heap " + r.heap_used_mb + "/" + r.heap_total_mb + "MB slowest " +
          (r.slowest_files[0] ? r.slowest_files[0].ms + "ms " + r.slowest_files[0].id : "-")
      );
    }
  },
};

setInterval(() => {
  const r = write(false);
  console.log("[trace " + r.elapsed_ms + "ms] files " + r.files_measured + ", slowest " + (r.slowest_files[0] ? r.slowest_files[0].ms + "ms " + r.slowest_files[0].id : "-"));
}, 10000).unref?.();

const vite = await import(root + "/node_modules/vite/dist/node/index.js");
mark("viteLoaded");
console.log("[trace] vite " + vite.version + " loaded at " + at() + "ms");

try {
  // AETOX_BUILD_MINIFY=0 is a diagnostic, not a way to pass: it takes esbuild
  // out of the build, and if the build then finishes, the child that never
  // answers is the one minifying.
  const opts = { logLevel: "info", root, plugins: [probe], clearScreen: false };
  if (process.env.AETOX_BUILD_MINIFY === "0") opts.minify = false;
  await vite.build(opts);
  const r = write(true);
  console.log("[trace] build finished at " + r.elapsed_ms + "ms, report: " + out);
  process.exit(0);
} catch (e) {
  write(true);
  console.log("[trace] build threw: " + String(e && e.message).split("\n")[0]);
  console.log(String(e && e.stack).split("\n").slice(0, 20).join("\n"));
  process.exit(1);
}
