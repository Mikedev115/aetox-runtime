// The three things rollup does to one module: esbuild's transform of it, the
// native parser on the result, and the module's own import graph walk. Each
// step prints first, so a crash or a hang names its step.
import fs from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const say = (s) => console.log("step: " + s);

const file = "D:/Aetox/Aetox/desktop/frontend/src/lib/office/source.ts";
const code = fs.readFileSync(file, "utf8");
say("read " + code.length);

const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
const out = await vite.transformWithEsbuild(code, file, { loader: "ts", target: "esnext" });
say("esbuild " + out.code.length);

const rollup = require("D:/Aetox/Aetox/desktop/frontend/node_modules/rollup/dist/rollup.js");
say("rollup " + rollup.VERSION);

const ast = rollup.parseAst(out.code, { allowReturnOutsideFunction: true });
say("parseAst ok, body nodes " + ast.body.length);

const bundle = await rollup.rollup({
  input: file,
  plugins: [{
    name: "virtual",
    resolveId: (id) => (id === file ? id : null),
    load: (id) => (id === file ? out.code : null),
  }],
  onwarn() {},
});
const gen = await bundle.generate({ format: "es" });
say("bundle ok " + gen.output[0].code.length);
process.exit(0);
