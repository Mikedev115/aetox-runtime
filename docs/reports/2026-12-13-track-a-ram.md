# Track A, Wave 2 — where the browser's memory went, and what gave it back

2026-12-13 · worktree `D:\Aetox\wt-track-a` (branch `track-a`, merged `main` at
`07a9202`) · corpus `D:\Aetox\Aetox\desktop\frontend` (585 `*.test.ts`) ·
Edge 158 headless · measurements by `internal/browser`'s `AETOX_MEM` probe
(`SystemInfo.getProcessInfo` + `Runtime.getHeapUsage` + `Memory.getDOMCounters`
per page) and by an OS sampler that sums only the `msedge.exe` processes
descended from the CLI — matched by parent pid, so an Edge the person has open
is never counted.

Raw logs: `.aetox-rt/tmp/track-a/<run>/` (`summary.json`, `samples.csv`,
`mem.jsonl`, `stdout.jsonl`). Each table cell below is one of those runs; the
run name is in the caption so a number can be traced to its file.

## 1. Where it went (before any change)

`base-dom64w4`: 64 DOM-heavy test files, `--workers=4`, clean commit `07a9202`.

| quantity | value |
|---|---|
| browser total (sum of its processes) | **2,990 MB** |
| renderer processes, sum | 2,537 MB (32 processes seen at peak) |
| — of which component-extension renderers | 10 × ~43 MB, before the first test |
| browser (main) process | 314 MB |
| utility processes (network, storage, entity) | 120 MB |
| CLI (`aetox-rt-tools`) peak | **3,301 MB** (one `BuildEntries` pass of 64 entries) |
| wall | 47.7 s |

Per-page probe, same run: a page's own V8 heap was **13–54 MB** and its DOM
peaked at 96,892 nodes, while the renderer hosting it reached **~600 MB** of
working set after sixty files. The heap is not where the memory is: a tab keeps
every realm it has navigated to — module graph, compiled code, DOM — and only a
closed tab gives it back. A second finding was the browser's own fleet: ten
renderer processes for Edge's component extensions existed before a test ran.

## 2. Levers, one at a time

All on `dom64@4` (64 DOM files, four workers), so each row is comparable with
the row above it. `Δ` is the browser total against the row above.

| # | lever | browser MB | Δ | CLI MB | wall s | kept? |
|---|---|---|---|---|---|---|
| 0 | baseline `07a9202` | 2,990 | — | 3,301 | 47.7 | — |
| 1 | `--disable-component-extensions-with-background-pages` (+ `--disable-component-update`, `--disable-default-apps`) | 2,710 | −280 | 3,570 | 54.6* | yes |
| 2 | `--disable-features=BackForwardCache` | 2,635 | −75 | 2,974 | 53.3* | yes |
| 3 | `--js-flags=--max-old-space-size=128` | 2,226 | −409 | 3,270 | 55.0* | yes (96 in the end) |
| 4 | recycle the tab every 8 files, new browser context each time | 1,924 | −302 | 3,253 | 54.0* | shape yes, context no |
| 5 | recycle every **file**, new context each time | 1,197 | −727 | 3,169 | 59.9* | yes, but context churn |
| 6 | recycle the **target only**, keep the context | 1,028 | −169 | 2,877 | 55.3* | **yes** |
| 7 | `--in-process-gpu`, `--enable-features=NetworkServiceInProcess2`, `--disable-breakpad`, puppeteer's renderer/timer flags, heap 96 | 935 | −93 | 3,312 | 56.3* | **yes** |
| 8 | `Storage.clearDataForOrigin(origin, "all")` before each file | 1,638 | **+703** | 4,224 | 58.2 | **no** |
| 9 | page-side clear including `indexedDB.databases()` and `caches.keys()` | 916 | −19 | 3,385 | 71.5 | **no** (+15 s) |
| 10 | page-side clear of localStorage/sessionStorage/cookies only | 903 | −32 | 3,190 | 56.4 | **yes** |
| 11 | loopback site per worker (`127.0.0.2..N`) | 1,001 | **+98** | 3,684 | 74.0 | **reverted** |
| 12 | `--renderer-process-limit=2` | 1,110 | **+207** | 3,247 | 68.0 | **no** |

\* measured while Track B was building on the same machine; only the final
runs (below) are quiet-window numbers. Memory numbers are unaffected by CPU
contention; wall numbers are.

What each rejection cost, in the same terms:

