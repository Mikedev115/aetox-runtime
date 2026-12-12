# What did not pass, and what could not be done — 2026-12-12

One session, two repos: `D:\Aetox\aetox-runtime` (branch `main` @ `90e3ab0`) and the Aetox project its
frontend lives in (`D:\Aetox\Aetox`). Nothing in Aetox was changed. This is the failure ledger only;
what passed is not listed.

## 1. The runtime's own gate

| # | does not pass | evidence | state |
|---|---|---|---|
| 1.1 | **F25 `S1.json-identity` — 0/12 files** on `verify/windows.ps1`, so the gate is RED (`WINDOWS GATE RED: 1 line(s) failed`). | `.aetox-rt\overnight\S\aetox-rt-tools.exe` starts with `7F 45` — a Linux ELF sitting where Windows expects a PE, so the reference binary cannot run at all: `This version of %1 is not compatible with the version of Windows you're running (os error 216)`. | not fixed — needs a decision |
| 1.2 | The same line stays red even with a working reference, because the comparison measures the version string. | `verify/stdio.ps1:208` normalises `"ms"` and `"peak_heap_mb"` only. With the PE tools binary from `.aetox-rt\overnight\T`, **12/12 files are byte-identical once `"runtime"` is normalised too** (`.aetox-rt\tmp\f25check.ps1`); without that, 0/12. The one differing value is `"runtime":"aetox-rt 0.1.0"` vs `"0.2.0"`. | proves the event shape did not move; the test cannot pass across a version bump |
| 1.3 | A broken reference is reported as "0/12 differ", never as "the reference cannot run". | same run as 1.1: the case compares against an error message instead of JSON, and the line reads like a runtime difference. | not fixed |

F26 and F27 are **not** in this list any more: the first gate run skipped them (another project's
`go test` was alive, `BuilderProcesses` at `verify/windows.ps1:30-37`), and the quiet re-run measured
both PASS — startup `aetox-rt/node 0.41` and `0.33`, `aetox-rt/bun 1.18` and `1.20`; ai-smoke printed
the same 5 lines on node, aetox-rt and bun.

Also missing, and it cost time: `verify/windows.ps1` has no switch to re-run one line, so closing a
skipped measure means the whole gate again (~5–12 min).

## 2. The Aetox frontend on the runtime

| # | does not pass / cannot be done | evidence | state |
|---|---|---|---|
| 2.1 | **One test file fails under `aetox-rt test`**: `src/test/account.test.ts` 0/1 in 53.7 s, where `vitest run` is 5/5 in 21.1 s. | `Found multiple elements with the text: เข้าสู่ระบบด้วย GitHub` — two renders of the same settings page in one jsdom document. | root cause found (2.2) |
| 2.2 | **The runner cannot run this suite as configured.** `aetox.config.json` has no `globals` and no `setupFiles`. | `internal/bundle/config.go:31-35` — `Config` holds `Test struct { Resolve []ResolveRule }` and nothing else. The project needs both: `vite.config.ts:137` sets `globals: true` "gives @testing-library/svelte its afterEach auto-cleanup hook", and `:134` lists `setupFiles: ['./src/test/setup.ts', './src/test/locales.setup.ts']`. `rust/src/js/vitest.js:69-70,633` exports `beforeEach`/`afterEach` but nothing assigns them to `globalThis`. | work item for this repo |
| 2.3 | **The full suite produced no result**: killed after 12 minutes with 0 bytes written. | `.aetox-rt\fe-test-rt.jsonl` and `.err` empty from 21:19 to 21:30; `aetox-rt-tools.exe` at 242.5 s CPU / 191 MB when stopped. Node's baseline for the same 581 files: 299.5 s, 38 files already red, 121 tests already red. | cause unknown |
| 2.4 | **The aetox-rt build is not proven equivalent.** | `aetox-rt build` reads `aetox.config.json`, never `vite.config.ts`, so the project's vite plugins do not run. Output: 594 files / 35.0 MB vs vite's 360 / 29.8 MB. | unproven, not disproven |
| 2.5 | **The built UI could not be checked by eye.** | Both `fe-dist-node` and `fe-dist-rt` open to a blank page as `file://` (`text=7`, 25–56 nodes): the app needs the Wails runtime that exists only inside the app. | not checkable this way |
| 2.6 | **`aetox-rt dev` was never measured.** | not run at all this session. | not done |

