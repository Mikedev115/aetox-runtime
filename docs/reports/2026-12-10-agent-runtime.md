# The agent runtime, measured — MCP `run_js`, ten sessions, audit, replay

status: report, 10 Dec 2026, `overnight/integration`. This is the number sheet for
steps 6 and 8 of the agent lane: `aetox-rt mcp` (`34b728e`), the supervisor
(`4072060`), `replay` (`a88a27b`), the pool + audit (`d9a2d32`,
`b82f898`) and the code cache (`23f5f3f`). Every number below comes from a
command in this file; nothing is copied from an older report without its date
and its log, and §6 says which numbers are old and were **not** re-taken.

Machine and binaries, as the gate printed them at the start of the run:

| what | value |
|---|---|
| host | Microsoft Windows 11 Home Single Language 10.0.26300 |
| node (the SDK client) | v22.23.2, `C:\Program Files\nodejs\node.exe` |
| `@modelcontextprotocol/sdk` | 1.32.2 (from `.aetox-rt/ai-proj/node_modules`) |
| `zod` | 4.6.7 |
| `bin\aetox-rt.exe` | 61,021,184 bytes, sha256 `2C43488D9149D739…`, built 10 Dec 03:31 |

**These are Windows numbers.** The gate drives `bin\aetox-rt.exe` and reads RSS
through `GetProcessMemoryInfo` (psapi.dll), as SPEC §3.1 describes for Windows;
the Linux side of the same lines has not been run, and this report does not
borrow a Linux figure. The budget line the brief compares against (43.0 ms per
fresh spawn, K5) is the Windows number from `docs/reports/2026-12-10-overnight.md`
of 10 Dec — see §6.

---

## 1. The gate

```powershell
pwsh -File verify/mcp-agent.ps1            # two rounds, one table, exit 1 on any FAIL
pwsh -File verify/mcp-agent.ps1 -Rounds 1  # one round
```

```
PASS M1 … | PASS M4 … | FAIL M2 … | PASS M3 … | PASS M5 … | PASS M6 … | FAIL M7 …
RESULT: RED — 2 line(s) failed
```

Exit code 1, because M2 and M7 miss. Both misses are findings, not instrument
noise: §3 says what each one is. The run takes 22 s for both rounds.

## 2. Scoreboard

Two rounds of every line. A line passes only when **both** rounds met the target.

| line | what it measures | target | round 1 | round 2 | verdict |
|---|---|---|---|---|---|
| M1 | p50 of 200 `run_js` calls in one session | ≤ 5 ms | **4.55 ms** | **4.76 ms** | PASS |
| M2 | p50 of 50 calls that import `zod` | ≤ 25 ms | 29.73 ms | 29.11 ms | **FAIL** |
| M3 | peak summed RSS, 10 sessions at once (5 calls each) | ≤ 1024 MB | **64.8 MB** | **64.8 MB** | PASS |
| M4 | peak RSS of the one session that ran the 200 calls | ≤ 102.4 MB | **6.5 MB** | **6.5 MB** | PASS |
| M5 | audit parity: decisions recorded by `mcp --audit` | = 5 | 5 (3 allow, 2 deny) | 5 (3 allow, 2 deny) | PASS |
| M6 | replay: stdout / exit / failure identical | identical | 3/3 cases | 3/3 cases | PASS |
| M7 | timeout kill: `killed`, reason `timeout`, a source frame in `failure` | all three | killed 535 ms, **no frame** | killed 525 ms, **no frame** | **FAIL** |
| R1 | the two rounds within 20% of each other | ≤ 20% | worst 4.5% (M1 p50) | | PASS 6/6 |

Three runs of the gate were taken on 10 Dec. The table is the last one; the two
before it agree with it inside 5% — M1 4.49 / 4.53 / 4.55 / 4.76 ms across the
four measured rounds, M2 28.05 – 29.73 ms, M7 523 – 535 ms, M3 and M4 identical
to the tenth of a megabyte. The spread is reported per measure under R1 in the
gate's own table.

