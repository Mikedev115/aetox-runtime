# ADR 0004 — Memory is judged on the process tree, against vitest

- Status: accepted
- Date: 2026-12-14
- Deciders: mike, main assistant
- Replaces the "peak RSS ≤ 800 MB" criterion of the parity work
  (`docs/notes/2026-12-14-bucket-37-round3.md:18,157`).

## Context

The parity work held a corpus run to "peak RSS ≤ 800 MB", where peak RSS is
`peak_rss_mb` in our report: the resident set of the single biggest host
(`internal/tests/tests.go`, `PeakRSSMB`). Each suite host ran under a 512 MB
V8 heap.

`Settings.test.ts` could not pass under both. Measured alone
(`docs/specs/2026-12-14-proposal-parity-and-speed.md` §5):

| | vitest 4.1.12 | aetox-rt |
|---|---|---|
| result | 103 passed, 24 skipped | passed, 24 skipped |
| time | 38.87 s | 26.6 s |
| memory | biggest node process 1,946 MB working set | 1,119 MB peak at a 1024 MB heap |
| heap | Node's default, no ceiling set | killed at 512 and 640 MB, passes at 768 and 1024 MB |

So the file was red because of a limit we set ourselves, and vitest uses more
memory than we do on it. A per-host ceiling also never compared like with like:
on the full corpus of the same window, vitest's tree peaked at 5,240 MB and
ours at 2,226 MB (`docs/notes/2026-12-14-parity.md` §0.2).

## Decision

1. **The suite heap default is 1024 MB** (`internal/tests/tests.go`). An
   explicit `--max-heap` still overrides it.
2. **The memory gate is: our tree peak ≤ vitest's tree peak, measured in the same
   window** by `bench/window.ps1`, which samples the working set of each runner
   and all its descendants every 5 s in the same way. `peak_rss_mb` is still
   reported, but it no longer judges anything.

## Consequences

- One host can now reach about 1.1 GB (the one running `Settings.test.ts`).
  With 8 workers the tree has room for that: 2,226 MB against vitest's 5,240 MB.
- A runaway job is still stopped, now at 1024 MB of heap.
- The gate depends on vitest being runnable beside us. Where it is not, the gate
  does not pass on its own: `bench/window.ps1` fails when either peak is 0.
