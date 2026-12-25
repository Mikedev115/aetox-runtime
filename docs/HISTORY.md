# The first gates, 6 to 10 December 2026

What the F lines showed when they were first measured, moved here from the README. For the state of
today, see the notes of [the last release](releases/v0.4.2.md).

These are the F lines as they were measured, kept for the record: **6–7 Dec 2026**, on the
binaries of that day. Later work does not re-date them; a line that moves gets a new row
and this one stays.

| # | Line | What the command showed |
|---|---|---|
| F1 | clean build | `cargo build --release`, `cargo clippy --release -- -D warnings`, `go build ./...`, `go vet ./...` — all exit 0, no warning lines |
| F2 | a job runs | `run fixtures/ts/hello.ts` → `job.result ok:true` ms 68, exit 0; `throws.ts` → exit 1, `job.error` `loc` `throws.ts:3` |
| F3 | ES modules | `test fixtures/esm/` → passed 10/10: static, re-export, dynamic, cycle, TLA, `import.meta.url` |
| F4 | TypeScript | `test fixtures/strip/` → 16/16 accepted forms pass, 0 refused — `enum`, `namespace`, parameter properties and decorators transform (re-run 9 Dec 2026, `docs/reports/2026-12-09-gap-gates.md`) |
| F5 | the surface | `test fixtures/api/` → passed 12/12; stdout vs Node 12/12 identical |
| F6 | permissions | `test fixtures/perm/` → 3 denials named (`denied: env AETOX_SECRET_TOKEN`, `denied: fs /etc/hostname`, `denied: net example.com`), 9–73 ms each, no hang |
| F7 | budget | `test --max-rss=256MB fixtures/budget/` → 9 pass, `zz-rss-hog` `killed reason:rss`, mechanism `watchdog`, whole-tree peak RSS 272 MB (limit 400) |
| F8 | determinism | `test --deterministic fixtures/det/` ×3 identical after ms-strip; `run --deterministic` ×3 identical for 3 files |
| F9 | many isolates, one process | `test --workers=4 --timeout=1s fixtures/isolation/` → 19/20 pass, `zz-endless` timeout at 1000 ms, report `hosts:1` |
| F10 | against Node | see the table below (`verify/numbers.txt`, same machine, same inputs) |
| F11 | real package | `aetox-rt fetch` then `test fixtures/pkg/` → `magic-string` from the store, `pkg: xabc` equals Node's |
| F12 | parity with Node | every F3–F5 fixture: esm 10/10, strip 12/12, api 12/12 byte-identical to `node --experimental-strip-types` |
| F13 | svelte parity | `test fixtures/svelte/` via `compile.mjs` → 20/20 identical to `svelte@5.60.2` on Node, digest 11396, exit 0 |

### The gate of 10 Dec 2026

`verify/check.sh` (WSL, Ubuntu 26.04, 16 cores, node v22.22.1) and `verify/windows.ps1`
(Windows 11, 16 cores) both ran at `be81e03`: `lines: 22 passed, 1 failed (failed: F18 )`,
WAVE A GREEN, and `WINDOWS GATE GREEN` — 15 PASS, 0 FAIL, 0 SKIP with real startup and
ai-smoke numbers, `bin\aetox-rt.exe` sha256 `F5048878…`. Four lines were red on the same
tree in the morning run and none was waived: F1 (three clippy lints), F15 (its fixture
named `fs.openAsBlob`, implemented in `22c50b7b`, so it names `node:v8`'s `Serializer`
now), and F23's two halves — the worker (`surface-gap.js` built `worker_threads` inside
the snapshot, so every worker saw `parentPort = null`) and the inspector (its fixture
spawned `run` without `--json` after D1). F21 failed once under memory pressure and
passed on four re-runs of the same binary and in this run.

### F10 — this machine, 6 Dec 2026

| corpus | runtime | files | wall | peak RSS |
|---|---|---|---|---|
| startup (`ts/empty.ts`) | aetox-rt | 1 | 181 ms | 32 MB |
| startup (`ts/empty.ts`) | node 22.22.1 | 1 | 339 ms | 59 MB |
| `fixtures/esm/` | aetox-rt | 10 | 372 ms | 33 MB |
| `fixtures/esm/` | node 22.22.1 | 10 | 4098 ms | 62 MB |
| `fixtures/api/` | aetox-rt | 12 | 374 ms | 35 MB |
| `fixtures/api/` | node 22.22.1 | 12 | 4877 ms | 72 MB |

Method: `verify/numbers.sh`; each side runs the same corpus with the same flags;
wall clock around the process, peak RSS by sampling the process tree every 2 ms;
startup is a one-empty-file run. Node is slower here because every `.ts` parse
pays for type stripping; ours strips in the same pass as the load.
