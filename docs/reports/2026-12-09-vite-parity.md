# vite on aetox-rt: the build finishes, the dev server serves, HMR applies

2026-12-09. Step 10 of the plan: `vite build` and `vite dev` on the real app
(`D:\Aetox\Aetox\desktop\frontend`), measured against node on the same machine.
Nothing in the app was changed; the two files the HMR proof had to touch were
restored byte for byte (sha256 below).

## Result

| # | What | Result |
|---|------|--------|
| 1 | `vite build` exits 0 and writes `dist/` | **pass** — `job.result ok:true`, "✓ built in 1m 46s" |
| 2 | `dist/` byte-identical to node's | **pass** — 375 files, sha256 per file, `verify/vite-dist.ps1` exit 0 |
| 3 | `vite dev` answers 200 | **pass** — `GET /` 200, 11,800 B |
| 4 | HMR: `.css` and `.svelte` update without a reload | **pass** — both, `__probe` survived, DOM and style changed |
| 5 | Not slower than node's build | **fail** — median 111.2 s against node's 90.6 s (+22.7 %); cause identified, below |

## The stall that cost 300 s per run

`vite build` stopped dead with ~3,700 modules being transformed, the child
esbuild idle, nothing in flight and no message. The instrumentation built for
the tickets found it in one run: the wait report counted **228 modules with
their `load` started and never parsed**, and 211 of them were `.ts` — the ones
`vite:esbuild` sends to the service. A bulk probe (`probe-esbuild-bulk.mjs`)
then stalled on the app's own `th.ts` (655,861 B) after `en.ts` (699,574 B) got
through: 126 transforms answered, the 127th never.

The bug was in `rust/src/js/node/child_process.js:62`:

```js
if (this._pending > 4 << 20) { this._dropped += data.length; return; }
this._pending += data.length;
```

`_pending` was a running total of everything the child had ever written and
nothing ever decremented it. After 4 MB of stdout — about 126 esbuild responses
— **every following chunk was dropped**. esbuild had answered; the answer was
thrown away, so the promise waiting on it never settled, and the job sat there
until `--timeout`. It was size-dependent, which is why every probe with small
files passed.

The ceiling is now what is still *buffered* (`s.readableLength`), which is the
number the comment always meant: a child that is read faithfully stays near
zero, and only a reader that has stopped hits 4 MB.

## Fixed

| file:line | what |
|---|---|
| `rust/src/js/node/child_process.js:62` | the 4 MB drop ceiling, measured on the buffered bytes instead of a total that never comes down (the build stall) |
| `rust/src/js/node/stream.js:222` | `_read(highWaterMark)`; it was called with no argument, and `readdirp`'s `_read(n)` loops `while (n > 0)`, so chokidar's directory listing never pushed and never ended (ticket 4) |
| `rust/src/js/node/stream.js:69`, `:511` | `readableLength` / `writableLength` getters — the public form of that number |
| `rust/src/js/prelude.js:542` | Buffer's whole `readUInt*`/`write*`/`readBig*`/float family; `vite dev` reads every WebSocket frame header with `readUInt16BE` and died with `data.readUInt16BE is not a function` on the first HMR message |
| `rust/src/js/node/net.js:63` | `b2s` builds its string in 8 kB blocks instead of one `+=` per byte (a 23 MB gzip input is a 23 M-piece rope) |
| `rust/src/js/node/fs.js:207` | `__aetoxIoPending`: every async file operation the runtime is waiting on, named, for the wait report |
| `rust/src/module.rs:1338-1455` | wait report prints the file operations in flight and the promises that were rejected with no handler; both drains hand bytes to V8 as one-byte strings instead of decoding UTF-8 |
| `rust/src/module.rs:1502` | the "nothing settling" clock now also resets on every delivered answer and on any microtask checkpoint that took 1 ms or more. A build still prints it once (10.8 s down from 23.7 s), so it is not a signal on its own yet |
| `rust/src/host.rs:388`, `:493` | `NetState::wait` / `IoState::wait` return at once when an event is already queued — the lost-wakeup window cost ~1 ms per service round trip |
| `rust/src/host.rs:1217` | `with_job_context`, so a V8 callback with an isolate and no scope can read a rejection's stack |
| `rust/src/host.rs:1517` | `set_promise_reject_callback` wired to the registry above |
| `rust/src/napi/async_work.rs:99` | the same lost-wakeup fix for addon completions |

New instruments, all in `fixtures/vite/`: `probe-stall.mjs` (which modules
never finish), `probe-esbuild-bulk.mjs` / `probe-esb-size.mjs` (how far the
service gets, and at what size), `probe-phases.mjs` (one line per rollup phase,
run under both runtimes), `bench-parts.mjs` and `bench-fsops.mjs` (the
primitives), `check-buffer-numbers.mjs`. `verify/vite-dist.ps1` is new: it
builds the app twice and compares every file by sha256.

