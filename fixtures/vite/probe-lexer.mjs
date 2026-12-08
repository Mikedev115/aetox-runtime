// The step after esbuild: es-module-lexer parsing, which vite's
// `vite:import-analysis` runs on every transformed module. If this spins, the
// build stops on the module whose text the parser cannot get through.
import fs from "node:fs";

const file = "D:/Aetox/Aetox/desktop/frontend/src/lib/office/source.ts";
const say = (s) => console.log("[" + Date.now() % 100000 + "] " + s);

const code = fs.readFileSync(file, "utf8");
const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
const out = await vite.transformWithEsbuild(code, file, { loader: "ts", target: "esnext" });
say("esbuild done " + out.code.length);

const lexer = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/es-module-lexer/dist/lexer.js");
say("lexer loaded, init");
await lexer.init;
say("init done, parse");
const [imports, exports] = lexer.parse(out.code, file);
say("parsed: imports=" + imports.length + " exports=" + exports.length);
say("end");
process.exit(0);
