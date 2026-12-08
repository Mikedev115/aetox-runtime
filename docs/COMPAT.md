# Where the `node:` surface stands

date: 2026-12-08 · aetox-rt 0.1.0 · source of every count here:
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
| `crypto` | **extended 8 Dec**: hashing/HMAC/ciphers (`createHash`, `createHmac`, `createCipheriv`/`createDecipheriv`), `pbkdf2`, `scrypt`, `hkdf`/`hkdfSync`, `KeyObject`, `createPublicKey`/`createPrivateKey`, generic `sign`/`verify`, `generateKeyPair` (callback; promise through `promisify`), RSA `publicEncrypt`/`privateDecrypt`/`publicEncrypt`/`publicDecrypt` four ways, `generateKey`/`generateKeySync`, `randomFill`, `X509Certificate`, `Certificate`, `constants`, `getCipherInfo`, `getFips`/`setFips`/`setEngine`/`secureHeapUsed`, `webcrypto` and `subtle`. The 68-name export list matches node 22.23.2 exactly (`fixtures/crypto/exports.mjs`). Gaps named below |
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
| `dgram` | `createSocket('udp4'/'udp6')`, `bind`, `send`, `close`, broadcast, TTL, multicast membership; verified against a node peer both ways (`fixtures/dgram/echo.mjs` + `peer.mjs`) |
| `http2` | **added 8 Dec**: `createSecureServer`/`createServer` (h2c), `connect`, `Http2Session`/`Http2Stream` and the compat request/response objects, ALPN with `allowHTTP1`, `additionalHeaders`, trailers, `getDefaultSettings`/`getPackedSettings`/`getUnpackedSettings`. Verified against node in both directions (`fixtures/http2`). Edges named below |

Globals: `console`, `process`, `Buffer`, `URL`/`URLSearchParams`, timers,
`TextEncoder`/`TextDecoder`, `structuredClone`, `atob`/`btoa`, `fetch` behind
the `net` grant, EventTarget/Event/CustomEvent/AbortController.

## Not shipped, and what each one needs

| need | modules | today |
|---|---|---|
| SNI routing over several certificates | `tls` | absent; `tls.Server.addContext` refuses by name |
| a second isolate | `worker_threads`, `cluster` | **shipped 8 Dec**: a real OS thread per `Worker` with its own V8 isolate and its own job, structured clone both ways, `MessageChannel`/`MessagePort` (including transferred ports and `ArrayBuffer`), `workerData`, `terminate()`, `ref`/`unref`, `receiveMessageOnPort`, and `cluster.fork()` on top of it. Edges named below |
| the Node-API host | native addons (`better-sqlite3`, `sharp`) | shipped 8 Dec (`rust/src/napi`, 158 symbols); rollup's own `.node` addon loads and bundles in `fixtures/napi/rollup.mjs` |
| a second realm | `vm` | shipped 8 Dec: a real V8 context per `createContext`, `DONT_CONTEXTIFY`, `runInContext`/`runInNewContext`/`runInThisContext`, `Script`. jsdom 29 builds a window and runs `eval` on it (`fixtures/vm/jsdom.mjs`). Two edges named below |
| Node's own C++/internals | `inspector`, `v8`, `trace_events`, `diagnostics_channel`, `wasi` | the `--inspect` / `--inspect-brk` flags shipped 8 Dec (CDP over `v8::inspector`, driven by `fixtures/inspector/cdp.mjs`); the `node:inspector` module itself is absent |

`vm`'s edges: a property added to the sandbox *after* `createContext` is not a
live global of the realm until the next run copies it in (Node contextifies the
sandbox itself as a proxy), and `timeout` is the job's wall limit, not a
per-script preemption — `run_job` can kill a job, but a 5 ms cap on a 3 s job is
not something a single isolate can promise.

`worker_threads`' edges: `BroadcastChannel` throws
`unimplemented:node:worker_threads#BroadcastChannel`; `worker.getHeapSnapshot()`
throws `AetoxUnsupported`; `worker.on('error')` carries an `Error` built from the
worker's message text, so the message matches node but the `stack` and the
original class do not; `setEnvironmentData`/`getEnvironmentData` are
per-isolate rather than process-wide; `moveMessagePortToContext` returns the port
unchanged. Because `cluster` workers are threads of one process, `process.pid` is
the same in all of them and `cluster.worker.id` is the identity that differs;
matching node's pids would need `child_process.fork` plus Windows socket-handle
duplication.

`http2`'s edges: no push promises, no `session.ping()`, no `session.goaway()`;
`localSettings`/`remoteSettings` report node's defaults rather than the values
actually negotiated; `additionalHeaders` arrives with END_STREAM as a trailer
rather than as informational HEADERS mid-stream; `stream.id` reads 0 until the
driver reports it; and the `allowHTTP1` fallback is decided by ALPN alone, not by
the connection's first bytes.

`crypto`'s edges: JWK import/export is not implemented (it throws by name), so
`KeyObject.export({format:'jwk'})` works only for secret keys; RSA-PSS
signatures, AES-CTR, AES-KW, ECDH agreement, SHA-3 and Ed25519 are absent; the
Diffie-Hellman, ECDH and prime families (`checkPrime`, `generatePrime`,
`createDiffieHellman`, `createECDH`, `getDiffieHellman`, ...) throw
`AetoxUnsupported` with the name in the message rather than answering wrongly;
and `constants.defaultCipherList` is this build's own cipher list, not node's
string.

`--inspect`'s edges: it covers `run` only, not `test` or `--host`, and there is
no `SIGUSR1`; one session per process, and a new client replaces the old one;
`console.log` from the program does not reach the DevTools console, because the
native `console` writes the host's JSON directly instead of through the
inspector's console delegate.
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
`wasi`, `v8` or the `node:inspector` module does not, and the error names the
module rather than failing silently (`rust/src/loader.rs:14`).
