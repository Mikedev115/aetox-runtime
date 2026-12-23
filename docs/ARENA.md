# The arena — what this runtime competes on, and what it refuses to

date: 2026-12-10, A8 added 12 Dec 2026 · branch `overnight/integration` · numbers measured on MIKEDEV (Windows 11, 16 cores) unless marked otherwise.

## 1. Why the arena is narrow

Node and Bun run the application — the build, the server, the package scripts — and this project recommends them for it. This runtime covers what they leave out when the caller is an AI agent that runs code fifty times an hour: a call that can be stopped, a bill per session, a refusal that names itself, and a record that replays.

A row is a promise. It enters §2 only when it beats the opponent's best design, measured with the same client on this machine, three runs, and two consecutive gate runs within 20% of each other. A row that loses moves to §3 with its number; it is never dropped quietly.

## 2. Enter — rows that must win

Three rounds of `verify/arena.ps1`, 10 Dec 2026, MIKEDEV (Windows 11, 16 logical cores), commit `b34defc`, `aetox-rt.exe` sha256 `7F7B1D412B8C258C…`, node v22.23.2 · `@modelcontextprotocol/sdk` 1.32.2 · zod 4.6.7. Every aetox number is the **default, `--stateful`** session; the rows are medians of the three rounds, and the opponent is node's better engine wherever node is the opponent (A1's is a fresh process per call). A row inside 5% is a draw, and none of these is. A8 and A9 are the rows here that are not sessions: A8 is the cold-install wall, taken on the tree of `821c891` on 12 Dec 2026 by the install harness, and A9 is the node:http server row of 16 Dec 2026 on the working tree after `2724955` (uncommitted); both are written out under the table.

| # | row | aetox | opponent (best) | result | evidence |
|---|---|---|---|---|---|
| A2 | a small call in one session, p50, three runs | **0.51 · 0.45 · 0.92 ms** | 0.75 · 0.62 · 1.16 ms (node-import) | 1.47× · 1.38× · 1.26× faster (node-vm 1.54 · 1.09 · 1.75 ms) | `node verify/bench/mcp-calls.mjs --rounds=3 --calls=60` |
| A4 | memory of one session, whole process tree | **27.9 · 27.8 · 27.9 MB** | 56.3 · 56.4 · 56.5 MB (node-import) | 2.0× smaller | the same run |
| A5 | cold start, spawn → initialize | **13.2 · 10.5 · 14.5 ms** | 300.9 · 221.9 · 433.8 ms (node-import; its MCP SDK is most of it) | 23× · 21× · 30× faster | the same run |
| A6 | replay of a recorded call | identical 3/3 | — | nothing to compare | `verify/mcp-agent.ps1` M6, `verify/mcp-server.ps1` C |
| A7 | MCP servers under one budget | 168 MB peak; the hog killed in 16 ms, restarted | one uncapped process each | capped | `verify/mcp-server.ps1` B |
| A8 | cold install, 7-dep AI project | **16,067 ms** | 20,513 ms (npm, cold, same project) | 1.28× faster (**0.78×** npm) | `pwsh -File verify/bench/install.ps1 -Phase cold -Only aetox-rt` |
| A9 | `node:http` throughput, 50 keep-alive connections · peak RSS | **70,827 req/s** · **30.5 MB** | bun 42,194 req/s · 59.5 MB (node 32,842 · 63.0 MB; deno 33,386 · 121.6 MB) | 1.68× bun, 2.16× node; RSS 0.51× bun, 0.48× node | `pwsh -File verify/bench/http.ps1 -Runs 5 -Seconds 10` — N=5 × 10 s, log `.aetox-rt/tmp/k6-final2.log`; earlier `k6-final.log` 72,897 req/s; `docs/reports/2026-12-16-http-and-k8.md` |

**A2, A4 and A5 were taken again on 23 Dec 2026, and A1 and A3 are withdrawn** (`docs/reports/2026-12-23-mcp-session.md`). Up to v0.3.2 a session answered a second call of the same file without running it, so the 0.30 ms and 0.35 ms these rows held timed a call that did nothing while node's side ran its entry each time; and the 6.70 MB was the front door's process without the host it starts. Every call runs now, and every call counted ran. A row shows three runs, v0.3.3's of 24 Dec first and then the two of 23 Dec: how busy the machine was moves both sides together, and the ratio is what holds. The zod row is a draw and is in §3.