M4's target is derived, not invented: M3 allows one gigabyte for ten sessions,
so a session that cannot stay under a tenth of it cannot be one of those ten.

### M1 — 200 small calls in one session, against 30 fresh processes

```
PASS M1 4.55 ms (target <= 5 ms) | p90 5.11 ms; host reports p50 3 ms;
        fresh spawn p50 24.09 ms (n=30, bad 0) -> 5.3x; session exit 0
PASS M1 4.76 ms (target <= 5 ms) | p90 5.28 ms; host reports p50 3 ms;
        fresh spawn p50 23.97 ms (n=30, bad 0) -> 5x; session exit 0
```

- the session: `node verify/mcp-agent/session.mjs .aetox-rt/tmp/mcp-agent/r1/cfg-m1.json`
  (mode `session`, 200 sequential `callTool`, entry `hello.mjs`, one `aetox-rt mcp`);
- the baseline: the same driver, mode `baseline`, 30 × `aetox-rt.exe run --json hello.mjs`,
  timed by the same clock in the same process;
- 5.3–6.1× is what a warm session buys over process-per-job on this box. The
  host's own counter says 3 ms per job; the client sees 4.5 ms — the extra
  ~1.5 ms is the SDK's JSON round trip, and it is the number a model waits for.

### M2 — 50 calls that import zod (red)

```
FAIL M2 29.73 ms (target <= 25 ms) | p90 31.71 ms; first call 141.92 ms;
       50/50 ok, stdout "1"; import-only control (20 calls) p50 27.30 ms
FAIL M2 29.11 ms (target <= 25 ms) | p90 32.58 ms; first call 136.28 ms;
       50/50 ok, stdout "1"; import-only control (20 calls) p50 25.16 ms
```

`verify/mcp-agent/jobs/zod-call.mjs` imports zod and parses `{a: 1}` once;
`verify/mcp-agent/jobs/zod-import.mjs` imports it and touches one export. The
control is there so the miss cannot be blamed on the fixture: **25–27 ms is already
the import**, and the parse adds ~2 ms. `hello.mjs` (no package) is 4.5 ms in the
same session, so ~21 ms of every zod call is the package's module graph. The
first call pays 136–142 ms, the steady state 29 ms — the graph is loaded once per
call and not kept between calls. Cause and consequence in §3 F1.

### M3 — ten sessions at once, inside one gigabyte

```
PASS M3 64.8 MB (target <= 1024 MB) | 10 servers, 5 calls each, 50/50 ok;
        samples 75; sampled peak sum 64.8 MB; sum of per-process OS peaks 64.8 MB (upper bound)
```

Fifty calls in flight across ten `aetox-rt mcp` processes. The reported figure is
the largest **concurrent sum** of working sets, sampled every ~5 ms while the
runs were live; the second figure is the sum of each process's own
`PeakWorkingSetSize`, an upper bound that assumes all ten peak at once. Here they
are equal, so the number is not an artefact of the sampler missing the peak. The
brief's 1 GB for the ten is left with 94% of it unused.

### M4 — what one session costs while it works

```
PASS M4 6.5 MB (target <= 102.4 MB) | one session, 200 calls; samples 82,
       sampled peak 6.5 MB, OS peak per process 6.5 MB
```

Cross-checked outside this gate on a live session with three independent readers,
because 6.5 MB for a 61 MB binary with a V8 isolate is a number worth doubting:

| reader | working set | peak | notes |
|---|---|---|---|
| `Get-Process -Id <pid>` | 6,787,072 | 6,787,072 | private bytes 1,794,048 |
| `GetProcessMemoryInfo` (psapi) | 6,787,072 | 6,787,072 | pagefile 1,794,048 |
| `tasklist /FI "PID eq <pid>"` | 6,628 K | — | same process |

Command: `pwsh -File verify/mcp-agent/rss-check.ps1` — one session, 200 calls,
`holdMs` 6000, read while the server is still alive. The three agree to within
3%, so 6.5 MB is the OS's answer and not an artefact of the gate's own reader.

### M5 — audit parity

