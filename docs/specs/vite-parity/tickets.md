# Tickets

Ordered by what unblocks the next one. Each is one session or one helper brief.
State as of 2026-12-09 (`docs/reports/2026-12-09-vite-parity.md` has the numbers).

## Done

1. ~~**A job that waits forever says what it is waiting for**~~ — done.
   The report now names the file operations in flight (with the path each was
   given) and the promises that were rejected with no handler. Its clock resets
   on every delivered event and on any microtask checkpoint that took time, but
   a healthy build still prints it once (10.8 s), so it is not a signal on its
   own until the timer line is measured against the timer's own deadline
   (that arithmetic can go negative today).
   proof: `fixtures/vite/hang-await.mjs` under `--timeout=15s`.

2. ~~**The build finishes**~~ — done. It was `child_process._ne` dropping all
   child output after a cumulative 4 MB (`rust/src/js/node/child_process.js`),
   which is every esbuild response after the 126th. proof: the command in
   `spec.md` exits 0; 375 files in `dist/`.

3. ~~**`fs.open`/`read`/`write`/`close`/`fstat` and the stream classes**~~ — done.

4. ~~**chokidar reaches `ready`**~~ — done. `Readable._read` was called with no
   argument and `readdirp`'s `_read(n)` loops `while (n > 0)`, so a directory
   listing never pushed and never ended. proof: `fixtures/vite/check-chokidar.mjs`
   reports add/change/unlink.

5. ~~**`vite dev` serves the page**~~ — done. `GET /` is 200, 11,800 bytes.
   Needs `--allow-net=localhost` (see 13).

6. ~~**HMR updates the page without a reload**~~ — done, `.css` and `.svelte`,
   `hmr update` in the dev log, `window.__probe` surviving. It needed Buffer's
   `readUInt16BE` family (`rust/src/js/prelude.js`), which vite reads every
   frame header with.

7. ~~**`dist` is byte-identical to Node's**~~ — done. `verify/vite-dist.ps1`,
   sha256 per file, 375/375, exit 0.

## Open

8. **The build is not slower than Node's** — 111.2 s against node's 90.6 s
   (median of 3, `fixtures/vite/bench2.csv`). The graph walk costs 9.4 s more
   and the output phase 6.3 s more. Measured causes, in order:
   `readFileSync` 4.3× node's, `statSync` 7.0×, `existsSync` 5.2× (the fs grant
   check and path resolution per call, a `Stats` built through JSON), `gzipSync`
   1.5× (miniz against zlib), and every esbuild payload crossing the JS↔Rust
   boundary as a latin1 string twice.
   next: a per-directory cache of the resolved real path and the grant answer,
   a `Stats` without JSON, and byte-array hand-over for `netWrite`/`zlib`.
   proof: `verify/vite-dist.ps1` timing line, or `bench2.csv` again.

9. **The modules that still throw** — unchanged. `cluster`, `constants`,
   `dgram`, `domain`, `punycode`, `repl`. Baseline:
   `docs/conformance/node-surface.json` (553/1073 names).

10. **The named gaps inside modules that answer** — `Buffer` now has the whole
    numeric family; `readFileSync(p, 'utf8')` still *throws* on bytes that are
    not valid UTF-8 where node substitutes U+FFFD; `process._getActiveHandles`
    still answers `[]`; an unhandled rejection is reported but not raised as
    `unhandledRejection` (node ends the job).

11. **The gate covers it** — `verify/vite-dist.ps1` is new; `verify/vite.ps1`
    has not been re-run with `-Build` since the fix, and the tickets above are
    not yet `Check` lines in it.

12. **`--allow-net=host:port` never matches** — `listen`/`connect` compare the
    bare host while `fetch` accepts host or host:port, so
    `--allow-net=localhost:5198` is a grant that silently never applies. The
    dev server needs `--allow-net=localhost`. Owner's call whether a port may
    appear in a net grant.