What did pass, so it is not mistaken for a failure: `aetox-rt build --minify` finished in **25.3 s**
(594 files, 35.0 MB) against `vite build` at **112.7 s** (360 files, 29.8 MB) on the same tree.

## 3. GitHub — stale, not broken

These are not failures of the code; they are places where the repository says something the tree no
longer says.

| # | what is wrong | where |
|---|---|---|
| 3.1 | The repo description still reads "Slice 1 - F1-F13 PASS". | `gh repo view` on `Mikedev115/aetox-runtime` |
| 3.2 | The badge claims a smaller gate than the one that runs. | `README.md:30` — `verify F1–F23 PASS`; the gate now runs F1–F28 |
| 3.3 | The status block carries 10 Dec numbers and an `be81e03` commit. | `README.md:42-54` |
| 3.4 | Nothing runs the gate on a push or a pull request. | `.github/workflows` holds `release.yml` only, triggered by tag `v*` or by hand |
| 3.5 | v0.2.0 does not carry two code commits that are on `main`. | `git log v0.2.0..main`: `6db8a28` lifecycle scripts run only when named, `3586b37` shebang / real `process.report` / exit code for a rejection |

Verified as *not* broken: no open issues, no open pull requests, and the four asset digests on
`v0.2.0` match the checksums printed in its own release body.

## 4. Open questions, stated as questions

1. Does `aetox-rt test` stream `{"ev":"test"}` lines as files finish, or hold every line until the
   run ends? 0 bytes for 12 minutes cannot be told apart from a hang without knowing this.
2. Is the 581-file run slow because each file pays for a fresh isolate, or because each failing test
   prints a full DOM dump (the single-file message is already ~8 KB)?
3. Does a `setupFiles` equivalent exist anywhere in the runtime under another name, or is it simply
   absent? The config struct says absent; no other loader was found that would run those files.

## 5. Files this session wrote, and where

| file | what |
|---|---|
| `docs/notes/2026-12-12-aetox-frontend-under-aetox-rt.md` | the frontend measurement and the two settings the runner lacks, with the next session's finish lines |
| `docs/notes/2026-12-12-what-does-not-pass.md` | this ledger |
| `.aetox-rt\tmp\f25check.ps1` | the 12-case proof that F25's difference is the version string alone (git-ignored) |
| `.aetox-rt\gate-quiet.log` | the gate run in which F26/F27 were measured (git-ignored) |
| `.aetox-rt\fe-vitest-node.log`, `.aetox-rt\fe-test-rt.jsonl` | node's full suite, and the empty file the killed runtime run left (git-ignored) |

## 6. Every gap found on 12 Dec, 21:57 — the inventory

Gathered by reading the project's own records (SPEC, the node-suite floor, the vitest shim) and by
counting what the Aetox frontend actually calls. Each row says where the evidence is.

### 6.1 vitest config — what Aetox's `vite.config.ts` sets and the runner ignores

| key | Aetox's value | the runtime |
|---|---|---|
| `globals` | `true` (`vite.config.ts:137`) | being added (`internal/bundle/config.go`, uncommitted) |
| `setupFiles` | two files (`:134`) | being added, same change |
| `environment` | `'jsdom'` (`:130`) | not read anywhere; DOM mode is chosen by scanning the file for `@testing-library/svelte` (`internal/tests/tests.go:162-164`, `cmd/aetox-rt/main.go:536`), so a jsdom test without that import runs with no document at all |
| `css` | `false` (`:131`) | not read; every CSS import goes through the loader in `internal/bundle/css.go` |
| `maxWorkers` | `testWorkers()` (`:138`) | not read; only `--workers` on the command line |

### 6.2 vitest API — counted in the 581 files, compared with `rust/src/js/vitest.js:519-556`

| call | uses in Aetox | state |
|---|---|---|
| `vi.advanceTimersByTimeAsync` | 115 | **missing** |
| `vi.restoreAllMocks` | 14 | **missing** |
| `vi.setSystemTime` | 8 | **missing** |
| `vi.importActual` | 1 | **missing** |
| `vi.isMockFunction` | 1 | **missing** |
| `vi.resetModules` | 15 | present, but throws on purpose (`vitest.js:551-555`) |
| `vi.clearAllMocks` / `resetAllMocks` | 274 | present and **no-ops** (`vitest.js:532-533`): call history is never cleared, so a `toHaveBeenCalledTimes` after one can read stale calls |
| `expect.toMatchSnapshot` | 0 | no snapshot support at all |