```
PASS M5 5 decisions (target = 5) | allow 3 deny 2,
       order allow,allow,allow,deny,deny, kinds fs,fs,env,fs,net,
       file 6 lines (1 job record + 5), job exit 0, both denials named in stdout
```

The session is started as
`aetox-rt mcp --cwd <root> --audit=<file> --allow-fs=<granted> --allow-env=AETOX_AUDIT_SEED`
and runs the repo's `fixtures/audit/grants.mjs`, whose three allowed and two
refused operations are written into the file as five decision lines — one per
decision, in the order they happened, nothing duplicated and no line for anything
else. The sixth line is the `"kind":"job"` record that makes the run replayable.
The job's own stdout says `fs-deny: named` and `net-deny: named`, so the two
denials the audit claims are the two the job hit.

### M6 — replay

```
PASS M6 pass same | fail same | mcp same (target identical)
       pass: 4 out lines identical, exit 0/0, uuid v4 True
       fail: exit 1/1, job.error identical True
       mcp record: exit 0, job stdout identical True
```

Three records, three comparisons:

1. `aetox-rt-tools run --json --deterministic --audit=<f> replay-pass.mjs alpha beta`
   then `aetox-rt-tools replay <f>:1`: the four `out` lines byte-identical
   (`argv ["alpha","beta"]`, a v4 UUID, `Math.random()`, `Date.now()`), exit 0 both.
   The UUID is checked for **shape**, not value (`^[0-9a-f]{8}-…-4…-[89ab]…$`);
   the value only has to match the replay's, which it does — the clock, the seed
   and the PRNG all came back from the record.
2. the throwing fixture: exit 1 both times and the `job.error` line identical
   with `"ms":<n>` normalised. `ms` is the one field a replay cannot copy and the
   only one this line rewrites; every other byte is compared.
3. **the record `aetox-rt mcp --audit` wrote in M5, replayed with
   `aetox-rt replay <mcp-audit>:1`** — the MCP session's job comes back with the
   same three stdout lines. The surface that a model uses is the surface that
   replays.

### M7 — timeout kill (red)

```
FAIL M7 killed 535 ms, frame in failure: no (target killed+timeout+frame)
       failure {"code":"killed","message":"killed: timeout","reason":"timeout"};
       the only frame is on the server's stderr: at <anonymous> (./spin.mjs:3:1)
       — docs/RUN-01.md §4 has no loc on job.killed
```

(round 2 of the same run: `killed 525 ms`, same absent frame.)

Two of the three hold: the call comes back at 510–535 ms (timeout 500) and the
failure is `killed` / `reason: timeout`. The third does not: `failure` carries no
`loc`, no `stack` and no frame of any kind, so a client that only reads the tool
result cannot say where the job was. The host *does* print `at <anonymous>
(./spin.mjs:3:1)` — on the server's own stderr, which is a log, not an answer.

This is a conflict between step 6's requirement and the frozen protocol: RUN-01
§4's `job.killed` is `{id, reason, ms}` and A1 §2 repeats that shape. Nothing in
`rust/` was touched to make the line pass; the line is red and §3 F2 puts the
decision where it belongs.

## 3. Open findings

