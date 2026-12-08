// The same package through `require` and through `import`, to see which side
// breaks: postcss is CommonJS with an ESM facade over the same lib.
import { createRequire } from "node:module";
const require = createRequire(process.cwd() + "/package.json");
try {
  const p = require("postcss");
  console.log("require OK", typeof p, typeof p.parse);
  const r = p([]).process("a{color:red}", { from: undefined });
  console.log("require process OK", typeof r.css);
} catch (e) {
  console.log("require THREW", String(e && e.message).split("\n")[0]);
}
for (const f of ["postcss.mjs", "postcss.js", "parse.js"]) {
  try {
    const m = await import(process.cwd() + "/node_modules/postcss/lib/" + f);
    console.log("import OK", f, Object.keys(m).length);
  } catch (e) {
    console.log("import THREW", f, String(e && e.message).split("\n")[0]);
  }
}