Matchers the suite uses (`toHaveBeenCalled*`, `resolves`/`rejects`, `toThrowError`) are all present.

### 6.3 The suite itself

- `src/test/account.test.ts` still 0/1 in 48.3 s after `process` and the globals were added: the DOM
  holds two settings pages, so the previous test's render survives. The third factor is not isolated.
- The 581-file run still has no result: 12 minutes, 0 bytes of output, host at 242.5 s CPU.
- `docs/SPEC.md` R3's finish line — "all 559 files pass; RAM and wall time vs vitest" — is not met,
  and the suite is 581 files now, 38 of which fail on node itself.

### 6.4 Build and dev

- `aetox-rt build` never reads `vite.config.ts`, so the project's plugins do not run; 594 files /
  35.0 MB against vite's 360 / 29.8 MB, equivalence unproven.
- `aetox-rt dev` was never run against this project.

### 6.5 Node surface

- `verify/node-suite-floor.json`: 1583 of 3492 node-suite files pass on this runtime (`included`
  3492, `passing` 1583, `passed` 1585). R6 ("an outside Svelte project runs") is far from done.

### 6.6 Gate and release

- F25 now **PASS** with `-Only F25` after the other session's `verify/stdio.ps1` change, but the
  reference `.aetox-rt/overnight/S/aetox-rt-tools.exe` is still a Linux ELF (`7F 45`), so which host
  the reference found is not established — the line can flip back.
- `verify/stdio.ps1`, `verify/windows.ps1` (`-Only`), `README.md` are modified and uncommitted.
- No CI runs the gate on a push or a pull request; `.github/workflows` holds `release.yml` only.

### 6.7 Sandbox — the stated gap, unchanged

- No OS sandbox around a job on Windows (README, "Known gap"); the A1 finish line — "shown at the OS
  level" — is unmet, and the AppContainer route found in `docs/notes/2026-12-11-S3-appcontainer.md`
  is reachable but nothing calls it.
- Install lifecycle scripts run unconfined on Windows and on a Linux without bubblewrap.

## 7. After the fixes — the suite now finishes

Three defects were found and fixed on 12 Dec 22:00-23:10, each proved against the real vitest 4.1.12:

1. **Inherited `afterEach` never ran** (`rust/src/js/vitest.js`, `runSuite`): only the current suite's
   `after` hooks were executed, so a hook registered at the top of a file — @testing-library/svelte's
   cleanup is one — was skipped inside a `describe`. The previous test's DOM stayed, and the next
   `getByText` found two elements. A test that threw skipped its `afterEach` as well; it now runs in
   every case.
2. **`globals` and `setupFiles`** were not in `aetox.config.json` (`internal/bundle/config.go`) and the
   DOM page had no `process`. Both are in place, and `process` is a stub the page now carries.
3. **The mock API was incomplete**: `clearAllMocks`/`resetAllMocks` were `() => {}`,
   `restoreAllMocks`, `isMockFunction`, `importActual`, `advanceTimersByTimeAsync`, `setSystemTime` and
   the `*Once` family were absent. All implemented to what the source says — including the two places
   the source alone misled (a `vi.fn(impl)` keeps its implementation through a reset; `restoreAllMocks`
   leaves spy history alone).

Proof: `src/test/account.test.ts` went from 0/1 to **1/1** (52.8 s), and
`fixtures/vitest-api/api.test.ts` passes **7/7 on aetox-rt and 7/7 on vitest 4.1.12**.

The whole suite now completes instead of hanging:

| | node + vitest | aetox-rt |
|---|---|---|
| wall | 299.5 s | **1094.7 s** (8 workers, 461 MB peak) |
| files | 581 | 581 |
| passed | 542 | **363** |
| failed | 38 | **218** — 192 assertion, 26 load |

Load failures, grouped: `expect.extend is not a function` (12), `vitest` missing an export such as
`onTestFinished` (3), `__dirname` (3), a dynamic import the page cannot fetch (2), `window`/`document`
not defined (4), `describe.each is not a function` (2). The 192 assertion failures are the next
layer and have not been triaged.

Two more things this run exposed:

