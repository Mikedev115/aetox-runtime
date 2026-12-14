# Settings was a file budget, and the 14-worker wall

2026-12-14 · branch `shim-gaps` (from `fcd071d`, B4's merge) · corpus
`D:\Aetox\Aetox\desktop\frontend` (read and run only) · follows
`2026-12-14-b4-epoch-bundle.md` and the proposal
`docs/specs/2026-12-14-proposal-parity-and-speed.md`

## 0. Result

| | before this round | after |
|---|--:|--:|
| passed / failed, 592 files | 549 / 43 (B4) | **550 / 42** |
| vitest-green-we-red | 1 (Settings) | **0** |
| vitest-red-we-green | 0 | 0 |
| differing | 1 | **0** |
| wall, `--workers=8` | 213.9 s (B4) | 258–285 s in loaded windows (build 199–210 s) |

The corpus is **differing 0 at the default flags**. The one file left in B4's
note was not a runtime difference: it was the budget `test` gave one file.

## 1. The cause: `test` gave a file `run`'s 30 s

| evidence | what it showed |
|---|---|
| `fixtures/isolation/zz-endless.ts`, no `--timeout` | `"ms":30007`, `"code":"killed:timeout"` |
| `Settings.test.ts` alone | 127 tests, 24 skipped, 17–27 s |
| the corpus at `--timeout=600s` | 550 / 42, differing 0, Settings `ok:true` |
| four full runs at the default | Settings `killed (timeout)` in every one, `code:"load"` |

`common.bind` registers `--timeout` with one default (30 s) for every verb, and
`cmdTest` passed that into `SuiteOptions` — so a file got a job's budget. The
plain-file runner had the same hole from the other side: it got 0 and fell to
`internal/runner`'s own 30 s default.

A file is not a job. vitest caps a **test** (5 s) and never a file;
`Settings.test.ts` alone takes 17 s and ~45 s beside seven other workers. The
fix is `internal/tests.DefaultTimeout` = 300 s, used by `NewSuiteWith` and by
`cmdTest` when `--timeout` was not typed; `run` keeps 30 s and an explicit
`--timeout` still wins, so F9's `--timeout=1s` is unchanged. Committed `e490f52`.

## 2. The speed gate at equal workers — not met

`pwsh -File bench/pairs.ps1 -Corpus D:\Aetox\Aetox\desktop\frontend -Workers 14
-Rounds 1 -MaxDiffering 0`, one alternating pair in one window:

| | vitest 4.1.12 | aetox-rt |
|---|--:|--:|
| wall | **310.9 s** | **372.4 s** (1.20×) |
| tree peak RSS | 5,049.4 MB | 3,335.3 MB |
| differing · green→red | — | 0 · 0 |

`VERDICT ours is slower at equal workers`. At 8 workers the two were a tie
(ours 257.1 s vs vitest 258.3 s); the gap opens where 14 workers meet the build.

## 3. Why A3 as written cannot close it — measured before building it

One batch bundle, the corpus's largest (`entry-36c9d4547fd73ca3.mjs`, 20.6 MB),
summed by section:

| section | bytes |
|---|--:|
| `src/lib/locales/{th,en,zh}.ts` | 3,552 KB |
| compiled components (Settings 1,038 KB · Chat 670 · Capability 628 · Sidebar 270 · …) | ~5 MB |
| `.aetox-rt/store/node_modules` (katex 538 KB · xterm 461 · tm-grammars 244+243+242 · …) | 4,094 KB |

node_modules is ~20% of the bytes; the app's own text and compiled components
dominate. Cutting the vendor share entirely saves at most a fifth of the
per-file work, while the gap at 14 workers is 62 s of 372.

vitest wins by reusing one worker's transform cache across files in that
worker; we compile ~20 MB of JS per file, 592 times. Closing that is a
module-graph change — the modules a test imports loaded by the host and cached
by content, which `rust/src/codecache.rs` already keys without a path — not a
vendor split. A3 stays unwritten until it is that.

## 4. Gates

- `pwsh -File verify/windows.ps1`: **WINDOWS GATE GREEN, 17/17** on the rebuilt
  binaries (F2–F9, F11, F13, F23–F29).
- `bash verify/check.sh` in WSL: **lines: 21 passed, 2 failed (failed: F19 F20 )**,
  WAVE A GREEN. F1–F18 and F21–F23 PASS.
  - **F1 was red before this work**: clippy's nine lints (eight
    `needless_borrow` in `native.rs`, one `needless_bool` in `module.rs:1234`)
    — committed `0909bf7`, clippy exits 0 in 24 s.
  - **F15 was red for a closed gap**: the runtime answers `repl.start` now, so
    nothing was refused. The case moved to the API still absent, `node:wasi`
    (refused by name, "run with node"; node prints `wasi.WASI: function`) —
    committed `04c7aa1`.
  - **F18 was GOLDEN-DRIFT** on the frontend of today. Re-taken with
    `verify/harness-svelte.sh --write`: **314/314 identical**, node v22.22.1
    and aetox-rt on svelte 5.57.3 — committed `6b1469d`. The frontend grew from
    309 files at the 12 Dec pin.
  - **F19/F20 are the browser lines and WSL has no Edge, Chrome or Chromium**
    (and F20 also needs `AETOX_HARNESS` set). Both were run on Windows against
    the same fixtures: F19 `test --dom=always fixtures\dom\` PASS via
    `msedge.exe` (1/1); F20's three harness tests `--dom=always --timeout=25s`
    PASS 3/3 via `msedge.exe`. They stay red in the WSL gate for the missing
    Linux browser, not for the code.
- A Windows checkout wrote CRLF into every `.sh`, so bash stopped at check.sh
  line 14 before F1. `.gitattributes` now pins `*.sh`, and the two goldens that
  `cmp` reads, to LF — `13b7b4c`, `bb1824a` and this commit.

## 5. Commands

```
cd D:\Aetox\Aetox\desktop\frontend
$env:AETOX_TEST_GRANT='D:\Aetox\Aetox\desktop;D:\Aetox\Aetox\internal;D:\Aetox\Aetox\mobile'
D:\Aetox\aetox-runtime\bin\aetox-rt-tools.exe test --workers=8 --dom=auto --json --include=*.test.ts src\test
node D:\Aetox\aetox-runtime\bench\parity.mjs --ours=<ndjson> --vitest=D:\Aetox\aetox-runtime\.aetox-rt\tmp\window\vitest.json

pwsh -File D:\Aetox\aetox-runtime\bench\pairs.ps1 -Corpus D:\Aetox\Aetox\desktop\frontend -Workers 14 -Rounds 1 -MaxDiffering 0
pwsh -File D:\Aetox\aetox-runtime\verify\windows.ps1
wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/check.sh'
```
