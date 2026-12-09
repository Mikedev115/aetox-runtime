# Aetox Runtime — capability report

date: 2026-12-09 (Asia/Bangkok) · aetox-rt 0.1.0 · node v22.23.2 · bun 1.2.21 · deno 2.5.6
machine: MIKEDEV — Windows 11 + WSL Ubuntu, 16 cores

Every number below was produced by the command named beside it on this tree. Rows
carried over from an earlier measurement say so with their own date; nothing here
is an estimate.

## 1. Node builtin surface — 992 of 1,073 names

    pwsh -File verify/node-surface.ps1
    surface: 992/1073 names across 39 modules, 81 missing

The fixture is `fixtures/vite/surface.mjs`: 39 modules, the names each one exports,
run on node and on aetox-rt and diffed. The floor (`docs/conformance/node-surface.json`)
is the list this runtime already answered, so a name that disappears fails the run.

| module | have / node | module | have / node |
|---|---|---|---|
| fs | 86 / 106 | process | 34 / 72 (before 9 Dec: 34) |
| zlib | 39 / 47 | worker_threads | 18 / 20 |
| vm | 12 / 13 | util | 44 / 49 |
| module | 23 / 30 | console | 24 / 25 |

What the 81 remaining names are: `zlib`'s Zstd family (8), `worker_threads`
`postMessageToThread`/`threadName`/`isInternalThread`, `crypto` WebCrypto
extras, `http2` push/ping/goaway, `fs` promise variants, `stream` web bridges.
None of them is a module that throws on import; all of them are named refusals.

Not in the fixture at all (so not counted in the 1,073): `node:sqlite`,
`node:wasi`, `node:sea`, `node:inspector` (the flag exists, the module does not),
`node:trace_events`.

## 2. Functional parity, measured today

| area | command | result |
|---|---|---|
| fs async + streams | `node fixtures/vite/check-streams.mjs` vs `aetox-rt run --allow-fs=. …` | 10/10 lines identical (5 MB, FileHandle, ENOENT) |
| zlib / brotli | `fixtures/zlib/roundtrip.mjs` | 15/15 identical; node reads our gzip and we read node's |
| TypeScript | `aetox-rt test fixtures/strip/` | 16/16 pass — enum/namespace/parameter-property/decorator now run |
| TS error location | `aetox-rt run fixtures/ts/throws.ts` | `loc.line 3`, the line the author wrote |
| node:test | `node --test fixtures/nodetest/basic.test.mjs` vs `aetox-rt run …` | pass 9 / fail 0 / exit 0 on both; failing file exits 1 on both |
| WebSocket | `pwsh -File verify/web-platform.ps1` | both roles: aetox server + node `ws` client, node server + aetox client — text, binary, ping/pong, close 1000 |
| Web Streams / fetch | `fixtures/webstreams/fetch-stream.mjs` | 100 MB streamed: RSS +60 MB; same file buffered: +303 MB |
| vm / jsdom | `fixtures/vm/jsdom.mjs`, 3 interleaved runs | aetox 826/1085/853 ms, node 1592/1227/1175 ms (0.55–0.88×) |
| install | `aetox-rt install --frozen` on the harness frontend | 13,530 files / 1,712 dirs / 183 packages / 48 bins — equal to `npm ci`, path diff 0 |
| workspaces | `.aetox-rt/ws-demo` vs `npm install` | 9 files both, `require.resolve('b')` → `packages/b`, `npm ls` no problems |
| vite build | `pwsh -File verify/vite-dist.ps1` | 375/375 files byte-identical to node's `dist/` |
| vite dev + HMR | `verify/vite.ps1` | page 200 (11,800 B); css and `.svelte` edits land without a reload |
| gate | `bash verify/check.sh --skip-build` (WSL) | 23 passed, 0 failed, exit 0 (`.aetox-rt/logs/check-wsl-final.log`, run 2026-12-08T20:59Z) |
| gate | `pwsh -File verify/windows.ps1` | 12 passed, 0 failed — WINDOWS GATE GREEN |