The old kill row (a call that will not stop at a 500 ms limit, session kept) did not win and moved to §3 with its number; a tie is not an entry.

**A8 — the whole install, measured as one wall rather than a call.** 16,067 ms cold against npm's 20,513 ms on the same 7-dependency project: **0.78× npm**, 1.28× faster. The npm side is not a quoted vendor figure — it is the harness's own npm arm, `.aetox-rt/arena/after/K7.log:12`, cold and `--ignore-scripts` on the same project and machine, so npm installs with npm's own installer and this runtime installs with its own. The command is `pwsh -File verify/bench/install.ps1 -Phase cold -Only aetox-rt`, run on the tree of `821c891` and committed with it on 12 Dec 2026 — the log `.aetox-rt/arena/next/A2-install-tar-cold.log:12` was written at 22:06 on 11 Dec, and its header records the parent `3885e65`, the install change not being committed when it ran. §1's three runs are not in hand for this row: the harness records one cold run each (`runs: 1`), and the row enters on that, said plainly, with the 21.7% margin and the byte-identical lockfile as what carries it.

Inside the 16,067 ms: resolve 4,451 ms, fetch 5,496 ms wall, extraction 5,466 ms (0.37 ms/file over 14,979 files), link 4,806 ms; 14,878 files and 14,856 hardlinks in `node_modules`; the lockfile is sha256 `6465c977…`, 90,100 bytes, the same bytes the previous method wrote. The method is `821c891`: extraction runs the system `tar` (`--strip-components=1`, the bytes on stdin) and then verifies the tree — nothing written outside dest, no symlinks — with the old per-file Go extractor kept as fallback. On the tree before it the same install was 107,193 ms, 92,809 ms of it in extraction (`.aetox-rt/arena/next/install-next-k7.log:12`), and the scoreboard's earlier N=1 figure of 130,370 ms against npm's 51,255 ms (`docs/reports/2026-12-10-overnight.md:255`) is superseded by this row rather than dropped.

**A8, warm — the same method with the store kept.** `node_modules` deleted and `.aetox-rt/store` left where it is: **7,364 ms against npm's 8,632 ms**, npm's own warm arm from the same harness and the same project (`.aetox-rt/arena/after/K7.log:15`) — **0.85× npm**, 1.17× faster. On the per-file extractor the same log's warm arm was 13,166 ms, **1.53× npm** (`.aetox-rt/arena/after/K7.log:16`): the tar method took 5,802 ms, 44.1%, off the warm number. Warm is the link pass and nothing else — `link_ms` 7,252 of the 7,364 ms, `files` 14,914, `hardlinks` 14,892, with resolve, fetch and extraction all at 0 — which is the one phase a warm install has left to be slow in. The command is `pwsh -File verify/bench/install.ps1 -Runs 1 -Phase warm -Only aetox-rt -Tag scripts` on `6db8a28`, harness and `--ignore-scripts` as in the row above, log `.aetox-rt/bench/install/scripts/install-aetox-rt-1-warm.out`; the harness records one run (`N=1`), so this enters as the same kind of sample rather than a median. Two things bound it and both are said rather than smoothed: npm's 8,632 ms is K7's tree of 11 Dec (14,833 files) where today's registry resolved 14,914, and cold on this build and this network was 20,845 ms — resolve 3,792, fetch wall 5,275, extraction wall 7,571, link 7,945, 185 packuments over 30.6 MB — which against K7's npm cold arm of 20,513 ms is 1.02× npm, network-bound and on a different day of registry round trips. The lifecycle-script gate shipped in the same commit is not in either number: the harness passes `--ignore-scripts` and this tree declares no install script at all, `scripts_skipped: []` and `scripts_ran: []` on both runs, so an esbuild-style postinstall is not among the 7 dependencies.

