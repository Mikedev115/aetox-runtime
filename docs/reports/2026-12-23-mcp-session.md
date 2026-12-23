# The MCP session, corrected — 23 Dec 2026

`run_js` in its default session did not do what its contract said. This page is what was
wrong in v0.3.2, what a call does now, and the numbers taken again with a counter that
only accepts calls that ran.

## What was wrong, and what checks it now

`node verify/mcp-session.mjs` (F32 on both gates), 49 cases, no npm package needed.

| in v0.3.2 | now | cases |
|---|---|---|
| A file that had run was not run again: the second call answered `ok:true` with an empty `stdout`, and an edit, or a fix, was not seen | every call runs the entry and the project files behind it from disk; packages stay loaded until one of their files changes | R1–R10 |
| A call's `allow_fs`, `allow_net` and `allow_env` were **added** to the session's grants, so a call could grant itself anything | the session's flags are a ceiling; a call that asks for more is refused by name | G1–G11 |
| `run_tests` handed the tests the whole environment | only granted names, and seven harmless ones, have a value | T1, T2 |
| Buffers were outside every limit: 768 MB under `max_heap_mb: 64` succeeded | `max_rss_mb` (256) stops the host at the limit | M1–M5 |
| `stdout` was returned whole: 100,000 lines was 3.8 MB into the model's context | 32 KB a stream, both ends kept, the cut counted | O1–O4 |
| `notifications/cancelled` was ignored, and `ping` waited for the running call | both are taken while a call runs | C1–C4 |

One more was found by the gate itself: a job that started right after another was stopped
could be handed to the realm that was closing, and was never run or answered. The realm is
now forgotten before the stopped job reports that it is done.

`aetox-rt run --audit` also wrote no job record in v0.3.2, so `aetox-rt replay` of a CLI run
answered `no job record` (`verify/mcp-server.ps1` C). It writes one now, before the job
starts; F25 and section C check it.

## The numbers

`node verify/bench/mcp-calls.mjs --rounds=3 --calls=60 --old=<v0.3.2 aetox-rt.exe>` on
MIKEDEV (Windows 11, 16 logical cores, node v22.23.2), the arms taking turns inside each
round. Every job prints a random number; `ran` counts the answers that carry a new one.
Memory is the whole process tree's.

**`hello.mjs`**

| arm | ran | p50 ms | p90 ms | first ms | start ms | tree MB |
|---|---|---|---|---|---|---|
| aetox v0.3.2 | **3/180** | 0.54 | 0.65 | 30.0 | 12.2 | 27.1 |
| aetox now | 180/180 | **0.92** | 1.20 | 37.6 | 14.5 | **27.9** |
| aetox now, `--clean` | 180/180 | 5.43 | 6.69 | 31.5 | 14.9 | 26.1 |
| node, `import()` | 180/180 | 1.16 | 1.81 | 7.3 | 433.8 | 56.5 |
| node, `vm` | 180/180 | 1.75 | 2.47 | 9.6 | 421.0 | 63.8 |

**`zod.mjs`** (imports zod, one parse)

| arm | ran | p50 ms | p90 ms | first ms | start ms | tree MB |
|---|---|---|---|---|---|---|
| aetox v0.3.2 | **3/180** | 0.90 | 1.44 | 196.9 | 12.3 | 33.7 |
| aetox now | 180/180 | **2.88** | 3.61 | 243.2 | 15.5 | **35.0** |
| aetox now, `--clean` | 180/180 | 68.39 | 91.63 | 111.4 | 16.8 | 32.6 |
| node, `import()` | 180/180 | **2.75** | 3.92 | 10.9 | 406.9 | 62.1 |
| node, `vm` | 180/180 | 90.23 | 105.58 | 81.2 | 531.6 | 266.6 |

**The second run**, half an hour later on the same binary with the machine quieter
(no `--old`). Both sides halve; the ratios hold:

| arm | `hello` ran | p50 ms | first ms | start ms | tree MB | `zod` ran | p50 ms | first ms | tree MB |
|---|---|---|---|---|---|---|---|---|---|
| aetox now | 180/180 | **0.45** | 23.2 | 10.5 | **27.8** | 180/180 | **1.03** | 62.2 | **34.8** |
| aetox now, `--clean` | 180/180 | 3.45 | 24.3 | 10.0 | 26.0 | 180/180 | 26.03 | 52.7 | 32.2 |
| node, `import()` | 180/180 | 0.62 | 4.4 | 221.9 | 56.4 | 180/180 | **0.99** | 6.4 | 62.0 |
| node, `vm` | 180/180 | 1.09 | 5.1 | 216.8 | 63.7 | 180/180 | 39.25 | 35.9 | 262.2 |

**A third run**, 24 Dec 2026, on the v0.3.3 release build (`bin\aetox-rt.exe` sha256
`3513773c…`), which also carries the replay fix:

| arm | `hello` ran | p50 ms | first ms | start ms | tree MB | `zod` ran | p50 ms | first ms | tree MB |
|---|---|---|---|---|---|---|---|---|---|
| aetox 0.3.3 | 180/180 | **0.51** | 28.4 | 13.2 | **27.9** | 180/180 | **1.71** | 73.9 | **35.0** |
| aetox 0.3.3, `--clean` | 180/180 | 4.23 | 29.9 | 11.5 | 26.1 | 180/180 | 45.17 | 72.4 | 32.6 |
| node, `import()` | 180/180 | 0.75 | 5.8 | 300.9 | 56.3 | 180/180 | 2.07 | 9.1 | 61.8 |
| node, `vm` | 180/180 | 1.54 | 7.3 | 320.3 | 63.8 | 180/180 | 70.03 | 55.0 | 266.1 |

What the first two say (the third agrees, but for a zod row it wins by 1.21×):

- a small call: 1.26× and 1.38× faster than node's `import()`;
- a call that imports zod: a draw both times, inside 5%. Part of it is asking whether zod's
  files changed, which node's server does not ask and answers stale;
- memory: 2.0× smaller than node for `hello`, 1.8× for zod;
- the first call is where this runtime loses: 23–38 ms against 4–7, and 62–243 against
  6–11 with zod, paid back by a start of 10–15 ms against 222–434.

`verify/arena.ps1 -Rounds 1 -AllowNoisy`, with the MCP SDK's own client and the corrected
sampler, points the same way: T1 0.70 against 0.81 ms, T2 1.49 against 1.91, one session
36.1 against 67.1 MB at its peak, ten sessions 353 against 630 MB, start 27.6 against 231 ms
(that client's own connect is in it). One noisy round is a direction, not a row.

## What this withdraws

- **"0.30 ms, 1.80× faster" and "0.35 ms, 2.75× faster"** (`docs/ARENA.md` A2, A3, and
  README): the clock was right and the call did nothing. `node`'s side of the same table
  did run its entry every time.
- **"6.70 MB, 9.79× smaller" and "66.50 MB, 9.25×"** (A4): the sampler read the front
  door's process and not its child, the host, which is the one that holds V8.
- **"54–59× faster than a process per call"** (A1) rested on the same 0.33 ms.

`verify/arena.ps1` and `verify/mcp-agent.ps1` now sample the tree, and the arena's client
counts an answer with no output as not ok.

## Still open

- `globalThis` and the built-in prototypes still outlive a call in the default session.
- `run_build` cannot be interrupted, and `run_tests` has no memory limit of its own.
