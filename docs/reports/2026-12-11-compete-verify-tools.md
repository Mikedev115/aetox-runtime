# The arena, won — and the tools that got there

2026-12-11 · `overnight/integration` · started `c225f1e`, ends `2e03f99` · `bin\aetox-rt.exe` sha256 `74F3F800EE7DFEF525F2C844D6D5CED58B1DAB7895D86383B4C942AA00282832` · every number in this file was measured in this session on MIKEDEV; each row names the command and the log that holds it.

## 0. The two questions this run answered

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

The brief (`docs/specs/2026-12-10-compete-brief.md`, absent when the run began — the text pasted into the session is now that file, `796ad35`) asked for one verdict object per tool, an isolate lane and a node lane, an honest sandbox, and a scoreboard that stops lying. Mid-run the owner changed the target: win in the arena we compete in, rebuild what blocks a win, and end with numbers.

Both are answered below. In the arena's §2 — the rows this runtime enters — **all seven rows win on this tree**. Outside it, **one row was taken (K2)**, one improved but still lost (K7), and the rest were not won; each carries its number and the wall that stops it.

## 1. §2 — the arena we compete in, measured on this tree

`pwsh -File verify/arena.ps1` (three rounds, medians) on `02c9f7e`; `2e03f99` changes only a fixture and a gate script. Log `.aetox-rt/arena/final/arena.log`. A1 comes from `verify/mcp-agent.ps1` M1, run on `2e03f99` (log `.aetox-rt/arena/final3/mcp-agent.log`), because arena.ps1 has no A1 row.

| # | row | aetox | opponent (best) | result |
|---|---|---|---|---|
| A1 | one call in a session vs one process per call | 0.54–0.62 ms | 25.5–27.3 ms (fresh spawn) | 41–50× faster |
| A2 | small call, p50 of 200 in one session | 0.45 ms | 0.78 ms (node-import; node-vm 1.33) | 1.76× |
| A3 | a call that imports zod, p50 | 0.54 ms | 1.54 ms (node-import; node-vm 58.62) | 2.86× |
| A4 | peak RSS, one session · ten at once | 6.60 MB · 66.40 MB | 63.50 · 594.40 MB | 9.62× · 8.95× smaller |
| A5 | cold start, spawn → initialize | 44.92 ms | 252.25 ms | 5.62× |
| A6 | replay of a recorded call | identical (6 lines, 3 records) | — | holds |
| A7 | MCP servers under one budget | 167 MB peak, hog killed in 22 ms, restarted | one uncapped process each | capped |

T5 (the kill row, §3 by the doc) on the same run: aetox stopped the job at 594 ms and answered the next call in 6.2 ms; node-vm 515 ms / 2.7 ms; node-import never stopped. A DRAW against node-vm, a win against the shape that cannot stop.

## 2. Outside §2 — what was attacked, and what it now costs

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

| row | before (this session, quiet) | after | verdict |
|---|---|---|---|
| K2 builtin export names | 1038/1073 (35 missing) | **1066/1073** (7 missing — all `node:repl`) | **WON** — tonight's target ≥1060 met, final bar 1073 not |
| K7 cold install, 7 deps | 108,859 ms = 5.07× npm | 99,619 ms = 4.86× npm (bun 66,491 ms) | improved 8.5%, **LOST** (target ≤ npm) |
| K8 AI SDK smoke | 555 ms = 1.86× bun | 473 ms = 1.73× bun (node 590 ms) | **LOST** (target ≤ 1.1×) |
| K5 startup | 1.29× / 1.27× bun | unchanged | **LOST** |
| K6 node:http | 0.77× node (10 Dec) | not re-measured | **LOST** |
| K1 node suite | 45.4% vs bun 76.4% (10 Dec) | not re-measured | **LOST** |

Two architecture changes landed to move these rows:

