// Which named imports from node builtins does the vite graph make, and which of
// them does rust/src/module.rs's builtin_source() stub not export?
import fs from "node:fs";
import path from "node:path";

const modRs = fs.readFileSync("rust/src/module.rs", "utf8");
// parse `"name" => "source",` pairs from builtin_source
const stubs = new Map();
const re = /^\s{8}"([^"]+)" => "((?:[^"\\]|\\.)*)",\s*$/gm;
let m;
while ((m = re.exec(modRs))) {
  stubs.set(m[1], JSON.parse('"' + m[2] + '"'));
}
console.log("stubs parsed:", [...stubs.keys()].join(","));

const builtinNames = ["fs","path","url","util","util/types","os","crypto","events","stream","stream/promises","http","https","net","tls","child_process","zlib","module","assert","buffer","process","timers","timers/promises","worker_threads","perf_hooks","dns","readline","tty","string_decoder","querystring","async_hooks","v8","vm","console","diagnostics_channel","fs/promises"];

const roots = process.argv.slice(2);
const files = [];
function walk(d) {
  for (const e of fs.readdirSync(d, {withFileTypes: true})) {
    const p = path.join(d, e.name);
    if (e.isDirectory()) walk(p);
    else if (/\.(m?js|cjs)$/.test(e.name) && e.isFile()) files.push(p);
  }
}
roots.forEach(walk);

const missing = new Map(); // module -> Set(name)
const importRe = /import\s*\{([^}]*)\}\s*from\s*["'](?:node:)?([a-z_\/]+)["']/g;
for (const f of files) {
  const src = fs.readFileSync(f, "utf8");
  let mm;
  while ((mm = importRe.exec(src))) {
    const mod = mm[2];
    if (!builtinNames.includes(mod)) continue;
    const stub = stubs.get(mod);
    if (stub === undefined) { 
      const key = mod + " (NO STUB AT ALL)";
      if (!missing.has(key)) missing.set(key, new Set());
      continue;
    }
    const exports = new Set([...stub.matchAll(/export const ([A-Za-z0-9_$]+)/g)].map((x) => x[1]));
    for (let name of mm[1].split(",")) {
      name = name.trim();
      if (!name) continue;
      const local = name.split(/\s+as\s+/)[0].trim();
      if (!/^[A-Za-z0-9_$]+$/.test(local)) continue;
      if (!exports.has(local) && local !== "default") {
        if (!missing.has(mod)) missing.set(mod, new Set());
        missing.get(mod).add(local);
      }
    }
  }
}
console.log("files scanned:", files.length);
if (missing.size === 0) console.log("no missing named exports");
for (const [mod, names] of missing) console.log("MISSING", mod, "->", [...names].join(", "));
