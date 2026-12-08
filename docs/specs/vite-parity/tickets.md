# Tickets

Ordered by what unblocks the next one. Each is one session or one helper brief.

1. **A job that waits forever says what it is waiting for**
   touches: `rust/src/module.rs` (the pending table), `rust/src/host.rs` (the timeout path)
   proof: a fixture whose `await` never settles (`fixtures/vite/hang-await.mjs`) makes `--timeout=5s` print every pending operation with its name and the JS frame that queued it — today it prints nothing, because an idle isolate never runs an interrupt.
   blocked by: none

2. **The build finishes**
   touches: whatever ticket 1 names
   proof: the command in `spec.md` exits 0 and writes `dist/`. Today: ~3,700 modules transform in ~35 s, `renderStart` never arrives, the heap climbs past 2 GB and the loop keeps turning with nothing settling.
   what is ruled out: `esbuild` answers from this runtime (`fixtures/vite/probe-esbuild.mjs`: transform in 74 ms), the child pipes carry 1 MB both ways (`probe-spawn-big.mjs`) and deliver raw bytes (`probe-spawn-binary.mjs`), and the stall is the same with `minify: false` (`AETOX_BUILD_MINIFY=0`). The open child in the wait report is esbuild idling, not answering.
   next instrument: the wait report counts timers, dynamic imports, sockets/children and addon work — it does not count a JS promise whose resolver is a plugin's own `await`, which is the remaining shape. A registry of promises the runtime is waiting on (created by the loop, not by the user) is what would name it.
   blocked by: 1

3. **`fs.open`/`read`/`write`/`close`/`fstat` and the stream classes**
   touches: `rust/src/js/prelude.js:1438-1450`, `rust/src/js/nodecompat.js`
   proof: `fixtures/vite/check-streams.mjs` matches Node byte for byte on a 5 MB file, including `pipe`, `'error'` on a missing path, and `bytesRead`. Today `fs.open` throws `AetoxUnsupported` (`fixtures/vite/probe-fs-async.mjs`).
   blocked by: none

4. **chokidar reaches `ready`**
   touches: `rust/src/js/nodecompat.js`
   proof: `fixtures/vite/check-chokidar.mjs` reports add/change/unlink, as `node` already does. Today it prints nothing at all — `fs.watch` itself passes 10/10 (`check-watch.mjs`), so the gap is in what chokidar calls next.
   blocked by: 3

5. **`vite dev` serves the page**
   proof: `http://localhost:5198` returns 200 in the browser and nothing in the network log is 500. Today every static request is a 500 from `fs.createReadStream`.
   blocked by: 3

6. **HMR updates the page without a reload**
   proof: edit a `.svelte` and a `.css`, the page changes; screenshot before and after, plus the ws frame.
   blocked by: 4, 5

7. **`dist` is byte-identical to Node's**
   touches: `verify/vite-dist.ps1`
   proof: sha256 per file, exit 0.
   blocked by: 2

8. **The build is not slower than Node's**
   proof: 3 runs each, caches cleared the same way, median wall clock ≤ Node's, table in `docs/reports/`.
   blocked by: 7

9. **The modules that still throw**
   touches: `rust/src/js/nodecompat.js`
   proof: `verify/node-surface.ps1` lists them as answered. Today: `cluster`, `constants`, `dgram`, `domain`, `punycode`, `repl`. Baseline: `docs/conformance/node-surface.json` (553/1073 names).
   blocked by: none

10. **The named gaps inside modules that answer**
    proof: `verify/node-surface.ps1` shows the gap shrinking per module; the biggest today are `console` 3/25, `process` 34/72, `util` 19/49, `module` 7/30, `fs` 86/106.
    blocked by: none

11. **The gate covers it**
    touches: `verify/vite.ps1`
    proof: `pwsh verify/vite.ps1 -Build` green, with the tickets above added as `Check` lines as they land.
    blocked by: 2, 5, 6, 7
