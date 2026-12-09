// Is esbuild the thing the build waits on? This wraps the app's own esbuild
// module before vite is loaded, so every `transform`/`build` call is counted:
// one that goes in and never comes back is a request the service never
// answered. When nothing has moved for four seconds the requests that are
// still out are written with what was asked and who asked, and the job ends.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=180s \
//     fixtures\vite\probe-esbuild-stall.mjs
import fs from "node:fs";
import { createRequire } from "node:module";

const root = "D:/Aetox/Aetox/desktop/frontend";
const out = "D:/Aetox/aetox-runtime/fixtures/vite/esbuild.log";
// The CommonJS object itself, not an ESM namespace over it: the namespace is
// built from `module.exports` when a module imports it, so the patch has to be
// on the exports object before vite's own import runs.
const esbuild = createRequire(root + "/package.json")("esbuild");

let total = 0;
let done = 0;
let last = Date.now();
const outstanding = new Map(); // seq -> {what, at, stack}

function wrap(name) {
  const orig = esbuild[name];
  if (typeof orig !== "function") return;
  const patched = function (a, b) {
    const seq = ++total;
    const what =
      name +
      " " +
      (typeof a === "string"
        ? (b && (b.sourcefile || b.loader)) + " (" + a.length + " B)"
        : JSON.stringify(Object.keys(a || {})));
    outstanding.set(seq, {
      what,
      at: Date.now(),
      stack: String(new Error().stack).split("\n").slice(2, 5).join("\n        "),
    });
    last = Date.now();
    let p;
    try {
      p = orig.call(this, a, b);
    } catch (e) {
      outstanding.delete(seq);
      throw e;
    }
    p.then(
      () => {
        outstanding.delete(seq);
        done++;
        last = Date.now();
      },
      () => {
        outstanding.delete(seq);
        done++;
        last = Date.now();
      }
    );
    return p;
  };
  // A CJS module's names arrive as getters on this runtime, so a plain
  // assignment is refused; defining the property over one is not.
  Object.defineProperty(esbuild, name, {
    value: patched,
    configurable: true,
    writable: true,
    enumerable: true,
  });
}

// Every name esbuild publishes, patched in place: whichever one vite reaches
// for, the call is counted.
for (const n of Object.keys(esbuild)) {
  try {
    wrap(n);
  } catch {}
}

const t0 = Date.now();
setInterval(() => {
  const quiet = Date.now() - last;
  const lines = [];
  if (quiet > 4000) {
    for (const [seq, r] of outstanding) {
      lines.push(
        "  #" + seq + " " + r.what + " out for " + (Date.now() - r.at) + " ms\n        " + r.stack
      );
    }
    const text =
      "esbuild calls in " + total + ", answered " + done + ", out " +
      outstanding.size + "\n" + lines.join("\n") + "\n";
    try {
      fs.writeFileSync(out, text);
    } catch {}
    process.stderr.write("STALL: " + total + " calls, " + outstanding.size + " unanswered\n");
    process.exit(3);
  }
}, 1000);

const vite = await import(root + "/node_modules/vite/dist/node/index.js");
try {
  await vite.build({ logLevel: "warn", root, clearScreen: false });
  fs.writeFileSync(out, "done in " + (Date.now() - t0) + " ms, " + total + " esbuild calls\n");
  process.exit(0);
} catch (e) {
  fs.writeFileSync(out, "threw: " + String(e && e.message).split("\n")[0] + "\n");
  process.exit(1);
}
