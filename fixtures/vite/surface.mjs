// What names does a builtin export? One JSON line per module, so the same file
// can run on node and on aetox-rt and the two answers can be diffed.
//
//   node fixtures/vite/surface.mjs
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\vite\surface.mjs
//
// A module this runtime refuses is a `throws` line, not a crash: the list is
// the point, and one unbuilt module must not hide the other forty.
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);

const MODULES = [
  "assert", "async_hooks", "buffer", "child_process", "cluster", "console",
  "constants", "crypto", "dgram", "diagnostics_channel", "dns", "domain",
  "events", "fs", "fs/promises", "http", "http2", "https", "module", "net",
  "os", "path", "perf_hooks", "process", "punycode", "querystring", "readline",
  "repl", "stream", "string_decoder", "timers", "tls", "tty", "url", "util",
  "v8", "vm", "worker_threads", "zlib",
];

for (const name of MODULES) {
  let line;
  try {
    const mod = require("node:" + name);
    const keys = Object.keys(mod).sort();
    line = { module: name, count: keys.length, keys };
  } catch (e) {
    line = { module: name, throws: String((e && e.message) || e).split("\n")[0] };
  }
  console.log(JSON.stringify(line));
}
