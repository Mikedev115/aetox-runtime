// Where do the seconds go? One line per phase of the app's own `vite build`,
// with the same probe run under node and under aetox-rt so the two tables are
// comparable: modules counted, and the wall clock between each rollup hook.
//
//   node fixtures/vite/probe-phases.mjs
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=900s \
//     fixtures\vite\probe-phases.mjs
import fs from "node:fs";
import { pathToFileURL } from "node:url";

const root = "D:/Aetox/Aetox/desktop/frontend";
const t0 = Date.now();
let modules = 0;
const mark = (what) =>
  process.stderr.write(
    "phase " + String(Date.now() - t0).padStart(6) + " ms  " + what +
      (modules ? "  (modules " + modules + ")" : "") + "\n"
  );

const probe = {
  name: "phase-probe",
  enforce: "pre",
  buildStart() {
    mark("buildStart");
  },
  moduleParsed() {
    modules++;
    if (modules % 1000 === 0) mark("modules");
  },
  buildEnd(err) {
    mark("buildEnd " + (err ? String(err.message).split("\n")[0] : "ok"));
  },
  renderStart() {
    mark("renderStart");
  },
  generateBundle(_, bundle) {
    mark("generateBundle " + Object.keys(bundle).length + " outputs");
  },
  writeBundle() {
    mark("writeBundle");
  },
  closeBundle() {
    mark("closeBundle");
  },
};

// A file URL, because node's ESM loader refuses a bare drive letter and the
// same probe has to run under both.
const vite = await import(
  pathToFileURL(root + "/node_modules/vite/dist/node/index.js").href
);
mark("vite " + vite.version + " loaded");
await vite.build({ logLevel: "silent", root, plugins: [probe], clearScreen: false });
mark("build returned");
const dist = fs.readdirSync(root + "/dist/assets");
mark("dist/assets holds " + dist.length + " files");
process.exit(0);