- `08b4d65` (merge lane-N): builtin ESM exports are generated from each module's own keys instead of hand-written lists (`rust/src/module.rs`), plus the 28 names the fixed metric reported missing (`rust/src/js/node/surface-gap-2.js`). K2 +28 names.
- `02c9f7e` (merge lane-P): install resolves packuments in parallel, pipelines tarballs, inflates once, writes from one buffer, and speaks HTTP/2 to the registry (`internal/pkg`, `internal/npmfetch`, `internal/pkg/httpx`). K7 cold −8.5%, warm −4.8%.

K7's 99.6 s is `resolve 3,974 ms + fetch 14,964 ms + extraction ~53 s wall (424,643 ms summed over 8 workers) + link 12,007 ms` (`.aetox-rt/arena/after/K7.log`). npm does the same 145 packages in 20,513 ms. The wall is extraction on Windows, not resolution.

K8's 473 ms is already under node's 590 ms on the same program; bun's 274 ms is its engine, and the on-disk code cache (`rust/src/codecache.rs`) is already in this tree. No fix on a branch moves it.

## 3. The brief's tickets — tools, lanes, sandbox

| ticket | commit | verdict | the evidence |
|---|---|---|---|
| V1 four tools | `cd560b5` | PASS | tools/list = run_js, run_tests, run_build, run_node; run_js schema/result untouched; MCP GREEN |
| V2 run_tests | `0f8df54` | PASS | esm `10 passed, 0 failed (1 host, 310 ms)`; isolation `19 passed, 1 failed (1 host, 1,732 ms)` (zz-endless killed for timeout); p50 347 ms of 3 calls; rss 20 MB |
| V3 run_build | `66e4815` | PASS | `two` → `2 pages built, 0 failed` (6 files, index + office); svelte → 1 page, 3 files; out absolute; rss 19/39 MB; F14 8/8 |
| V4 loc on job.killed | `4284de2` | PASS | M7 PASS both rounds: killed 533/530 ms, `loc {file: ./spin.mjs, line: 3, col: 1}` |
| N1 node lane | `65d732d` | PASS | timeout 500 → killed 514 ms (≤ 700); hog 400 MB under cap 256 → killed reason rss at 270 MB; detached child dead; hello unchanged |
| N2 audit + replay | `617e115` | PASS | one `{"kind":"job","lane":"node"}` record, 0 decision lines; replay reproduces text and exit (exit 3 → replay exit 1; exit 0 → 0) |
| S1 sandbox gate | `8bb987b` | PASS with finding | bwrap 0.11.1; 6 cases pass (absent path, control, write outside EROFS, read/write inside, symlink, no network); FINDING S1-a2: a caller-owned 0600 file still reads inside |
| S2 install scripts | `34fa183` | PASS | postinstall reading `$HOME` fails (ENOENT), control prints under `AETOX_SANDBOX_SCRIPTS=0`; 7-dep install exit 0 both; sandbox cost 87 ms vs 15 ms |
| S2b (found) | `08c5ef3` | PASS | `killTree` killed the caller's process group on Linux (no `Setpgid`); fixed, caller-survives tests, `go test ./internal/pkg` ok on both OS |
| S3 AppContainer | `238db67` | note, no claim | `reachable-unelevated`: profile created unelevated, child at Low IL, denials observed; nothing in `aetox-rt` calls it |
| D1 ARENA §3 | `eeeb158` | PASS | K1/K5/K6/K7/K8 rows carry the report's numbers and `path:line`; §2 byte-identical |
| gate hygiene | `f7afd88` | PASS | the MCP gate carries its own fixtures (`verify/fixtures/node`, `verify/fixtures/runtests-fail`); GREEN on a clean tree |
| docs truth | `d3ab439`, `dbacf7f`, `34d8167` | PASS | ARENA §3/§4/§5, README, comments corrected to what is true after tonight |
| F15 moved | `2e03f99` | PASS | `node:v8#Serializer` is implemented, so the refusal case moved to `node:repl` and the roundtrip is asserted as node does — F15 PASS |

## 4. The gates on the final tree

