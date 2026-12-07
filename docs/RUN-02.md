# RUN-02 — the per-file budget

The second run starts from a measured cost, not a target picked from the air.
Its subject is the one number a runtime for agents is judged on: **what one
more file costs** — the whole job, not the engine.

Everything here was measured on MIKEDEV (Windows 11, 16 cores) on 6 Dec 2026
with `verify/cost.ps1`; the raw output of the run that judged the budget is
`verify/cost-windows.txt`.

## 1. What "per-file cost" means here

A file is one job: a fresh V8 isolate in a host that stays alive. The host
already prints the phases (`AETOX_TIMING=1`, `rust/src/host.rs:497`), and the
script subtracts them into four parts:

| part | phases | what it is |
|---|---|---|
| setup | job-new + isolate + context + bridge | the isolate itself, before any code |
| env | prelude | the runtime's own surface (globals, process, console) |
| import | load + instantiate | resolve, read and compile the module graph |
| body | evaluate | the file's own top level |

`aetox-rt test` runs every file in **one** host with a fresh isolate; node is
run as **one process per file**, which is the model vitest's forks pool uses.
Same files, same cwd, same machine, same day.

## 2. The corpora — code this project did not write

| # | corpus | files | why it is in the run |
|---|---|---|---|
| A | `svelte@5.57.3` compiler source (`svelte/src/compiler`) | 227 | pure ESM, real third-party code, imports acorn, esrap, zimmerframe, magic-string — a real graph, not a fixture |
| B | the `aria-query` package | 154 | CommonJS, no imports: the **floor** — a job that does nothing but start and run |
| C | `fixtures/svelte/compile.mjs` (F13) | 1 job, 258 modules | a body-heavy job: 20 components compiled |

A and B are sorted file lists, so two runs and two machines see the same files.
A file that fails is reported and the corpus fails: a cost number from files
that did not run is not a number. Every run below passed every file of its
corpus.

## 3. The numbers

### 3.0 The per-file number this document and the bench report both cite

per file = the whole run's wall ÷ files, every row on one disk, by
`verify/bench` (`docs/reports/2026-12-07-bench-native.md`):

| corpus | disk | aetox-rt | node | bun |
|---|---|---|---|---|
| floor, 154 files | NTFS | 16.9 ms | 55.7 ms | 33.0 ms |
| floor, 154 files | ext4 | 10.4 ms | 13.1 ms | 8.1 ms |
| esm, 227 files | NTFS | 21.5 ms | 82.9 ms | 44.2 ms |
| esm, 227 files | ext4 | 11.5 ms | 23.6 ms | 14.6 ms |

The **median per job** used below is a different statistic: the middle job
inside one run, which leaves out the host's one-time startup and is what C1
and C3 gate. The 2.0 ms and 14.1 ms rows of 6–7 Dec were both "per file" by
different arithmetic on the same corpus; the table above is the one number.

### 3.1 Corpus A — eleven runs, one host per run

| measure | spread over eleven runs |
|---|---|
| wall | 5.2 – 6.6 s |
| host peak | 33 – 34 MB |
| per-file median | 9 – 12 ms |
| p90 | 18 – 25 ms |
| p99 | 136 – 190 ms |
| max | 223 – 269 ms |

Per-file phases, mean over all 227 jobs (spread over the same runs):

| part | ms | inside it |
|---|---|---|
| setup | 1.6 – 1.9 | job-new 0.3–0.4 · isolate 0.9–1.1 · context 0.3–0.4 · bridge 0.04–0.05 |
| env | 1.1 – 1.2 | prelude |
| import | 11.2 – 13.1 | load 0.5–0.6, then resolve 11.1–12.9 · read 1.6–1.9 · compile 2.2–2.6 (overlapping timers, not additive) |
| body | 0.4 | evaluate |

Modules per file: mean 14.8, max 249.

### 3.2 Corpus A — node 22.23.2, one process per file

| measure | spread over six runs |
|---|---|
| per-file median | 106 – 139 ms |
| p90 | 138 – 219 ms |
| p99 | 328 – 504 ms |
| max | 538 – 785 ms |
| peak RSS per process | median 35.9 – 36.4 MB, max 63.0 – 66.0 MB |