- `runner.Discover` walks into `dist/`, so a built app's bundles (`dist/assets/*.js`, 553 files here)
  are treated as test files; the run reported 1134 files before the filter to `*.test.ts`. Discovery
  should skip a build output directory the way it skips `node_modules`.
- A `--workers=8` run reports nothing until it ends: the CLI buffers every line. An 18-minute run with
  no output is indistinguishable from a hang.

## 8. Why it was slow, and what moved

Measured on `src/test/aboutUpdate.test.ts`, one file, `AETOX_TIMING=1`:

| step | time |
|---|---|
| browser open | 0.56 s |
| bundle | **50.5 s cold / 1.73 s warm** |
| the test itself | 0.34 s |

Two defects, both fixed:

1. **The svelte cache lived only in memory** (`internal/bundle/plugin.go`), so every CLI
   invocation recompiled the project's 148 components: 48 s of a 52 s single-file run. It is now
   stored under `.aetox-rt/svelte-cache`, keyed by the source's mtime and size, written atomically,
   and switched off by `AETOX_NO_SVELTE_CACHE=1` for an honest cold measurement. One file: 52 s → 2.9 s.
2. **Every test file rebuilt the whole import graph.** `bundle.BuildEntries` now bundles every suite
   file that declares no `vi.mock` in one esbuild pass (a mock answers a specifier by name for the
   whole build, so those files keep their own). `AETOX_NO_BATCH=1` takes the old path, and a batch
   that fails falls back to it.

A/B on the same 26 files, same command, same tree: **76 s → 21 s (3.6×), 18 passed / 8 failed both
times**. The whole suite, same command as the 1094.7 s run:

| | before | after | node + vitest |
|---|---|---|---|
| wall | 1094.7 s | **519.7 s** | 299.5 s |
| files passed | 363 | 363 | 542 |
| files failed | 218 | 218 | 38 |
| peak RSS | 461 MB | 485 MB | — |

The batch also exposed a real race: `sveltePlugin`'s OnLoad read `c.comps` without the cache's lock,
which one entry at a time never hit and hundreds of entries at once did (`concurrent map read and map
write`, fatal). It now reads through the locked accessor.

Still 1.7× slower than vitest, and the remaining share is per file: the page is navigated once per
file (a fresh realm, which is the design) and the job runs at ~0.3-0.4 s. The next lever is real
parallelism — `--workers` is still recorded only (`cmd/aetox-rt/main.go:229`), and the host runs one
job at a time by design.

## 9. Parallel workers — what the three runtimes do, and what this one now does

Read before changing anything:

| runtime | how files run | where |
|---|---|---|
| node 22.23.2 | one child process a file, `isolation = 'process'`, up to `availableParallelism() - 1` at once | `lib/internal/test_runner/runner.js` (`spawn`), `test.js` (`concurrency`) |
| vitest 4.1.12 | a pool of `node:worker_threads` | `dist/chunks/init-threads.js` (`parentPort`) |
| bun 1.4.5 | every file in **one process, one global**, `--parallel` to spread across cores | bun.sh/docs/test |

This runtime kept node's isolation (a fresh realm a file) and ran one file at a time. The
`--workers` flag was recorded only (`cmd/aetox-rt/main.go`, its help said so). It now runs files
across `--workers` pools, default 4: each worker owns one host and one page.

Two corrections the measurements forced:

- **A browser per worker was five gigabytes.** Eight Edge processes at 400-1,100 MB each. One
  browser with one page per worker costs 471 MB for the same eight.
- **Pages in one browser share cookies** (cookies ignore the port), and 16 files that passed alone
  went red. Each page now opens in its own `Target.createBrowserContext` (`internal/browser/cdp.go`)
  and disposes of it on close. That also fixed 47 files that had been failing while files ran one at
  a time, because the shared profile carried state from one file to the next.

Final numbers, same command, 581 test files (`--workers=8`, batch build in chunks of 64):

| | node + vitest | aetox-rt, one at a time | aetox-rt, 8 pages |
|---|---|---|---|
| wall | 299.5 s | 519.7 s | **380.6 s** |
| files passed | 542 | 363 | **410** |
| files failed | 38 | 218 | **173** |
| peak RSS (host) | — | 485 MB | 479 MB |

The suite is still 173 files short of node's 38, so speed is no longer the gap that matters: the
compatibility list in §6.2 and the load failures in §7 are. A run of 1,100+ files also still treats
`dist/` bundles as tests — discovery walks build output.