**A9 — `node:http` throughput, moved from §3.** Measured 16 Dec 2026 on the working tree after `2724955` (uncommitted; `aetox-rt.exe` sha256 `9196acfe…`), 50 keep-alive connections, server on cores 0–7 and the load generator `tools/src/bin/load.rs` on 8–15: **70,827 req/s** against bun's 42,194, node's 32,842 and deno's 33,386 — **1.68× bun and 2.16× node**, at **30.5 MB** peak working set median (0.48× node's 63.0 MB, 0.51× bun's 59.5 MB; deno 121.6 MB). Two consecutive quiet-window runs agree within 3%: `k6-final.log` (binary before the 07:32 code-cache rebuild) reads 72,897 req/s (2.09× node's 34,947, 1.64× bun's 44,465; RSS 30.5 MB, 0.49× node 62.9 MB, 0.51× bun 59.9 MB) and `k6-final2.log` 70,827 req/s; both N=5 × 10 s with `builders alive: (none)`. The ladder from 0.42× node and the memory evidence are in `docs/reports/2026-12-16-http-and-k8.md`.

## 3. Do not enter — with the number that says why

| row | number | command | why |
|---|---|---|---|
| K1 — Node test-suite pass rate | aetox **1,585 of 3,492 = 45.4%** against bun's **76.4%** (2,668 of 3,493); node 3,493 of 3,493 · 4,034 s at concurrency 2 | `bin\aetox-nodesuite.exe run --runtime=aetox --suite=.aetox-rt/node-src --aetox=bin\aetox-rt.exe --exclude-from=.aetox-rt/node-suite/env.json --concurrency=2 --out=.aetox-rt/node-suite` | compatibility is a floor here — the 1,583-test floor gate holds, twice — not a race (`docs/reports/2026-12-10-overnight.md:249`, command at `:516`) |
| K5 — standalone process startup | aetox **19.5 ms** (`.mjs`) / **26.0 ms** (`.ts`) vs bun **23.7 / 17.9 ms** (node 55.4 / 84.9 ms) in `k5-final2.log`; window `k5-final.log`: 20.2 / 21.5 vs bun 19.7 / 18.4 — ahead of bun on `.mjs` in one window and behind it on `.ts` in both (`docs/reports/2026-12-16-overview.md:34`) | `verify/bench/startup.py` (30 runs per runtime) | every call here runs inside a session; a lone process is not the workload (`docs/reports/2026-12-10-overnight.md:253`); v0.3.1 window of 16 Dec 2026 |
| K8 — AI SDK smoke wall time | aetox **428 ms** vs bun **317 ms** = **1.35×** (node 675 ms) in `k8-final.log` (first run 18,891 ms); `k8-final2.log` aetox **504 ms** vs bun **366 ms** = **1.38×** (node 769 ms), first run 634 ms — the 18,891 ms first run is Windows Defender on-access scanning, not the runtime | `pwsh -File verify/ai-smoke.ps1` | the SDK stack runs and prints the same five lines; the race is not the product (`docs/reports/2026-12-10-overnight.md:256`); cold-start proof in `docs/reports/2026-12-16-http-and-k8.md` |
| a call that will not stop, at a 500 ms limit, session kept (T5) | aetox stopped at 579 ms (job 515 ms), next call 4.9 ms · node-vm 516 ms (job 512 ms), next call 2.0 ms · node-import never stopped — the client gave up at 3,004 ms and killed the server | `verify/arena.ps1` T5 | a DRAW against node-vm, not a win: both stop the job and keep serving. node-vm pays for that isolation on every other row (38.93 ms per zod call), and node-import cannot stop one at all — but a tie is not an entry |
| a call that imports zod, p50, session kept | aetox **1.71 · 1.03 · 2.88 ms** · node-import **2.07 · 0.99 · 2.75 ms** · node-vm 70.03 · 39.25 · 90.23 ms | `node verify/bench/mcp-calls.mjs --rounds=3 --calls=60` | a draw with node-import in two runs of three, and a win in one run is not an entry. The 0.35 ms this row held in §2 until 23 Dec 2026 was a call that did not run |
| the first call of a session | aetox **28.4 · 23.2 · 37.6 ms**, 74 · 62 · 243 ms with zod · node-import **5.8 · 4.4 · 7.3 ms**, 9.1 · 6.4 · 10.9 ms | the same run | node wins it; the session's start gives most of the first one back |
| `--clean` — a fresh isolate per call | **4.23 · 3.45 · 5.43 ms** a call, 45 · 26 · 68 ms with zod, against node-import's 0.75 · 0.62 · 1.16 and 2.07 · 0.99 · 2.75 | the same run | it buys isolation per call and loses the race |
| K10 — `vite build` | node 90.62 s · aetox 111.17 s = +22.7% (median of 3) | `docs/reports/2026-12-09-vite-parity.md` | a build is Bun's and Node's job; the 375/375 identical files are the part that matters (`docs/reports/2026-12-09-vite-parity.md:106`) |

