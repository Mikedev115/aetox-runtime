// Which hook of which phase runs last? This tracer is `enforce: 'pre'`, so its
// `transform` runs before every other transform plugin's — the last line it
// writes names the module whose transform *started* before the build stopped
// making progress.
import fs from "node:fs";

const root = "D:/Aetox/Aetox/desktop/frontend";
const log = "D:/Aetox/aetox-runtime/fixtures/vite/trace-pre.log";
fs.writeFileSync(log, "");
const say = (line) => {
  try {
    fs.appendFileSync(log, line + "\n");
  } catch {}
};

const tracer = {
  name: "trace-pre",
  enforce: "pre",
  buildStart() { say("[buildStart]"); },
  resolveId(source, importer) { say("resolve " + source + " <- " + (importer || "-")); return null; },
  load(id) { say("load " + id); return null; },
  transform(code, id) { say("transform-pre " + id + " (" + code.length + ")"); return null; },
  moduleParsed(info) { say("parsed " + info.id); },
  buildEnd(err) { say("[buildEnd] " + (err ? String(err.message).split("\n")[0] : "ok")); },
  renderStart() { say("[renderStart]"); },
  writeBundle() { say("[writeBundle]"); },
};

const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
try {
  await vite.build({ logLevel: "warn", root, plugins: [tracer], clearScreen: false });
  say("[done]");
  process.exit(0);
} catch (e) {
  say("[threw] " + String(e && e.message).split("\n")[0]);
  process.exit(1);
}
