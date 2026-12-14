# B1 — a test build is vitest's test build: dev compile, its env, and its walk between tests

2026-12-14 · branch `b1-dev-compile` (from `2e8187d`) · corpus `D:\Aetox\Aetox\desktop\frontend`
(read and run only) · proposal `docs/specs/2026-12-14-proposal-parity-and-speed.md` §3

Round 3 left seven files and named the timing family: vitest compiles svelte in dev
mode, and dev mode turned three files green and two red. This round found what the
two red files were telling us. It was not one hop but three separate differences,
each one a thing vitest does that our test build did not:

| # | what vitest does | ours before | where |
|---|---|---|---|
| 1 | compiles svelte with `dev: true` and resolves the `development` export condition | production compile, no condition | `internal/bundle/plugin.go` `NewTestSvelteCache`, `loaders.go` |
| 2 | hands the bundle `import.meta.env.MODE === 'test'`, `DEV: true`, `NODE_ENV === 'test'` | the production defines (`MODE: 'production'`) | `internal/bundle/bundle.go` `testDefines` |
| 3 | runs tests and describes in declaration order, afterEach newest first, and walks ~37 microtasks from one test to the next | tests of a suite before its child suites, afterEach in registration order, ~4 microtasks | `rust/src/js/vitest.js` run loop |

## 0. Result

Full corpus, 592 files, `--workers=8 --dom=auto`, against the vitest run of
`bench/window.ps1` at 16:00 today (`.aetox-rt/tmp/window/vitest.json`):