The ratio moves with node's noise, not aetox's: **7 – 11 % of node per file**,
and one host's 33–34 MB against one node process's 65–66 MB.

### 3.3 Corpus B — the floor (154 files, no imports)

| side | per file (median) | peak |
|---|---|---|
| aetox-rt | 3.0 ms (p90 3–4 ms) | 21–22 MB for all 154, over six standalone runs; 28 MB once inside a full `-Check` sequence |
| node | 79 – 110 ms | 38.7 – 39.2 MB worst process |

### 3.4 Corpus C — a body-heavy job (F13, 20 components, 258 modules)

| measure | four runs |
|---|---|
| total | 338 – 495 ms |
| setup + env | 3.8 – 6.2 ms |
| load + instantiate | 265 – 392 ms, of which resolve 264 – 390 ms · compile 32 – 44 ms · read 26 – 37 ms |
| body | 69 – 97 ms |
| module load against body | 3.8 – 4.0× |

### 3.5 The control that limits the claim — node in one warm process

Everything above compares against **one process per file**. node can also run
the same 227 files in **one** process, keeping its module cache (`warm.mjs`,
`.aetox-rt/tmp`):

| run | wall | node startup | per file |
|---|---|---|---|
| 227 imports in one process | 599 ms | 53 ms | **2.4 ms** |
| the same run inside `-Check` (sampled again) | 668 ms | 56 ms | **2.76 ms** |

That model gives **no isolation**: module state, globals and caches persist
from file to file. It is 3.6–4.2× cheaper per file than this runtime's 10 ms, so
the 8–11% line above is a statement about the process-per-file model and
nothing wider. What aetox-rt sells is a fresh graph per file; node sells the same thing
by paying 108 ms a file, or 2.4 ms by giving isolation up.

## 4. What the numbers say

1. **The runtime's own surface is cheap and must stay cheap.** isolate 0.9–1.1
   ms, context 0.3–0.4 ms, prelude 1.1–1.2 ms — a file costs 2.7–3.1 ms before
   anything is read. This is the number a DOM environment will be charged
   against.
2. **The cost is loading, and the timer used to hide that.** Until 7 Dec the
   `resolve` timer wrapped `load_one` as well as the walk, so "resolve 11.1–12.9
   ms" was really read + strip + compile of every module. Timed apart
   (`rust/src/module.rs`, `resolve_cb`), the walk is **0.3 ms a file** with the
   resolve cache on and loading is the rest: compile 2.2–2.6 ms, read 1.6–1.9
   ms. The earlier code-cache attempt failed because it attacked compile; the
   thing that was actually repeatable across files was the walk, and that is
   what the cache now removes.
3. **Resolution is paid again for every file.** The metadata memo is cleared
   at job start (`rust/src/loader.rs:100-114`, `rust/src/host.rs:509`) so one
   job never trusts the job before it. Correctness aside, 227 files re-stat
   the same `node_modules` chain 227 times.
4. **The win over node is the process model, so far.** node pays 106–139 ms per
   file because each file is a new process; aetox pays 9–12 ms because the host
   is already running. Nothing here shows the module graph being shared — it is
   not, yet.
5. **Against a warm node process the runtime is behind, and only isolation
   explains why.** node imports the same 227 files for 2.4 ms a file with its
   module cache kept (§3.5). The price of isolation is, today, the whole gap
   between 2.4 and 10 ms — resolve is paid again for every file, and no compile
   result survives a job.

## 5. The budget

Hold lines — a capability that breaks one of these is not done, whatever it
adds. Limits sit above the whole measured spread, not above its best run:
a gate that flakes on its own noise teaches nobody anything.

| # | line | today | limit |
|---|---|---|---|
| C1 | corpus A per-file median / p90 | 9–12 / 18–25 ms | **≤ 15 / ≤ 30 ms** |
| C2 | corpus A host peak (one host, 227 files) | 33–34 MB | **≤ 40 MB** — under one node process (65–66 MB) |
| C3 | corpus B per-file median, host peak | 3.0 ms, 21–22 MB (28 once) | **≤ 4 ms, ≤ 32 MB** |
| C4 | env (prelude) per file | 1.1–1.2 ms | **≤ 5 ms** — the room a DOM environment may take |
| C5 | every file in A and B passes | 227/227, 154/154 | **all** — a cost number from a failing corpus is not a number |