## 3. Speed — four runtimes, 2026-12-07

Unchanged from `docs/reports/2026-12-07-runtimes.md`; the other three runtimes
were not re-measured today, so these rows carry that date and that binary.

| family | aetox-rt | node | bun | deno |
|---|---|---|---|---|
| startup, 1 file | 310.5 ms / 25.7 MB | 441.9 ms / 51.1 MB | **24.8 ms** / 29.5 MB | 42.5 ms / 56.1 MB |
| 154 files, one process | **2.18 s / 10.9 MB** | 61.0 s / 51.2 MB | 2.88 s / 52.9 MB | 4.59 s / 47.8 MB |
| svelte, 20 components | 25.5 s / 57.2 MB | 33.0 s / 80.2 MB | **2.44 s** / 104.5 MB | 35.8 s / 64.0 MB |
| eight at once | 556.8 ms / **30.0 MB** | 812.6 ms / 330.5 MB | **449.8 ms** / 141.1 MB | 779.6 ms / 310.9 MB |

Measured today, on the merged tree:

| job | node | aetox-rt | note |
|---|---|---|---|
| `vite build` on the frontend, median of 3 | 90.62 s | 111.17 s | **+22.7 % slower** |
| `vite build` output | — | — | 375/375 files identical |
| `npm ci` cold, 183 packages | 9.4 s | 111 s | warm: npm 10.5 s, ours 8.1 s |
| 179-package import loop | 55.4 s / ~70 MB | 110 s / peak heap 2,390 MB | completes `ok:true` at `--max-heap=2GB` |
| jsdom on `vm` | 1.255 s (median) | 1.039 s (median) | 0.83× |

## 4. What still does not meet the bar

1. **`vite build` is 22.7 % slower than node.** Measured cause, per call:
   `readFileSync` 4.3×, `statSync` 7.0×, `existsSync` 5.2×, `gzipSync` 1.5×.
   `realpathSync` is 250× *faster* than node's, so the syscall is not the cost —
   the per-call grant check, path resolution and the JSON-built `Stats` are.
   `docs/reports/2026-12-09-vite-parity.md` has the phase table.
2. **Memory per job is far above node's** on a large import graph: 2.4 GB peak
   heap against node's 70 MB. The heap limit is now a bounded soft cap (V8 is
   granted up to 1.5× the ceiling before the job is killed), which is why the
   job finishes; it is not a fix for how much the graph allocates.
3. **Cold install is 12× npm's** (111 s vs 9.4 s) — extract-and-write of 13,481
   files, not the network.
4. **Named gaps kept deliberately**: no `permessage-deflate`, no BYOB readers,
   decorators are lowered with legacy semantics (oxc 0.162 has no stage-3
   lowering), JSX uses the classic runtime, `.cts` does not pass through the
   transform, `--max-heap` overshoots up to 1.5×.
5. **Modules still absent**: `node:sqlite`, `node:wasi`, `node:sea`,
   `node:inspector` (module), `node:trace_events`, unix domain sockets,
   `dns.resolve*`, `child_process.fork`, `BroadcastChannel`, `vm.Module`,
   TLS SNI over several certificates, `zlib` Zstd.

## 5. How to reproduce

    pwsh -File verify/node-surface.ps1
    pwsh -File verify/vite-dist.ps1            # builds twice, ~4 min
    pwsh -File verify/web-platform.ps1
    pwsh -File verify/windows.ps1
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && \
      AETOX_BROWSER=<chromium> AETOX_HARNESS=<harness tree> bash verify/check.sh --skip-build'

The two environment variables are not optional in WSL: without a browser F19
fails by name, and `AETOX_HARNESS` pointing at `/mnt/d` does not finish in 900 s
(a copy on ext4 takes 29 s).
