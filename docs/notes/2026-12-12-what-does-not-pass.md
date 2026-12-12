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
