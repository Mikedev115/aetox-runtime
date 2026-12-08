// `vite build` of the real app, phase by phase: each rollup hook prints when it
// starts, so a build that stops without an error says which phase it stopped
// in. `vite build` itself is the CLI's job (fixtures/vite/build-cli.mjs); this
// is the one that reports where a failure is.
const root = "D:/Aetox/Aetox/desktop/frontend";
// A heartbeat tells a blocked loop (ticks stop) from a promise that never
// settles (ticks keep coming while nothing else happens).
let ticks = 0;
setInterval(() => console.log("tick " + ++ticks), 2000);
const t0 = Date.now();
const say = (what) => console.log(`[${Date.now() - t0}ms] ${what}`);

const phases = {
  name: "phase-probe",
  buildStart() { say("buildStart"); },
  renderStart() { say("renderStart"); },
  generateBundle(_, bundle) { say("generateBundle " + Object.keys(bundle).length + " entries"); },
  writeBundle() { say("writeBundle"); },
  closeBundle() { say("closeBundle"); },
};

try {
  const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
  say("vite loaded " + vite.version);
  await vite.build({ logLevel: "info", root, plugins: [phases], clearScreen: false });
  say("build done");
  process.exit(0);
} catch (e) {
  console.log("BUILD THREW:", String(e && e.message).split("\n").slice(0, 3).join(" | "));
  console.log(String(e && e.stack).split("\n").slice(0, 25).join("\n"));
  process.exit(1);
}
