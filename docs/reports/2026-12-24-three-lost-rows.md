# The three rows v0.3.4 lost — 24 Dec 2026

On `perf/first-call-and-idle` (v0.3.4 and the working tree), MIKEDEV, Windows 11, 16 logical cores,
node v22.23.2, bun 1.4.5. Every table is arms taking turns inside one round. "Quiet" means a round
counted only when the rest of the machine was under the limit given; other work was running that day.

## Where they stand

| | v0.3.4 | now | the other | |
|---|---|---|---|---|
| **A one-line `.mjs`** | 15.31 ms | **13.46** | 15.05, bun | won, 1.12× |
| **A one-line `.ts`** | 15.86 ms | **13.76** | 15.17, bun | won, 1.10× |
| **A session that has not run anything**, resident | 20.6 MB | **5.1–5.7** | 5.4, v0.3.3 | level with v0.3.3 |
| **First call, importing zod** | 23.2–23.7 ms | **5–6** | 4.5–5.3, node | **level at best, not won** |
| The same, a zod node has not loaded | 68.8 ms | **19.3** | 205, node | won, 10× (loaded machine) |

Startup: 230 quiet rounds of 235 (under 35 % busy); repeated on the final binary, 91 of 118 (under
60 %): 18.23 against bun's 20.36, and 18.47 against 20.66 for `.ts`.

**Why the zod row flatters node.** The node arm is an MCP server on the official SDK, and the SDK
imports the project's zod for itself. Its "first call that imports zod" imports a package that is
already loaded and evaluated. `verify/bench/mcp-calls.mjs` now has a second row, `zod-own.mjs`, with a
copy that no server has loaded.

**The zod number was taken quiet before the last change** (one graph per import, below). The final
binary was only measured on a saturated machine: 16.5 ms against node's 17.5, 19 rounds.

## What it costs

- **Private memory of a waiting session went up**, 9.8 MB to about 16: the linked packages are in it.
  What fell is the resident set, which is what the row counts. The rest is on the system's standby and
  modified lists, for whoever needs it.
- The first session of a project, or the first after its packages change, is as slow as before.
- On Linux the resident set does not shrink; there is no such call for a process's own pages.

## What made the difference

- **The prelude's text is no longer in V8's heap.** V8 reads it in the binary, as an external string.
  The startup snapshot went from 1,658,896 bytes to 896,312.
- **`run` finds, reads and transforms its entry while V8 starts**, on the thread that used to wait.
- **V8 gets four helper threads, node's default**, in place of one per core.
- **A session rehearses.** Before the first call its realm runs a line of its own, and links the
  packages this project's calls imported last. It evaluates none: a package's top level runs in the
  call that imports it. Files are looked at again when the call comes.
- **Then it rests.** The working set is given back and the rehearsal repeated, which leaves the pages
  a call touches. A session after its calls is smaller too: 23 MB to about 12.

## Tried, and left out

A static C runtime, ending by `TerminateProcess`, larger semi-spaces, no bytecode flushing, reading
the packages' pages back on another thread: none moved a number.

## Checked

Windows 19 of 19 lines, unit tests 55 of 55, MCP session 70 of 70 on Windows and Linux. A1–A7 are new;
with the look at the files taken out, A4, A5 and A6 fail.

`verify/check.sh` on Linux first read 20 passed, 3 failed, 2 skipped, and none of the three was this work:

- F18, the golden is older than the harness frontend. Compared by hand: 341 of 341 files the same as node's.
- F23, node answered `terminated 0` once under load. Six runs of each since: the same answer.
- F31, `/tmp` was full. With a temporary directory elsewhere: 9 passed, 0 failed.

## The release build, later that day

v0.3.5, `bin\aetox-rt.exe`: Linux 23 passed, 0 failed, 2 skipped, with a temporary directory that has room
and F18's golden taken again from commit `227f751d4` of the harness (339 of 339). Windows 19 of 19.

Interleaved, all from `D:`, 49 quiet rounds: `.mjs` 22.4 ms, bun 25.3, v0.3.4 25.3; `.ts` 22.7, 25.8, 26.4.
First call with zod 8.2 against node's 8.2; with a zod of its own 9.0 against 93.7. Waiting 5.6 MB, after its
calls 8.4 (v0.3.4: 20.2 and 23.0).

**One path on this machine is slow.** The same bytes start 5 ms later as `bin\aetox-rt.exe` than under any
other name or directory, `version` included and with the same page faults, and the file that was there is
fast once moved away. So it is the path, and not the program; what does it was not found. It makes
`verify/bench/startup.py` answer for bun by default (17 rows of 18). Pointed at the same bytes beside it,
`--rtd bin\zz-copy.exe`, it answers for aetox-rt in 7 of 8.
