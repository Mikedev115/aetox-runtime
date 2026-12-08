// Which module is the build on when it stops? Every transform and every resolve
// that the phase probe sees is appended to a log with fs.appendFileSync, so the
// last line of that log names the module a blocked build was working on — a
// timer cannot report it, because a blocked loop stops the timers too.
import fs from "node:fs";

const root = "D:/Aetox/Aetox/desktop/frontend";
const log = "D:/Aetox/aetox-runtime/fixtures/vite/trace.log";
fs.writeFileSync(log, "");
const say = (line) => {
  try {
    fs.appendFileSync(log, line + "\n");
  } catch {}
};
const t0 = Date.now();

const tracer = {
  name: "trace-probe",
  buildStart() { say("[buildStart]"); },
  resolveId(source, importer) { say("resolve " + source + " <- " + (importer || "-")); return null; },
  load(id) { say("load " + id); return null; },
  transform(code, id) { say("transform " + id + " (" + code.length + " chars)"); return null; },
  generateBundle() { say("[generateBundle]"); },
  writeBundle() { say("[writeBundle]"); },
};

try {
  const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
  await vite.build({ logLevel: "info", root, plugins: [tracer], clearScreen: false });
  console.log("build done in", Date.now() - t0, "ms");
  process.exit(0);
} catch (e) {
  console.log("BUILD THREW:", String(e && e.message).split("\n").slice(0, 3).join(" | "));
  process.exit(1);
}