Target lines — the base getting better, not merely cheaper than node:

| # | line | today | target |
|---|---|---|---|
| T1 | corpus A resolve per file | **0.3 ms** (7 Dec, resolve cache on) | **≤ 3 ms** — met; the per-file median it was meant to pull to ≤ 6 ms is 10.0 ms, because resolve was never the larger half |
| T2 | corpus A per-file median against node process-per-file | 7–11% | **≤ 10%** |
| T4 | corpus A per-file median against node warm (no isolation) | 3.6–4.2× | **≤ 2×** — isolation without the isolation price |
| T3 | corpus C module load against body | 3.7–4.0× | **≤ 2×** (module load ≤ 155–195 ms for a 77–97 ms body) |

T1 is the one that changes the shape: a resolve cache that survives across
jobs — keyed by the store, the importer and the grants — turns the second file
that imports the same module into a map lookup. It is the cheapest version of
the "share the graph between isolates" idea, and it is measured by the same
command as everything else here.

## 6. Not measured yet — named so nobody assumes it

- **WSL.** On `/mnt/d` (9p) the same 249-module file resolved in 15.6 s, ~50×
  slower than Windows; the reference build is WSL, so the corpus has to be
  measured on a native Linux path before any Linux number is quoted.
- **A DOM environment.** There is none; C4 reserves 5 ms per file for it.
- **Parallel isolates.** Slice 1 runs jobs sequentially; `--workers` is
  recorded, not obeyed. A parallel host changes C2 and nothing else here.
- **A vitest-compatible suite.** The report's 5,553-file baseline (4,236 MB,
  401 s at 4 forks) still needs the compat layer before the two can be put in
  one table.
- **The caches Node keeps and this runtime drops.** Node parses a package.json
  once per realm and keeps it (`src/node_modules.cc`, `GetPackageJSON`), keeps
  a resolve cache and a load cache per loader (`lib/internal/modules/esm/loader.js`),
  and caches realpaths (`lib/internal/modules/cjs/loader.js`, `toRealPath`).
  Here the metadata memo is cleared at job start (`rust/src/host.rs:509`) and
  every module read canonicalises its path for the permission gate
  (`rust/src/host.rs:254`, `377`) with no cache. Part of the 11 ms is this
  choice, not the filesystem.
- **A compile cache that survives a run.** Node's is on disk
  (`lib/internal/modules/helpers.js`, `enableCompileCache`; `NODE_COMPILE_CACHE`
  in v22.8+). The in-memory cache tried here was removed because it cost more
  reads than it saved (`verify/numbers-windows.txt:128-130`); nobody has tried
  the on-disk form, whose payoff is across runs, not inside one.
- **A no-isolation mode.** `node --test` takes `isolation: 'process' | 'none'`
  (`lib/internal/test_runner/runner.js`) and Bun runs every file in one shared
  global by default (`bun.com/docs/test`). This runtime only has the fresh
  isolate, so the 2.4 ms warm-node line has no counterpart here yet.
- **Coverage and source maps.** There is no instrumentation and no
  `sourceMappingURL` handling in `rust/src`; real suites run with coverage and
  need stack traces mapped through the TypeScript strip. Neither is in any
  number above.
- **Concurrency.** Every number here is serial (`internal/runner/discover.go:77`);
  the 4,236 MB / 246 s baseline was measured at 4–14 workers.
- **Cold disk, and a second module system.** All numbers are warm; corpus A is
  ESM only, and no corpus mixes CJS and ESM in one graph.

## 7. How to re-run

    pwsh -File verify/cost.ps1            # corpus A, 2 runs, writes verify/cost-windows.txt
    pwsh -File verify/cost.ps1 -Check     # + floor corpus, + F13, then C1-C5/T1-T3; exit 1 on a BREAK

`-Check` is the budget made executable: one `PASS`/`BREAK` line per criterion
and a non-zero exit when a hold line breaks. Targets are printed with today's
number and never fail the run. The corpus paths default to the harness
frontend's packages on this machine; `-Corpus` and `-Floor` take any directory
of `.js`/`.mjs`/`.ts` files that run on their own.