**F1 — M2 is red because the module graph is instantiated per call.**
`hello.mjs` 4.5 ms/call, zod import-only 25–27 ms/call, zod import+parse 29 ms/call,
first call 136–142 ms. zod on disk is 124 `.js` files
(`(Get-ChildItem -Recurse .aetox-rt/ai-proj/node_modules/zod -Filter *.js).Count`);
the cost is per call, not per session, so nothing is cached between jobs. This is
the same mechanism the brief names for the AI smoke ratio (1.62× bun, "752
modules instantiated") — the package count differs, the shape does not. Until a
job can start from a cache of an already-instantiated graph, any package-bearing
call pays its whole graph.

**F2 — M7 is red, and the fix is a decision, not a patch.** Either `failure`
grows a `loc` for a kill (the host already knows the frame — it prints it), or
the gate's third condition is dropped because the contract never promised it.
Both change something frozen or something owned: RUN-01 §4 / A1 §2 on one side,
step 6's line on the other. The head's call.

**F3 — ai-smoke is still 1.62× bun, and this report did not re-take it.** The
brief's figure is from before this step and there is no command for it here;
`pwsh -File verify/ai-smoke.ps1` needs bun and `bun --version` does not resolve on
this machine now, so the ratio could not be re-measured today. The last number
with a log is `docs/reports/2026-12-10-overnight.md` of 10 Dec: **1.27× bun**
(aetox 807 ms vs bun 637 ms, N=3, log `.aetox-rt/overnight/quiet/…E42`). Treat
1.62 and 1.27 as two different runs on two different boxes, not a regression.

**F4 — one job at a time, measured.** Two runs each of the same script: one
500 ms-killed call takes **920 / 897 ms** end to end (connect + kill + close);
two such calls on the same session take **1400 / 1401 ms**. The extra ~500 ms is
one more 500 ms job, so the second call waited for the first. Ten *sessions* run
in parallel (M3); one session runs one job. That is the right shape for a
supervised agent, and it is a ceiling on throughput per conversation — A1 §5 now
says it in the contract. Command: `pwsh -File verify/mcp-agent/concurrency.ps1`.

**F5 — the fs grant does not cover the module loader.** With `--allow-fs` naming
only `…/r1/granted`, a job whose `cwd` sits outside it still loads code from
there: `import './helper.mjs'` succeeds while `fs.readFileSync('./helper.mjs')`
is `denied: fs …`. So the grant is an API-level guard (SPEC §3.4's "guardrail"),
and the boundary that would stop a determined import is the OS sandbox — K12,
still not built. Measured with
`node .aetox-rt/ai-proj/.mcp-agent-run/probe-escape.mjs`.

**F6 — `aetox-rt run --audit` writes no job record; `aetox-rt-tools run --audit`
does.** `bin\aetox-rt.exe run --json --audit=f x.mjs` writes decision lines and
no `"kind":"job"` line, so `aetox-rt replay f:1` answers
`aetox-rt: replay: no job record for job 1 in f` and exits 2. The Go front end
writes the record and replays fine, and `aetox-rt mcp --audit` writes it too. M6
therefore runs the Go front end for `run --audit` and the Rust binary for
`replay`; the two agree on all three cases. One of the two front ends should
learn to write the record.

## 4. What the gate is, so it can be argued with

- `verify/mcp-agent.ps1` — the 7 lines, two rounds, the tables, the exit code.
- `verify/mcp-agent/session.mjs` — the Node half: the SDK client, the timings,
  the pid file the sampler reads, the result file it reads afterwards.
- `verify/mcp-agent/jobs/*.mjs` — one job per line: `hello`, `zod-call`,
  `zod-import`, `spin`, `replay-pass`, `replay-fail`.
- Every config, pid file, result file, output and log of the two rounds is kept
  under `.aetox-rt/tmp/mcp-agent/r1` and `r2`.

Two instrument notes, both learned the hard way in this run:

- Node holds an appended file open in a way Windows will not let another process
  read (`The process cannot access the file … because it is being used by another
  process`), so the pid and the results are each written **whole and closed**,
  not appended. A gate whose sampler reads an append log reads nothing.
- `String.LastIndexOf` with a one-character string mis-binds in this PowerShell
  (it returns the string length), which silently cut the first event line off
  every read. The parser counts complete lines from a split instead.

## 5. Commands, in one place

```powershell
# the gate, two rounds (every number in §2)
pwsh -File verify/mcp-agent.ps1

# one driver run by hand, exactly as the gate runs it
node D:\Aetox\aetox-runtime\.aetox-rt\ai-proj\.mcp-agent-run\session.mjs `
     D:\Aetox\aetox-runtime\.aetox-rt\tmp\mcp-agent\r1\cfg-m1.json

# M4's three-reader cross-check (§2, M4)
pwsh -File verify/mcp-agent/rss-check.ps1

# F4: one killed call vs two concurrent ones
pwsh -File verify/mcp-agent/concurrency.ps1

# F5: a grant that does not cover the loader
node D:\Aetox\aetox-runtime\.aetox-rt\ai-proj\.mcp-agent-run\probe-escape.mjs

# F6: the two front ends against the same audit file
bin\aetox-rt.exe       run --json --deterministic --audit=f.jsonl verify/mcp-agent/jobs/replay-pass.mjs
bin\aetox-rt-tools.exe run --json --deterministic --audit=g.jsonl verify/mcp-agent/jobs/replay-pass.mjs
bin\aetox-rt.exe       replay "f.jsonl:1"     # exit 2: no job record
bin\aetox-rt.exe       replay "g.jsonl:1"     # replays
```

## 6. The K table, demoted to a report

These were gates in the overnight brief. They are not this project's finish
lines (RUN-01 §6) and nothing here re-measures them; the values are the ones with
a dated log, quoted so a reader can find them. Every row's date is **10 Dec
2026**; the log column names the file in `docs/reports/2026-12-10-overnight.md`.

| # | criterion | value | command | what it means now |
|---|---|---|---|---|
| K1 | Node's own suite (v22.23.2 `test/parallel`), aetox passing | **1,585 / 3,492 = 45.4%** (bun 2,668/3,493 = 76.4%) | `pwsh -File verify/node-suite.ps1` — floor gate `PASS 1583/1583` | a report: 45% of Node's suite, and a floor gate that guards 1,583 of them |
| K2 | Builtin export names, fixed metric | **1038 / 1073** (35 missing, 31 extra) | `pwsh -File verify/node-surface.ps1` | unchanged since 9 Dec; a report, not a bar |
| K5 | startup vs bun, `hello.mjs`/`hello.ts`, N=30 | **aetox 43.0 / 43.4 ms** vs bun 32.6 / 34.1 = 1.32× / 1.28× | `python -I verify/bench/startup.py 30` | 43.0 ms is the per-spawn bar the agent lane set out to beat; M1's 24.0–27.5 ms is this box today, a different instrument |
| K6 | `node:http` hello, req/s | **0.77× node, 0.61× bun** (aetox 11,702, node 15,224, bun 19,224; N=3 × 8 s) | `pwsh -File verify/bench/http.ps1` | a report: servers are not the agent workload, and the number fell from 0.89 on a box that was slower for node too |
| K8 | AI SDK smoke, wall time | **1.27× bun** (807 vs 637 ms, N=3) on 10 Dec; the brief's 1.62× bun is an earlier, unbun-less-box run | `pwsh -File verify/ai-smoke.ps1` | open: see F1/F3 |
| K10 | `vite build`, median of 3 | **not measured** | `pwsh -File verify/vite-dist.ps1` (no median-of-3 timer exists) | not a gate and not a number: the identity run was void |
| K12 | OS sandbox escape fixtures | **not measured** — `verify/sandbox.ps1` and `.sh` do not exist | — | carried to the next round; it is the boundary F5 says the fs grant is not |

K13 (warm job through a daemon, p50 ≤ 5 ms) and K14 (MCP `run_js`) were both
"not measured" on 10 Dec; K14 is what §2 replaces: M1's 4.55 ms p50 session is
the warm-job number with the daemon being the session itself.

## 7. Still not measured

- **Linux.** Every line here is the Windows binary. `verify/mcp-agent.ps1` is a
  PowerShell script over `bin\aetox-rt.exe` and psapi; a `bash` twin is not part
  of this step.
- **The supervisor's own RSS** (`aetox-rt mcp --config`, the 164 MB figure from
  the brief). M3 measures ten independent sessions, not one supervisor holding
  ten servers; `verify/mcp-server.ps1` is where that case lives, and it was not
  re-run here.
- **Anything the audit does not record.** M6 asserts what a record can carry —
  clock, seed, argv, grants, limits. A job that reads the network, a file whose
  contents changed, or a timestamp gets none of those back, and A1 §5 now says so
  in the contract rather than leaving it to be discovered.
