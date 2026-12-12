# The Aetox frontend under aetox-rt — what fails, and why

2026-12-12 · branch `main` @ `90e3ab0` · measured on MIKEDEV (Windows, RTX 5050) · **no file in
`D:\Aetox\Aetox` was changed**; every output went to `.aetox-rt/` dirs that git ignores.

The question this note answers: can the Aetox desktop frontend be built and tested with the Aetox
Runtime instead of node? **Build: yes, and much faster. Tests: not yet** — the runner is missing two
settings the project depends on. Everything below is what was run, what it printed, and what is still
unexplained.

## 1. Numbers

Same tree, same machine, run one after the other; the Aetox app itself was open throughout
(`aetox-dev.exe`), so treat these as this-machine figures, not a quiet-lab figure.

| work | node | aetox-rt |
|---|---|---|
| build (`vite build` vs `build --minify`) | 112.7 s · 360 files · 29.8 MB | **25.3 s** · 594 files · 35.0 MB |
| one test file `src/test/account.test.ts` | **5/5 pass** · 21.1 s (vitest) | **0/1 fail** · 53.7 s (`--workers=1`) |
| full suite, 581 files | 299.5 s · 38 files failed / 542 passed / 1 skipped · 121 tests failed / 5639 passed / 37 skipped | **no result** — killed after 12 min, 0 bytes of output |

The first `vite build` of the session was 95.0 s and the first `aetox-rt build` was 40.5 s; both ran
while the 581-file test run was loading the machine. The pair above is the quiet re-run.

The full-suite node run was already red before anything here: 38 failing files are the project's own
state, not a runtime difference. Any comparison of aetox-rt must be made against that baseline, not
against green.

## 2. The failure, as it printed

One file, `src/test/account.test.ts`, run by `aetox-rt test --workers=1 --include='account.test.ts'`:

    {"ev":"test","file":"src\\test\\account.test.ts","ok":false,"ms":0,"code":"tests",
     "message":"Aetox account page > opens the browser at the URL the engine handed back, and stores
     nothing until it returns: Found multiple elements with the text: เข้าสู่ระบบด้วย GitHub …"}

Two `<button class="ctrl">เข้าสู่ระบบด้วย GitHub</button>` were in the document at once. vitest on the
same file finds one. The report line said `total:1 passed:0 failed:1 wall_ms:53574 workers:1
execution:sequential`.

The full-suite run printed nothing at all: `fe-test-rt.jsonl` and `fe-test-rt.err` stayed 0 bytes
from 21:19 to 21:30 while `aetox-rt-tools.exe` accumulated 242.5 s of CPU and 191 MB. It was stopped
at 12 minutes.

## 3. Root cause — the runner has no `globals` and no `setupFiles`

| where | what it says |
|---|---|
| `internal/bundle/config.go:31-35` | `Config` carries one section: `Test struct { Resolve []ResolveRule }`. There is no key for vitest's `globals` or `setupFiles`, so `aetox.config.json` cannot express either. |
| `D:\Aetox\Aetox\desktop\frontend\vite.config.ts:129-137` | `environment: 'jsdom'`, `setupFiles: ['./src/test/setup.ts', './src/test/locales.setup.ts']`, `globals: true`, with the project's own comment: "globals gives @testing-library/svelte its afterEach auto-cleanup hook". |
| `rust/src/js/vitest.js:69-70,633` | `beforeEach`/`afterEach` exist, but only as module exports — no assignment puts them on `globalThis` (a repo-wide search for `globalThis.(describe\|expect\|it\|test\|beforeEach) =` returns nothing). |

`@testing-library/svelte` registers its auto-cleanup only when a **global** `afterEach` exists at
import time. Under `aetox-rt test` there is none, so nothing unmounts between tests, the previous
render stays in the jsdom document, and the next `getByText` sees both. That is the whole failure: it
is a missing setting, not a wrong result from the runtime.

The setup files matter for the same reason one step later: `toBeInTheDocument` and the locale setup
come from `setupFiles`, which the runner never reads. This run failed at `getByText` before any
jest-dom matcher was reached, so that second gap is untested rather than proven.

## 4. What is still not known

- **Why the full suite prints nothing.** Either the CLI buffers every result until the run ends, or
  the run was stuck in one file. Not decided here. What is measured: 0 bytes of output, host CPU
  climbing steadily, no finish in 12 min.
- **Whether one isolate per file is the cost.** 581 files × a fresh isolate, each failing test
  printing a full DOM dump (the single-file message is already ~8 KB), would explain both the time
  and the lack of visible output. Unproven.
- **Whether the aetox-rt build is behaviourally identical.** `aetox-rt build` uses
  `aetox.config.json`, not `vite.config.ts`, so the project's vite plugins do not run. Both dists
  boot to a blank page when opened as `file://`, because the app needs the Wails runtime that only
  exists inside the app — so nothing here proves the two builds render the same screens. The 309
  svelte components do compile identically (F18, `fixtures/harness-svelte/golden.txt`).

## 5. What the next session should do

1. Add `globals` (bool) and `setupFiles` ([]string) to `Config.Test` in
   `internal/bundle/config.go`, and have the runner expose the hooks on `globalThis` and evaluate the
   listed files before the test file. Finish line: a repo test asserts a global `afterEach` runs and
   that a setup file's side effect is visible to the test.
2. Re-run `aetox-rt test --workers=1 --include='account.test.ts'` in
   `D:\Aetox\Aetox\desktop\frontend`. Finish line: 5/5 pass, and a wall time beside node's 21.1 s.
3. Answer §4's first question by running a two-file `--include` and watching whether a
   `{"ev":"test"}` line appears before the process exits. If output only arrives at the end, that is
   the thing to fix before any 581-file run is worth repeating.
4. Only then re-run the full suite and compare against the node baseline (299.5 s, 38 files red).

`verify/bench/bench.go:127` already runs `aetox-rt test --timeout=60s --allow-fs=<frontend>` over a
corpus and `:171` reports it with a worker count; reuse that harness instead of writing a new one.

## 6. Evidence on disk

| what | where |
|---|---|
| single-file run, verbatim | this note, §2; log `D:\Aetox\aetox-runtime\.aetox-rt\fe-test-rt.jsonl` (empty, the killed full run) |
| node full suite | `D:\Aetox\aetox-runtime\.aetox-rt\fe-vitest-node.log` |
| builds | `D:\Aetox\Aetox\desktop\frontend\.aetox-rt\fe-dist-node`, `fe-dist-rt` (no `--minify`), `fe-dist-rt-min` |
| commands | `npx vitest run` · `npx vite build --outDir .aetox-rt/fe-dist-node2` · `bin\aetox-rt.exe build --minify --out=.aetox-rt\fe-dist-rt-min .` · `bin\aetox-rt.exe test --workers=1 --include='account.test.ts' --allow-fs=<frontend> --allow-env=PATH,TEMP,TMP .` |