## Proof

**Build and dist.**

```
pwsh verify/vite-dist.ps1
  vite-dist: node 375 files, aetox-rt 375 files
  vite-dist: all 375 files byte-identical to node's      (exit 0)
```

**Dev server and HMR** (`vite dev --port 5198 --strictPort`, `--allow-net=localhost`):

```
GET http://localhost:5198/  ->  200, 11800 bytes
02:19:59 [vite] (client) hmr update /src/styles/palette.css
02:20:17 [vite] (client) hmr update /src/App.svelte
```

In the page: `--hmr-probe-css` went from empty to `42px` and
`[data-hmr-probe="1"]` appeared in the DOM, while `window.__probe` (set before
either edit) was still there afterwards — nothing reloaded.

The two files were restored from a byte copy:

```
src/styles/palette.css  556DEE44…56FB1E60   (unchanged)
src/App.svelte          0133A563…8759465E   (unchanged)
```

## Timing, 3 runs each, dist removed before every run

| run | node | aetox-rt |
|-----|------|----------|
| 1 | 90.62 s | 111.17 s |
| 2 | 123.07 s | 113.11 s |
| 3 | 88.18 s | 106.36 s |
| **median** | **90.62 s** | **111.17 s** |

Peak isolate heap 3.26–3.31 GB of the 4 GB given.

Phase table, one pair on a quiet machine (`probe-phases.mjs`, same hooks, same
`vite.build` call):

| phase | node | aetox-rt |
|---|---|---|
| vite loaded | 0.23 s | 0.17 s |
| buildStart | 0.84 s | 0.54 s |
| 1000 modules parsed | 27.7 s | 4.9 s |
| 2000 modules parsed | 29.8 s | 44.5 s |
| buildEnd (2569 modules) | 75.4 s | 84.8 s |
| generateBundle (368 outputs) | 78.8 s | 94.5 s |
| writeBundle | 79.0 s | 95.5 s |

So the graph walk costs 9.4 s more and the output phase 6.3 s more.

## Why it is still slower

Measured on their own, under both runtimes, on this machine:

| primitive | node | aetox-rt | ratio |
|---|---|---|---|
| `gzipSync` ×213 chunks, 23 MB, level 9 | 686 ms | 1,032 ms | 1.5× |
| `esbuild.transform` minify, 22 MB in | 1,652 ms | 4,380 ms | 2.7× |
| `readFileSync` ×5,992 (67 MB) | 648 ms | 2,819 ms | 4.3× |
| `statSync` ×5,992 | 49 ms | 341 ms | 7.0× |
| `existsSync` ×5,992 | 53 ms | 274 ms | 5.2× |
| `realpathSync` ×5,992 | 255 ms | 1 ms | 0.004× |

The file primitives are the shape of the whole gap: vite's resolver calls
`statSync`/`existsSync` several times per module and rollup reads every source,
so a 4–7× penalty on ~2,600 modules and ~6,000 stats is seconds, and it lands
exactly in the graph walk. `realpathSync` shows it is not the syscall: ours is
cached and 250× faster than node's, so what costs 57 µs per `statSync` is the
work around it — path resolution and the fs grant check per call, and a
`Stats` object built through JSON. Two smaller, separate parts: our zlib at
level 9 is 1.5× slower (miniz against zlib), and every esbuild payload crosses
the JS↔Rust boundary as a latin1 string twice.

That is the next ticket, and it is a real one: a per-directory cache for the
resolved real path and the grant decision, a `Stats` built without JSON, and a
byte-array hand-over for `netWrite`/`zlib`/`zlibStreamWrite` so a payload is
copied once instead of three times.

## Other gaps found on the way

- `fs.readFileSync(p, 'utf8')` **throws** (`RangeError: Invalid code point`)
  on bytes that are not valid UTF-8; node substitutes U+FFFD. Anything that
  reads a binary file as text will fail here and not there.
- `--allow-net=localhost:5198` never matches for `listen`/`connect`: those
  compare the bare host, while `fetch` accepts host *or* host:port. A dev
  server needs `--allow-net=localhost`. The grant's meaning has not been
  changed; this is reported, not fixed.
- A promise rejected with no handler is still only *reported* in the wait
  report, not raised as `unhandledRejection`; node ends the job.
- `process._getActiveHandles()` / `_getActiveRequests()` still answer `[]`.
- The wait report's "first due in" arithmetic can go negative (`-63431 ms` in one
  build run): it measures from a progress clock that now resets. Display bug,
  but it makes the line untrustworthy until it is measured against the timer's
  own deadline.
