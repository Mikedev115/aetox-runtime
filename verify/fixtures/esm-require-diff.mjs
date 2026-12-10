// N1 evidence: for every builtin this runtime answers, is every name
// `require('node:X')` sees importable as `import { name } from 'node:X'`?
//
//   node      verify-fixture: esm-require-diff.mjs
//   aetox-rt  run --allow-fs=... --allow-env=* esm-require-diff.mjs
//
// Two numbers per module:
//   reqOnly  names require sees that the ES module namespace does not  -> must be 0
//   esmOnly  names the namespace has beyond require plus `default`      -> must be 0
// and, so the same file can be run against node, the counts themselves, so a
// module missing a name on both sides is visible rather than hidden.
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);

const MODULES = [
  "assert", "assert/strict", "async_hooks", "buffer", "child_process", "cluster",
  "console", "constants", "crypto", "dgram", "diagnostics_channel", "dns",
  "dns/promises", "domain", "events", "fs", "fs/promises", "http", "http2",
  "https", "module", "net", "os", "path", "path/posix", "path/win32",
  "perf_hooks", "process", "punycode", "querystring", "readline",
  "readline/promises", "stream", "stream/promises", "string_decoder", "test",
  "test/reporters", "timers", "timers/promises", "tls", "tty", "url", "util",
  "util/types", "v8", "vm", "worker_threads", "zlib",
];

let total = 0;
const rows = [];
for (const name of MODULES) {
  let req = null;
  let esm = null;
  let reqErr = null;
  let esmErr = null;
  try {
    req = Object.keys(require("node:" + name)).sort();
  } catch (e) {
    reqErr = String((e && e.message) || e).split("\n")[0];
  }
  try {
    esm = Object.keys(await import("node:" + name)).sort();
  } catch (e) {
    esmErr = String((e && e.message) || e).split("\n")[0];
  }
  if (reqErr || esmErr) {
    rows.push(`${name}: require=${reqErr ? "ERR " + reqErr : req.length} import=${esmErr ? "ERR " + esmErr : esm.length}`);
    total += 1;
    continue;
  }
  const reqOnly = req.filter((k) => !esm.includes(k));
  const esmOnly = esm.filter((k) => !req.includes(k) && k !== "default");
  if (reqOnly.length || esmOnly.length) total += 1;
  rows.push(
    `${name}: require=${req.length} import=${esm.length}` +
      (reqOnly.length ? ` MISSING_IN_IMPORT=[${reqOnly.join(",")}]` : "") +
      (esmOnly.length ? ` EXTRA_IN_IMPORT=[${esmOnly.join(",")}]` : "")
  );
}

rows.push(
  `RESULT: ${MODULES.length} builtins checked, ${total} with a name require sees and import does not`
);
for (const r of rows) console.log(r);
process.exitCode = total === 0 ? 0 : 1;
