// Which step of turning src/lib/office/source.ts into a module spins? Each step
// prints before it runs, so the last line printed by a run that never returns
// is the step that blocked.
import fs from "node:fs";

const file = "D:/Aetox/Aetox/desktop/frontend/src/lib/office/source.ts";
const say = (s) => console.log("[" + Date.now() % 100000 + "] " + s);

say("read");
const code = fs.readFileSync(file, "utf8");
say("read " + code.length + " chars");

say("regex-scan");
let n = 0;
for (const ch of code) if (ch === "\n") n++;
say("lines " + n);

say("load vite");
const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
say("vite " + vite.version);

say("esbuild transform");
const out = await vite.transformWithEsbuild(code, file, { loader: "ts", target: "esnext" });
say("esbuild done " + out.code.length + " chars");

say("svelte compile");
const svelte = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/svelte/src/compiler/index.js").catch((e) => {
  say("svelte import failed " + e.message);
  return null;
});
if (svelte) {
  const r = svelte.compile(code, { filename: file, generate: "client" });
  say("svelte done " + r.js.code.length);
}
say("end");
process.exit(0);