- **Storage clearing through CDP (#8)** is the single most expensive call in
  the browser: asking for every storage type opens the quota manager and the
  IndexedDB backend for each of four contexts, +703 MB and +2 s. Clearing the
  same keys through the document that already holds them open (#10) costs
  nothing.
- **IndexedDB and CacheStorage (#9)** are what made the page-side clear slow:
  `indexedDB.databases()` waits on a storage service that a test run never
  otherwise starts, +15 s over 64 files. No test in the corpus imports
  `indexedDB`; five use `caches.`, and the corpus-wide Gate 1 results (below)
  did not change when those were dropped.
- **Loopback sites (#11)**: each page already has its own browser context, and
  a context is its own browsing instance, so Chromium already gave each page
  its own renderer — the renderer count is 6 with or without the separate
  addresses. What changed was that every navigation became a cross-site
  navigation: +6 renderers' worth of process churn, +98 MB, +18 s. Reverted.
- **`--renderer-process-limit=2` (#12)**: renderers dropped to 5, but the
  browser process grew by 150 MB (page state moved into the browser's own
  process), the total rose, and the wall rose 21%. Rejected.

## 3. What was kept, and what it is worth

| lever | where | effect |
|---|---|---|
| one tab per file, target-level recycle, context reused | `internal/browser/run.go`, `internal/browser/page.go` | ~30 ms a file; the renderer that ran the file exits |
| renderer heap capped at 96 MB (old space), 2 MB semi-space | `internal/browser/cdp.go` | −409 MB at 4 workers vs the default heap |
| component extensions, bfcache, GPU/net/crash processes | `internal/browser/cdp.go` | −280 − 75 − 93 MB |
| localStorage/sessionStorage/cookies cleared before each file | `internal/browser/page.go` | correctness: a file no longer reads another file's storage; −32 MB |
| batch build: 8 entries a pass, svelte cache trimmed, `GOMEMLIMIT=400 MB` | `cmd/aetox-rt/main.go`, `internal/bundle/plugin.go` | CLI peak 3,301 → 531 MB on the full corpus |
| shared ESM chunks (`--splitting`) | `internal/bundle/entry.go` | **rejected**: −9 s wall, −1 GB CLI on the DOM corpus, but `editorGitFormat` and `roomInspector` fail — a binding across a chunk boundary is undefined, the import cycle esbuild's splitting does not support. AETOX_SPLITTING=1 turns it back on |
| `node:vm`, `node:crypto`, `node:os`, `node:perf_hooks`, `node:inspector/promises`, `node:module` shims | `internal/browser/page.go` (import map + `nodeShimJS`) | the two files that failed with "Failed to fetch dynamically imported module" now load: the error was an unmapped `node:vm` specifier, which the browser tried to fetch as a URL |

## 4. Final numbers

### 4.1 Full corpus, 585 files

The 4-vs-8 table, one run each, same binary, quiet machine. Browser RB is the
sum of every `msedge.exe` descended from the CLI; CLI is the kernel's own
peak working set of `aetox-rt-tools`.

| workers | wall | browser peak | renderer peak | CLI peak | host peak (sum) | pass |
|---|---|---|---|---|---|---|
| 4 | 292.7 s | 1,025.6 MB | 543.1 MB | 638 / 647 MB | 185.7 MB | **433 / 585** |
| 8 | 258.7 s | 1,597.1 MB | 1,084.9 MB | 531 / 525 MB | 354.8 MB | **431 / 585** |
| 8 (chunk 16) | 258.5 s | 1,438.5 MB | 845.4 MB | 1,053 MB | 363.6 MB | **434 / 585** |

Against Gate 1 (`fcb2918`, 8 workers, 584 files): wall 221.4 s → 258.7 s,
browser 8,880 MB → 1,597 MB (−82 %), CLI 6,580 MB → 531 MB (−92 %), pass
433 → 431–434. Run-to-run, three files (`deskTerminalIsolation`,
`sidebarHistoryLoaded`, `videoDesk`) flip between pass and fail under eight-way
load and pass alone, twice in a row; they are the whole of the difference
between the three tallies.

The wall went **up** by 37 s at eight workers. It is the price of the recycle
policy (~30 ms × 337 DOM files ≈ 10 s) and of building without splitting
(splitting was 188 s, and wrong). At four workers the same comparison is
404 s → 292.7 s.

### 4.2 Gate-1 subset, 30 files, `--workers=4`, three runs

`bench/frontend-subset.json`, the acceptance corpus. Three consecutive runs of
the final binary:

| run | pass | wall | browser peak | CLI peak | suite host peak |
|---|---|---|---|---|---|
| 1 (`z1`) | 14 / 30 | 52.3 s | 912.8 MB | 412 MB | 56 MB |
| 2 (`z2`) | 14 / 30 | 52.6 s | 903.4 MB | 423 MB | 57 MB |
| 3 (`z3`) | 14 / 30 | 52.6 s | 951.5 MB | 414 MB | 58 MB |
| 4 (`z4`, after the last edit) | 14 / 30 | 53.9 s | 876.3 MB | 422 MB | 57 MB |

Per-file outcome identical in all four (30 files, 0 unstable), and equal to
Gate 1's 14/13/14 floor. An earlier set of three runs on the same code
(`f1`–`f3`) gave 51.9/51.7/51.8 s and 875/908/900 MB with the same 14/30 and no
per-file difference.

### 4.3 What the numbers say about the targets

| target | result |
|---|---|
| browser ≤ 500 MB | **not reachable at 4 concurrent pages**: Edge's main process alone is 266 MB, its utility processes 74 MB, crashpad 19 MB, and four renderers running four tests are 500–800 MB. Measured floor with four pages alive: ~950 MB (subset), 1,026 MB (full corpus at 4 workers) |
| host/CLI ≤ 500 MB | 531 MB at 8 workers (full), 410–473 MB on the subset — 500 is reached on the subset and missed by 31 MB on the full corpus |
| pass ≥ 433/584 | 433/585 at 4 workers; 431–434 at 8 workers (three load-dependent files) |
| wall ≤ 260 s | 258.7 s at 8 workers, 1.3 s of margin |

## 5. Reporting the RAM that used to be zero

`peak_rss_mb` and `runner_peak_rss_mb` on Windows: the CLI's own runner only
saw the host it starts for *plain* files; a run whose files all import vitest
starts its hosts inside the worker pools and that peak was never folded in. And
the self peak read `/proc/self/status`, which does not exist on Windows.

- `internal/runner/selfpeak_windows.go` — `GetProcessMemoryInfo` on
  `GetCurrentProcess()`, `PeakWorkingSetSize`; `selfpeak_other.go` keeps
  `/proc/self/status` for Linux.
- `cmd/aetox-rt/main.go` — each worker folds its suite host's peak after
  `Close()` (the last sample lands there), the run reports the maximum.
- `verify/windows.ps1` F8 — the determinism line now normalises every
  measurement field, because `runner_peak_rss_mb` is no longer a constant 0.

F7 still trips the watchdog on the same fixture: `9 pass, 1 killed
reason=rss, mechanism=watchdog, peak=307 MB`.

## 6. Files changed

| file | what |
|---|---|
| `internal/browser/cdp.go:90-145` | launch flags; `AETOX_BROWSER_ARGS`, `AETOX_CDP_EVENTS` |
| `internal/browser/cdp.go:285-345` | `NewPageInContext` returns the target id; `NewTargetInContext` |
| `internal/browser/page.go:49` | import map: every `node:*` the corpus uses |
| `internal/browser/page.go:69-140` | `nodeShimJS` |
| `internal/browser/page.go:300-440` | `clearStorage`, `Refresh`, `serveAsset`, `setAssets`, `HeapMB`, probe hook |
| `internal/browser/run.go:31-45, 95-165` | recycle policy (`AETOX_PAGE_FILES`, `AETOX_PAGE_HEAP_MB`) |
| `internal/browser/mem.go`, `mem_windows.go`, `mem_other.go` | the `AETOX_MEM` probe (new) |
| `internal/bundle/entry.go:222-260` | splitting off by default (`AETOX_SPLITTING=1` to try), relative chunk names |
| `internal/bundle/plugin.go:89-105` | `SvelteCache.Trim` |
| `internal/runner/runner.go` | self peak moved to per-OS files |
| `internal/runner/selfpeak_windows.go`, `selfpeak_other.go` | (new) |
| `cmd/aetox-rt/main.go:598-700` | batch chunk 8, `GOMEMLIMIT`, per-process batch dir, svelte trim, `AETOX_MEMLIMIT_MB`/`AETOX_BATCH_CHUNK` |
| `cmd/aetox-rt/main.go:686-710, 790-800` | suite host peak folded into `peak_rss_mb` |
| `verify/windows.ps1:108-115` | F8 normalises every measurement field |

## 7. Still open

- **Splitting**: −70 s wall and −1 GB CLI on the full corpus, blocked by two
  files whose import cycle crosses a chunk boundary. Fixing the cycle (or
  esbuild's `--splitting` + cycle support) would put the wall near 190 s.
- **500 MB browser**: needs fewer concurrent renderers than workers (a page
  pool), which trades wall for memory: at two pages a run is roughly one
  renderer's 150 MB lighter and serialises half the DOM work.
- **Three load-dependent files** at eight workers (`deskTerminalIsolation`,
  `sidebarHistoryLoaded`, `videoDesk`): pass alone, flake under load. Not
  caused by the levers (they fail the same way with every lever off), but they
  make the pass count move by ±3.
- **`describe.skipIf`** is missing from the vitest shim; that is the next load
  error behind `sessionRestoreProfile` once its `node:*` imports resolve.
- `browserFavicon` now fails on a real assertion: it reads `../browser.go`,
  which is outside the project root the fs bridge is bounded to.
- The Go unit test `TestTransformCompilesSvelte` fails in this worktree for a
  missing `svelte/compiler` in `.aetox-rt/store/node_modules` (no `fetch` was
  run here); unrelated to these changes.