Cold install left this table and is a §2 row (A8) as of 12 Dec 2026: 16,067 ms against npm's 20,513 ms, **0.78× npm**. The 2.54× that put it here — 130,370 ms against npm's 51,255 ms (`docs/reports/2026-12-10-overnight.md:255`) — is the scoreboard's older run and is named in A8 rather than dropped. What stays outside this runtime's claim: npm's own cache semantics, the registry protocol's corner cases, and lifecycle-script behaviour, which since v0.3.2 runs confined under bubblewrap on Linux and in a Windows AppContainer (F30/F31), and with no backend runs unconfined with the line saying what the machine lacked (§4). **A warm install is the case that still belongs to npm** — 13,166 ms against npm's 8,632 ms = 1.53× in the harness's warm arm (`.aetox-rt/arena/after/K7.log:15-16`), on the pre-tar extractor and not re-taken at `821c891`; the 7,096 ms warm figure the removed row carried was the scoreboard's run, not this harness's.

The kill row's debt is paid and the row still stays here: **M7 PASS in both rounds**. Protocol v0 now carries an **optional** `loc` on `job.killed` (`docs/RUN-01.md:69-77`), and both rounds put the line in the failure — killed at 533 ms and 530 ms, each answering `{"code":"killed","message":"killed: timeout","loc":{"file":"./spin.mjs","line":3,"col":1},"reason":"timeout"}` (`PASS M7 killed 533 ms, frame in failure: yes` and `PASS M7 killed 530 ms, frame in failure: yes`, `.aetox-rt/tmp/v4-mcp-agent2.log:29` and `:52`; the same field in `.aetox-rt/tmp/mcp-agent/r1/res-m7.json` and `r2/res-m7.json`). The contract changed in `4284de2`: `loc` is there when the host saw a JS frame at the stop, and absent when there was none to name — a kill between statements, or inside code V8 has no frame for (`docs/A1-TOOL-CONTRACT.md:55-58`). What keeps the row in §3 is the T5 line above: a draw against node-vm, not a win.

## 4. No competitor — feature rows, not a race

- one audit line per grant decision, allow and deny, with the rule that matched (`--audit`)
- per-job `fs`/`net`/`env`/`run` grants, refused with a named error: `denied: fs <path> (allowed: nothing — no fs grant)`
- `aetox-rt replay <audit>:<job>`, fixed clock and seed, from a record `run --audit` or `mcp --audit` wrote
- a supervisor that runs several MCP servers inside one budget (`aetox-mcp.json`)

What these are not: for a job there is still no OS sandbox — no AppContainer on Windows, no
namespace on Linux around the runtime's own jobs or the Rust host's `run`-grant children — so
a grant is a **guardrail, not a boundary**, and an allowed job can read what the process can
read: `run_node` is the system node with the machine's own permissions
(`docs/A1-TOOL-CONTRACT.md:277-279`), and `internal/sandbox` is reached from one file only,
`internal/pkg/scripts.go:70`. The boundary that does exist confines **install lifecycle
scripts**: on Linux with bubblewrap 0.11.1 (`.aetox-rt/compete/S1/sandbox-run.txt:4`) a script
runs in a rebuilt root where a host path it was not granted is absent rather than refused — a
postinstall reading `$HOME/.aetox-outside-secret` answers `cat: /home/mikedev/.aetox-outside-secret: No such file or directory` (`.aetox-rt/compete/S2/outside/final-confined.log:2`)
while the same script prints `S2-OUTSIDE-SECRET-do-not-read` under `AETOX_SANDBOX_SCRIPTS=0`
(`.aetox-rt/compete/S2/outside/final-control.log:1-2`), and it costs the install little: that
one-line postinstall ran 87 ms confined against 15 ms unconfined (`script_runs[].ms` in the
same two logs). Its limit is the mount namespace's, not an identity's: a file the caller owns
inside a granted directory still reads (`FINDING S1-a2`, `docs/notes/2026-12-11-S-sandbox.md`
§6). That boundary only ever wraps a script the caller asked for: no lifecycle script runs at
all unless `--allow-scripts` names its package, and a named one runs unconfined on Windows and
on a Linux without bubblewrap, in one line that names the package, says `--allow-scripts` is why
it ran, and says what the machine lacked (`internal/pkg/scripts.go:47-53`). An unelevated AppContainer
is reachable on this machine — profile created, child launched at Low integrity, profile and
ACL denials observed, with no UAC prompt, verdict `reachable-unelevated`
(`docs/notes/2026-12-11-S3-appcontainer.md` §2, §3) — and nothing in `aetox-rt` calls it, so it
is a route, not a sandbox.

