# Where the `node:` surface stands

date: 2026-12-07 · aetox-rt 0.1.0 · source of every count here:
`node -e "require('module').builtinModules"` on node 22.23.2 (58 names with the
sub-paths), `rust/src/loader.rs:8` for what this runtime answers, and
`fixtures/nodecompat/packages.mjs` for the package smoke.

## Shipped — a module graph can import these today

| module | what it carries in this runtime |
|---|---|
| `fs` | read/write/append/exists/readdir/stat/lstat/mkdir/rm/unlink/rename/realpath (sync only), path/Buffer/`file:` URL accepted, constants |
| `path` | join/resolve/dirname/basename/extname/normalize/isAbsolute/relative/parse/posix/sep/delimiter |
| `url` | URL, URLSearchParams, fileURLToPath, pathToFileURL, format |
| `process` | argv/env/exit/cwd/platform/versions/nextTick, guarded |
| `buffer` | Buffer (from/alloc/concat/slice/toString/toJSON), constants |
| `crypto` | randomUUID/randomBytes/randomInt/getRandomValues (no hashing, no TLS) |
| `events` | EventEmitter, `once`/`on` helpers, errorMonitor, captureRejections, newListener |
| `stream` | Readable/Writable/Duplex/Transform/PassThrough, pipe + backpressure, pipeline/finished, toWeb/fromWeb |
| `util` | format, inspect, promisify, callbackify, inherits, types, parseArgs, isDeepStrictEqual, stripVTControlCharacters |
| `os` | platform/arch/type/release/version/hostname/homedir/tmpdir/cpus/totalmem/freemem/uptime/loadavg/userInfo/networkInterfaces, EOL, devNull |
| `async_hooks` | AsyncLocalStorage (across timers, nextTick, queueMicrotask), AsyncResource, createHook (no-op) |
| `module` | createRequire, builtinModules, isBuiltin, Module |
| `fs/promises` | readFile/writeFile/appendFile/readdir/stat/lstat/mkdir/rm/unlink/rename/copyFile/access/realpath, constants |
| `assert` | ok/equal/strictEqual/deepStrictEqual/throws/rejects/match/ifError, AssertionError, `strict` |
| `querystring` | parse/stringify/escape/unescape |
| `string_decoder` | StringDecoder |
| `tty` | isatty() → false (a job has no terminal) |
| `readline` | createInterface/Interface + the cursor helpers, an interface that never yields a line |
| `perf_hooks` | performance.now/mark/measure/getEntries, PerformanceObserver (never called) |
| `vitest` | this runtime's own test API (`rust/src/js/vitest.js`) — not the real vitest |
| `net` | Socket/Server on a thread per socket, connect/listen/close/write/end/destroy, `dns.lookup` on the same queue, `SERVER`-grade backpressure by events. Verified against node both ways (`verify/net-wire.ps1`) |
| `http` | HTTP/1.1 server and client: chunked request and response bodies, headers, `request`/`get`/`createServer`, `IncomingMessage`/`ServerResponse`/`ClientRequest` |
| `tls`, `https` | **added 7 Dec**: rustls on the socket thread — `tls.connect`, `tls.createServer`, `https.request`/`get`/`createServer`, `ca`, `servername`, `rejectUnauthorized`, TLS 1.2/1.3. Verified in both directions against node and against real CAs (`verify/tls-wire.ps1`, `fixtures/tls`) |
| `child_process` | **added 7 Dec**: `spawn`, `spawnSync`, `exec`, `execSync`, `execFile`, `execFileSync` with the three stdio streams, exit codes, `kill()`, all behind the `run` grant (`fixtures/child/spawn.mjs`, 17 checks) |

Globals: `console`, `process`, `Buffer`, `URL`/`URLSearchParams`, timers,
`TextEncoder`/`TextDecoder`, `structuredClone`, `atob`/`btoa`, `fetch` behind
the `net` grant, EventTarget/Event/CustomEvent/AbortController.

## Not shipped, and what each one needs

| need | modules | today |
|---|---|---|
| `http2`, `dgram`, SNI routing over several certificates | absent; `tls.Server.addContext` refuses by name |
| a second isolate | `worker_threads`, `cluster` | absent; `child_process` shipped 7 Dec behind the `run` grant, and `--workers` gives parallelism between CLI host processes, not inside a job |
| the Node-API host | native addons (`better-sqlite3`, `sharp`) | shipped 8 Dec (`rust/src/napi`, 158 symbols); rollup's own `.node` addon loads and bundles in `fixtures/napi/rollup.mjs` |
| a second realm | `vm` | shipped 8 Dec: a real V8 context per `createContext`, `DONT_CONTEXTIFY`, `runInContext`/`runInNewContext`/`runInThisContext`, `Script`. jsdom 29 builds a window and runs `eval` on it (`fixtures/vm/jsdom.mjs`). Two edges named below |
| Node's own C++/internals | `inspector`, `v8`, `perf_hooks`, `trace_events`, `diagnostics_channel`, `wasi` | absent |

`vm`'s edges: a property added to the sandbox *after* `createContext` is not a
live global of the realm until the next run copies it in (Node contextifies the
sandbox itself as a proxy), and `timeout` is the job's wall limit, not a
per-script preemption — `run_job` can kill a job, but a 5 ms cap on a 3 s job is
not something a single isolate can promise.
| small JS-only modules | `punycode`, `zlib`, `timers/promises`, `util/types`, `stream/promises`, `stream/web` | absent; `assert`, `querystring`, `string_decoder`, `tty`, `readline`, `fs/promises` were added on 7 Dec |

## The smoke, measured

`fixtures/nodecompat/packages.mjs` imports every package installed in the
harness frontend's `node_modules`, one `import()` each:

| side | imported | failed |
|---|---|---|
| node 22.23.2 | 155 / 179 | 24 |
| aetox-rt 0.1.0, env granted to `*` | **144 / 179** | 35 |
| aetox-rt 0.1.0, only `NODE_ENV` granted | 122 / 179 | 57 |

The import count did not move when `child_process` and `tls` became real: the
stub modules imported fine and only threw on use, so what those two fix is
behaviour (`fixtures/child/spawn.mjs`, `fixtures/tls/tls-roundtrip.mjs`), not
this table. What still separates the two columns, by the message each package
gives: a `.node` addon (6 — `rollup`, its two `@rollup/rollup-win32-x64-*`
platform packages, `vite`, `@sveltejs/vite-plugin-svelte` and `-inspector`) and
the `esbuild` platform binary, which need a Node-API host; `vm` (jsdom); and the
ESM/CommonJS classification cases (`fflate`, `html-encoding-sniffer`, `postcss`,
`data-urls`, `whatwg-url`, `monaco-editor`, `typed-query-selector`,
`@csstools/css-syntax-patches-for-csstree`, the three `@fontsource-variable`
CSS packages), where the loader reads an ESM file as CommonJS or the reverse.

Of the remaining gap, 15 packages in the env-only run were permission
denials, not missing features — they import with `--allow-env=*`. The rest is
the module table above. Fixed on 7 Dec, each found by this smoke: the `fs` URL
bug, the host panic on a re-entrant dynamic import, `main` taken after `module`
(Node takes `main`; `module` is a bundler field, and reading it first made six
packages load files Node never reads), `probe_cjs` reading `array.from` as an
extension, and the missing `tty`/`readline`/`perf_hooks`/`fs.promises`.

## What this means

A project that only imports from the first table runs. A project that imports
`net`, `worker_threads` or a native addon does not, and the error names the
module rather than failing silently (`rust/src/loader.rs:14`).