| gate | command | result |
|---|---|---|
| windows | `pwsh -File verify/windows.ps1` | GREEN 15 PASS / 0 FAIL / 0 SKIP (F26 startup 1.29×/1.27× bun; F27 ai-smoke same 5 lines) |
| MCP surface | `pwsh -File verify/mcp-server.ps1` | GREEN 50 PASS / 0 FAIL |
| WSL | `AETOX_BROWSER=… AETOX_HARNESS=… bash verify/check.sh --skip-build` | `lines: 22 passed, 1 failed (failed: F18 )`, WAVE A GREEN; F18 is the documented golden drift (D4) |
| sandbox | `bash verify/sandbox.sh` | exit 0; 6 PASS; FINDING S1-a2 |
| agent | `pwsh -File verify/mcp-agent.ps1` | M1–M7 PASS in both rounds and both runs; M7 553/534 ms with a frame; `RESULT: RED` on R1 alone (4/6, then 5/6) |
| packages | `go test ./internal/pkg/... -count=1` | ok on Windows and WSL |

R1's failures are sub-millisecond jitter whose direction flips between runs (M2 0.62→0.82 ms, then 0.70→0.51 ms; one M4 outlier 22.6 MB that did not recur). Every line meets its own target; the repeatability rule is the only red, and it is reported, not waived.

## 5. What is not won

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

1. K7 needs an extraction architecture, not a tuning pass: 14,766 files written on Windows cost ~53 s of wall (424,643 ms summed over 8 workers) against npm's 20.5 s total. A content-addressed store with hardlinks is the candidate.
2. K8 needs an engine answer: V8 at 473 ms vs bun's JSC at 274 ms on the same five-line program, with the code cache already on.
3. K5/K6/K1 were not attacked: K6's reactor (lane R's R2) was never written; K1 is a compatibility program.
4. K2's last 7 names are `node:repl` (module absent).
5. N3's behaviour fixture still fails at `stream.compose`: `Duplex`'s constructor ignores `write`/`final` (`rust/src/js/node/stream.js`, pre-existing).
6. F18 stays red by decision (D4).
7. R1 as above.

## 6. For the owner

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

- The honest claim: **7/7 arena rows won; K2 won; K7 improved 8.5% but lost; K8/K5/K6/K1 lost with the numbers above.** Nothing else should be said in public.
- Decisions: (a) win K7 with a hardlink store, or leave install to npm/bun as ARENA §3 argues; (b) write the reactor for K6; (c) keep `run_js`'s result frozen (no digest) — the brief's §5; (d) install scripts are confined by default on Linux with the network off unless `AETOX_SANDBOX_NET=1`.

## 7. Evidence index

| id | claim | command | log |
|---|---|---|---|
| E1 | arena §2 rows on this tree | `pwsh -File verify/arena.ps1` | `.aetox-rt/arena/final/arena.log` |
| E2 | A1 session vs process | `pwsh -File verify/mcp-agent.ps1` | `.aetox-rt/arena/final3/mcp-agent.log` |
| E3 | K2 before | `pwsh -File verify/node-surface.ps1` | `.aetox-rt/arena/before/K2.log` |
| E4 | K2 after | same | `.aetox-rt/arena/after/K2.log` |
| E5 | K7 before | `pwsh -File verify/bench/install.ps1 -Runs 1` | `.aetox-rt/arena/before/K7.log` |
| E6 | K7 after | same | `.aetox-rt/arena/after/K7.log` |
| E7 | K8 before | `pwsh -File verify/ai-smoke.ps1` | `.aetox-rt/arena/before/K8.log` |
| E8 | windows gate | `pwsh -File verify/windows.ps1` | `.aetox-rt/arena/final/windows.log` |
| E9 | MCP gate | `pwsh -File verify/mcp-server.ps1` | `.aetox-rt/arena/final/mcp-server.log` |
| E10 | WSL gate | `bash verify/check.sh --skip-build` | `.aetox-rt/arena/final2/check-sh.log` |
| E11 | sandbox gate | `bash verify/sandbox.sh` | `.aetox-rt/final4/sandbox.log` |