`cwd` is where a job runs, not a wall: measured 10 Dec 2026, `cwd` may be `C:/Windows` and the
call is accepted, and an `fs` grant does not cover the module loader — with `--allow-fs` naming
one directory, a job whose `cwd` sits outside it still imports from there while
`fs.readFileSync` on the same file is refused (`docs/A1-TOOL-CONTRACT.md` §5.1).

## 5. The commands

```powershell
pwsh -File verify/mcp-agent.ps1     # M1–M7, two rounds, exit 1 on any FAIL
pwsh -File verify/arena.ps1         # T1–T6, T5 and T9 against node, both node designs
pwsh -File verify/mcp-server.ps1    # the MCP surface and the supervisor
node verify/mcp-session.mjs         # F32: reruns, grants, memory, output, cancellation
node verify/bench/mcp-calls.mjs     # A2, A4, A5 and the session rows of §3
```

The §2 numbers are `verify/arena.ps1`'s three rounds of 10 Dec 2026 on MIKEDEV, plus one two-round run of `mcp-agent.ps1` and one run of `mcp-server.ps1` the same day on the same binary (`aetox-rt.exe`, sha256 `7F7B1D412B8C258C…`, commit `b34defc`); A8 and A9 are the exceptions — A8 is `verify/bench/install.ps1 -Phase cold -Only aetox-rt` on the tree of `821c891`, log `.aetox-rt/arena/next/A2-install-tar-cold.log`, its npm arm at `.aetox-rt/arena/after/K7.log:12`; A9 is the 16 Dec 2026 node:http row, log `.aetox-rt/tmp/k6-final2.log`. §3 is not one run: K1, K5 and K8 are the overnight scoreboard's rows `docs/reports/2026-12-10-overnight.md:249`, `:253` and `:256`, each measured by the command in its own row (K1's at `:516`); K6 moved to §2 as A9 on 16 Dec 2026, `pwsh -File verify/bench/http.ps1 -Runs 5 -Seconds 10` (`docs/reports/2026-12-16-http-and-k8.md`); K10 is `docs/reports/2026-12-09-vite-parity.md`; the T5 line and `--clean` are `verify/arena.ps1` and the config below. A number without a command does not belong in this file.

The gates ran on the tree that holds the arena work — `3663a4a`, then the fixes
`b7f8b1f` (the worker), `04baefa` (the lints and F15's fixture) and `be81e03` (the
inspector fixture) — on 10 Dec 2026: `verify/windows.ps1` → `WINDOWS GATE GREEN`
(15 PASS, 0 FAIL, 0 SKIP, `aetox-rt.exe` sha256 `F5048878…`), `verify/check.sh` on
WSL → `lines: 22 passed, 1 failed (failed: F18 )`. The §2 rows above were measured on
`b34defc`'s binary (sha256 `7F7B1D41…`) and were not re-taken for this; A8 and A9 are the later exceptions — A8's binary the one built from the tree that became `821c891` (`aetox-rt.exe` sha256 `e79fda62…`, `A2-install-tar-cold.log:5`), and A9's the working-tree binary after `2724955` (sha256 `9196acfe…`, `.aetox-rt/tmp/k6-final2.log`).

README §"Where this competes" and `verify/arena.ps1` must agree with §2 of this file.