| | before (window, `2e8187d`'s binary) | **after (this branch)** |
|---|--:|--:|
| passed / failed | 543 / 49 | **547 / 45** |
| same | 543 | **547** |
| vitest-green-we-red | 7 | **3** |
| vitest-red-we-green | 0 | **0** |
| wall (`wall_ms`) | 255.9 s (`parity.md` §0.2) | **245.3 s** |
| host peak | 723 MB | 1,064 MB (Settings at the 1024 MB heap, ADR 0004) |

Of the seven, **six are green**: memoryPage, jobsTab, capabilityLoad, teamModels,
deskIsolation, Settings — and deckPick and teamSettings, the two that dev mode alone
turned red in round 3, stay green. The three left in this run:

| file | in the corpus | alone, this branch | alone, `2e8187d` |
|---|---|---|---|
| explorerViews | `expected "list" to be "icons"` | red | red — B4, not this branch |
| Settings | `killed (timeout)` at 120 s | **green**, 2/2, ~17 s | green, 2/2 |
| brainSources | `findByText` timeout | **green**, 2/2 | green, 2/2 |

Settings and brainSources fail only under the corpus's load, with either binary;
Settings was `killed (timeout)` in the 16:00 window run of the main checkout's binary
too. Under A1's pipeline the files with a `vi.mock` (Settings is one) go out first,
while the batch build runs beside them — that is where to look next, not here.

Gate: `verify/windows.ps1` in the worktree, F2–F25 and F27–F29 PASS in one run, F26
PASS on its own (`-Only F26`, after copying `.tools\deno`, which a fresh worktree
lacks) — 17/17. `go test ./internal/bundle/ ./internal/tests/` green.


## 1. Dev compile, in its own cache

`compile({ dev: true })` is what vite-plugin-svelte does in every build that is not
production, and vitest's mode `test` is not. Round 3 §2 measured that the dev output's
`$.track_reactivity_loss` wrapper is one microtask per `await`.

The one trap: the svelte disk cache is keyed by path, mtime and size
(`plugin.go` `diskFile`/`readDiskAt`). A dev compile and a production compile of the
same component would answer for each other — across processes, and across binaries
that predate the flag (the main checkout's binary was running a corpus at the same
time as this work). So the test cache writes `.aetox-rt/svelte-cache-dev`, never
`svelte-cache`. Measured: after the first dev run the corpus held `svelte-cache` 412
entries (untouched) and `svelte-cache-dev` 237.

`AETOX_SVELTE_DEV=0` gives a test run the production compile back, for an A/B.
Unit tests: `internal/bundle/devcompile_test.go`.

## 2. `import.meta.env` of a test

Three components of the frontend keep a session cache and turn it off under test:

```
src/lib/TeamSettings.svelte:7   const cacheOn = import.meta.env.MODE !== 'test'
src/lib/Settings.svelte:35      const rosterCacheOn = import.meta.env.MODE !== 'test'
src/lib/HandsTree.svelte:6      const cacheOn = import.meta.env.MODE !== 'test'
```

Our test bundle carried the production defines, so each cache stayed on and a test
opened on the board the previous test had loaded. teamSettings, probed at the failing
assertion (`.aetox-rt/tmp/probe4/teamSet.test.ts`):

| moment | vitest | ours (before) |
|---|---|---|
| right after `render()` | no team drawn | ทีมคอนเทนต์, ทีมยิงแอด (the previous test's), chips enabled |
| `waitFor` returns | ทีมว่าง, chips disabled | still the previous test's |
| +50 ms | ทีมว่าง | ทีมว่าง |

`teamModels` ("the roster draws `writer` one paint late", round 3 §1) is the Settings
roster cache: green with the test defines.

## 3. The walk between two tests

A probe starts one `queueMicrotask` chain at the end of a test body and records the
counter at the next afterEach, the next beforeEach and the next body
(`.aetox-rt/tmp/probe4/hops*.test.ts`):

| probe | mark | vitest 4.1.12 | ours before | ours after |
|---|---|--:|--:|--:|
| 1 beforeEach, 1 afterEach | afterEach | 10 | 3 | **10** |
| | next beforeEach | 37 | 4 | **37** |
| | next body | 45 | 6 | **45** |
| 3 beforeEach, 3 afterEach | afterEach | 26 | 3 | **26** |
| | next beforeEach | 67 | 8 | **67** |
| | next body | 75 | 10 | **75** |
| test in a nested describe, then a test after it | next beforeEach | 38 | — (ran first) | **38** |
| | next body | 46 | — | **46** |

No macrotask lies between two tests in either runner (a `setTimeout(0)` set at the end
of the first body had not fired by the second body in both). A promise a test leaves
running keeps settling across this walk, so its length decides what the next test
starts from — deckPick's `pendingImages` held the previous test's `deck-marks.png`.

The probe also showed two order differences, both fixed:

- **Declaration order.** The loop ran a suite's own tests and then its child suites,
  so a root-level test declared after a describe ran before it. vitest runs tasks in
  the order the file declared them. This is deskIsolation's cause (found
  independently in `725e296`).
- **afterEach order.** `sequence.hooks` is `'stack'` by default
  (`@vitest/runner` `getSuiteHooks`): afterEach and afterAll of one suite run newest
  first. Ours ran them in registration order.

And one missing feature: a beforeEach that returns a function has it called after
afterEach (`callCleanupHooks`); ours dropped the return value.

The walk itself is not vitest's code — `runTest` awaits fifteen steps through trace
wrappers and `limitMaxConcurrency` — so the loop pays the difference in plain
microtasks at five places, calibrated against the table above:

| place | microtasks |
|---|--:|
| before each hook call | 5 |
| test body end → first afterEach | 1 (inline) |
| end of a test → next task | 18 |
| last beforeEach → body | 5 |
| leaving a nested describe | 6 |

`AETOX_VITEST_HOPS=hook,between,toBody,suiteExit,afterBody` overrides them for a
re-measurement.

## 4. What is left

- **explorerViews**: a second module instance after `vi.resetModules` (proposal §6, B4).
- **Settings / brainSources under load**: both green alone; red only in a full
  8-worker run (§0).

## 5. Commands

```
cd D:\Aetox\Aetox\desktop\frontend
$env:AETOX_TEST_GRANT='D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'
D:\Aetox\wt-b1\bin\aetox-rt-tools.exe test --workers=8 --dom=auto --json --include=*.test.ts src\test
node D:\Aetox\aetox-runtime\bench\parity.mjs --ours=<ndjson> --vitest=D:\Aetox\aetox-runtime\.aetox-rt\tmp\window\vitest.json
```
