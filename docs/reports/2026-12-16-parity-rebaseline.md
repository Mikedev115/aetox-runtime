# Parity re-baseline — 594 files, differing 0 on the snapshot, wall 1.11× at 14 workers

15 Dec 2026 · aetox-rt 0.3.2 (`bin\aetox-rt.exe` sha256 `6adac8d8…`) · MIKEDEV, 16 logical cores, Windows
snapshot: `D:\Aetox\aetox-runtime\.aetox-rt\tmp\fe-snapshot-b99689` — a copy of
`D:\Aetox\Aetox\desktop\frontend` on 15 Dec 20:06 (HEAD `b99689ef8` plus its uncommitted files, 594 test
files; `node_modules` copied, not linked — a junction resolves outside the snapshot root and the svelte
transforms' fs grant refuses it, which is what the first attempt showed: 470 files load-failed).
`AETOX_TEST_GRANT=D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile`

## Command

```
pwsh -NoProfile -File bench\pairs.ps1 -Corpus D:\Aetox\aetox-runtime\.aetox-rt\tmp\fe-snapshot-b99689 ^
     -Workers 14 -Rounds 3 -MaxDiffering 0      # runs A and B; then -Workers 8 -Rounds 1 for C
```

`pairs.ps1` alternates one vitest window (`--maxWorkers=14`) and one aetox-rt window
(`test --workers=14 --dom=auto --timeout=180s --json --include=*.test.ts src\test`) on the same
corpus, compares file by file with `bench/parity.mjs`, and prints the medians below.
Logs: `.aetox-rt/tmp/pairs-v032-snap-14w.log` (A), `.aetox-rt/tmp/pairs-v032-snap-14w-b.log` (B),
`.aetox-rt/tmp/pairs-v032-snap-8w.log` (C); per-round `rN-parity.txt`, `rN-ours.ndjson`,
`rN-vitest.json` in `.aetox-rt/tmp/pairs/` (C overwrote round-1 files after A/B).

## Result

| run | workers × rounds | differing per round | green→red | wall vitest median | wall ours median | ratio | tree peak vitest / ours |
|---|---|---|---|---|---|---|---|
| A | 14 × 3 | 1, 0, 0 | 1, 0, 0 | 306.9 s | 337.9 s | **1.10×** | 5,474 / 6,286 MB |
| B | 14 × 3 | **0, 0, 0** | 0, 0, 0 | 290.7 s | 323.5 s | **1.11×** | 5,429 / 6,461 MB |
| C | 8 × 1 | **0** | 0 | 333.9 s | 307.3 s | **0.92×** | 4,052 / 6,381 MB |

- 594 files matched every round; `both-red` = 46 in A and B (vitest fails those files on the snapshot
  too; not parity differences), `vitest-red-we-green` = 0, `missing-in-*` = 0.
- A r1's one file: `src\test\brainSources.test.ts`, `Unable to find an element with the text:
  me/notes · GitHub` (a `findByText` 1000 ms timeout at 14 workers) — the same test
  `docs/notes/2026-12-14-parity.md` records as green alone and red in a pool. A r2/r3 and all of B
  are differing 0.
- `VERDICT ours is slower at equal workers` (exit 1) on both 14-worker runs; `VERDICT ours is not
  slower at equal workers` (exit 0) at 8 workers. `-MaxDiffering 0` passes on B and C; A exits 2 on
  the flake round.
- RAM at equal workers is **higher** than vitest: 6,461 vs 5,429 MB at 14 workers (B) and 6,381 vs
  4,052 MB at 8 (C), against the 14 Dec figure of 3,335 MB for ours (`docs/notes/2026-12-14-settings-and-the-wall.md`).
  Not investigated in this pass — recorded as open.

## What the baseline found and fixed

1. **Stale svelte cache across compiler versions** — the first attempt at the baseline (live
   worktree) showed `differing=277`, 262 of them `(void 0) is not a function`. A
   `svelte-cache-dev` entry was compiled by another svelte compiler version and called
   `$.only_child(span_6)`, which the project's `svelte@5.56.5` `svelte/internal/client` does not
   export; esbuild folded the missing export to `void 0`. The cache key was
   path/mtime/size only (same in the Go tree). Fix: `SVELTE_CACHE_FORMAT = 2` with a
   `compiler` field per entry, `transform.mjs` reports `VERSION` and answers `--version`
   for the probe (`rust/src/cli/bundle/svelte.rs`, `rust/src/cli/bundle/transform.mjs`).
   Verified: `aboutUpdate.test.ts` fails with the stale cache on disk before the fix and is
   `ok:true` after it; `aboutUpdate.test.ts` passes on the fixed binary with the old cache
   still present.
2. **`invocationCallOrder` counter** — after the cache fix the only differing file was
   `sshRoom.test.ts` (new on 15 Dec): `expected 1 < 1`. Ours kept a per-mock counter in
   `makeSpy`; `@vitest/spy/dist/index.js` uses one module-level `invocationCallCounter++`.
   Fixed in `rust/src/js/vitest.js`; `sshRoom.test.ts` passes alone (`ok:true`, 2.3 s).

## Notes

- Quiet window: the run was started with no cargo/rustc/link alive; no build ran during A/B/C.
- Caches were warm for both sides after round 1 of A (svelte dev cache in the snapshot from the
  setup attempt's recompile; vitest's own cache from its first run).
- A first setup attempt with a junction to the live `node_modules` is not usable: the svelte
  transform job only grants the snapshot root, and the junction's real path is outside it
  (`denied: fs D:\Aetox\Aetox\desktop\frontend\node_modules\svelte\src\compiler\index.js`).

## RAM — investigated 16 Dec: the esbuild sidecar has no Go memory limit

Per-process sampling of the 8-worker run (`.aetox-rt/tmp/ramdiag/`, snapshot, no grant)
peaked at 4,556 MB: esbuild 2,888 MB, the CLI 360 MB, 16 hosts ~1.3 GB. A single 8-entry
batch chunk (8 files with no `vi.mock`) peaked at 1,363 MB (esbuild 949 MB); one file at
894 MB — so the esbuild process is the gap's dominant term, not the hosts.

The Go tree ran esbuild in-process under `debug.SetMemoryLimit(400 MB)` and called
`runtime.GC()` after each chunk (`cmd/aetox-rt/main.go:758-778` at `0e08803^`); the
Rust-only port (`rust/src/cli/bundle/sidecar.rs`) starts esbuild as a child process with
no limit. `AETOX_MEMLIMIT_MB` (default 0) sets `GOMEMLIMIT` on that child
(`rust/src/cli/bundle/sidecar.rs`, `rust/src/cli/test.rs`). Measured at 8 workers:

| sidecar limit | tree peak ours | vitest peak | wall ours | vitest wall | ratio |
|---|---|---|---|---|---|
| none (default) | 6,381 MB | 4,052 MB | 307.3 s | 333.9 s | 0.92× (15 Dec) |
| `GOMEMLIMIT=400MiB` | 2,942 MB | 4,470 MB | 563.8 s | 353.1 s | 1.60× (16 Dec) |
| `GOMEMLIMIT=1024MiB` | 4,048 MB | — | 429.3 s | — | (16 Dec, ours only) |

The limit buys memory with wall (Go GC thrashing as the limit meets live heap); the
default stays unset so the 15 Dec wall numbers remain what ships. The RAM gap is open.

## Re-measure on the committed binary (16 Dec, `bin\aetox-rt.exe` sha256 `f34925c6…`)

Same command, same snapshot, quiet window (no build ran):

First runs of the day (02:20–03:11) had RobloxPlayerBeta running on ~4 cores and are
discarded: vitest 8 workers took 464 s there against 314 s in the quiet window.
The quiet window (03:20–04:15, no game, no build):

| run | workers × rounds | differing per round | green→red | wall vitest median | wall ours median | ratio | tree peak vitest / ours |
|---|---|---|---|---|---|---|---|
| D′ | 8 × 1 | 0 | 0 | 314.3 s | 344.0 s | 1.09× | 4,188 / 6,078 MB |
| E′ | 14 × 3 | 0, 0, 0 | 0, 0, 0 | 255.5 s | 329.3 s | 1.29× | 5,532 / 6,681 MB |

E′ rounds: 1.17× (282.4 / 329.3 s), 1.31× (255.5 / 334.5 s), 1.32× (222.1 / 293.0 s);
tree peaks 5,635 / 6,681, 5,532 / 6,039, 5,494 / 6,897 MB. `pairs.ps1` exits 1 on the
VERDICT (ours slower); parity is 0 differing in every round. Logs:
`.aetox-rt/tmp/pairs-v032-quiet-8w.log`, `…-quiet-14w.log`.
