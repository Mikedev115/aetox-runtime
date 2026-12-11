# Overnight 2026-12-10 — the baseline, and the final report

Step 8 of `docs/specs/2026-12-10-overnight-brief.md`: the K7 bench lands inside
`verify/`, and the scoreboard of §1.2 gets its **Baseline** column from the logs
and commits that exist on `overnight/integration` at `HEAD 79e0acc`
(2026-12-09, MIKEDEV, Windows 11, 16 logical processors). Nothing pushed.

**Scope.** This file holds §Baseline (brief §4 P0.4) and the evidence behind it.
The Final column, §Per lane, §Rejected / reverted and §Next night are step 9's
(brief §10) and are further down this file, from **Step 9 — the final column**. A cell a quiet-window run has not
measured says `not measured` and names the command that will fill it — it does
not borrow the audit's number and present it as this night's.

---

## §Baseline — the scoreboard

| # | criterion | command | baseline value | where it came from | tonight target |
|---|---|---|---|---|---|
| K1 | Node test suite (v22.23.2 `test/parallel`) pass count | `pwsh -File verify/node-suite.ps1` — the count itself: `bin\aetox-nodesuite.exe baseline --runtimes=node,aetox,bun,deno --suite=.aetox-rt/node-src --out=.aetox-rt/node-suite` | **node 3493/3493** (98.4 % of the 3549-test candidate set) · **bun 2668/3493 = 76.4 %** · **aetox 42/3493 = 1.2 %** · **deno 18/3493 = 0.5 %**, all four on one 3493-test included set | `.aetox-rt/overnight/T/baseline-node-suite.log` (run at `git HEAD d7dc65e`, exit 0); the 42 are the floor in `verify/node-suite-floor.json` (`"included": 3493, "passing": 42`); analysis in `docs/reports/2026-12-10-node-suite.md` | measured on aetox, node, bun, deno — **aetox ≥ bun** |
| K2 | Builtin export names (fixed metric) | `pwsh -File verify/node-surface.ps1` | **1038/1073** names across 39 modules, 35 missing, 31 extra | `.aetox-rt/overnight/P0/P0.2-surface-rerun.log:48` (metric fixed in commit `62d07ef`); audit §2.6 has the same 1038/1073 | ≥ 1060 |
| K3 | stdin + raw stdout + MCP stdio | `pwsh -File verify/stdio.ps1` | **STDIO GREEN** — 16 PASS, 0 FAIL (S1 raw text/binary/50 MB/exit/error/`-e`/`-p`/`--json` identity/compile, S2 stdin/readline/readline-promises/for-await/pipe/isTTY/paused/unref) | `.aetox-rt/overnight/S/stdio-final.log` | pass |
| K4 | `aetox-rt run <script>`, `aetox-rt x <bin>` | `pwsh -File verify/scripts.ps1` | **SCRIPTS GREEN** — 12 PASS, 0 FAIL (lifecycle order, env, `.bin` on PATH, args after `--`, exit codes, grants line, `x` local + `x tsc`, vite `run dev` HTTP 200) | `.aetox-rt/overnight/S/scripts-final.log` | pass |
| K5 | Startup vs Bun (`hello.mjs`, `hello.ts`) | `python -I verify/bench/startup.py 30` | **aetox/bun 1.29** (`hello.mjs`: 23.3 ms vs 18.0 ms) and **1.50** (`hello.ts`: 27.0 ms vs 18.0 ms); aetox/node 0.42 and 0.34; N=30 | `.aetox-rt/overnight/P0/startup.log` (at `62d07ef`, builders alive: none). §1.2 quotes the audit's **1.07× / 1.00×** — a different script on a different binary, not re-run; see the disagreement note | ≤ 1.1× |
| K6 | `node:http` hello req/s vs Node and Bun | `pwsh -File verify/bench/http.ps1` | **aetox 17,420 req/s** median (runs 17,149 / 17,420 / 18,396; node 19,662, bun 28,103, deno 21,031) → **aetox/node 0.89**, **aetox/bun 0.62**, N=3 × 8 s, server cores 0–7, load 8–15 | `.aetox-rt/overnight/P0/http.log` (at `62d07ef`). §1.2 quotes the audit's **0.55× node**, measured before the fs work | ≥ 1.0× node, Windows + Linux |
| K7 | Cold install, 7-dep AI project | `pwsh -File verify/bench/install.ps1` | **not measured** — no log; the script had never been in the tree before this step (commit `487fa38`) and was not run | §1.2's **98.4 s vs npm 31.7 s** is audit §2.3 (cold; warm 8.75 s vs 10.0 s), not re-run tonight. Script: `verify/bench/install.ps1` | ≤ npm (Windows) |
| K8 | AI SDK smoke wall time | `pwsh -File verify/ai-smoke.ps1` | **aetox median 1,296 ms vs bun 1,216 ms → 1.07** (runs 1,296 / 1,062 / 1,608, N=3); aetox/node 1.76; aetox first run **59,117 ms**; the three output blocks identical (sha256 `33c521d8…`) | `.aetox-rt/overnight/P0/ai-smoke.log` (at `62d07ef`). §1.2 quotes the audit's **482 ms vs bun 356 ms** — not the same measurement, see the disagreement note | ≤ 1.1× bun |
| K9 | Memory, 179-package import graph | no script exists (brief K9's command is "see lane M"); lane M's M3 owns the 179-package fixture and the snapshot diff | **not measured** | §1.2's **2,386 MB peak heap** is audit §2.7 ← `docs/reports/2026-12-09-vm-realm.md` (HEAD `c79b1df` + work; aetox 178/179 imports, 122 s), not re-run tonight | ≤ 1.5× node, same cwd |
| K10 | `vite build` median of 3 | `pwsh -File verify/vite-dist.ps1` builds node's `dist/` and aetox's from the same tree and compares by sha256; it does **not** time three runs — no median-of-3 timer exists yet | **not measured** | §1.2's **+22.7 % vs node** is audit §2.7 (node 90.62 s / aetox 111.17 s, *before the fs fix*), not re-run tonight | ≤ node |
| K11 | Gates | `pwsh -File verify/windows.ps1` · WSL `AETOX_BROWSER=… AETOX_HARNESS=… bash verify/check.sh` | **Windows: 13 PASS, 0 FAIL, 2 SKIP → `WINDOWS GATE GREEN`** (F25 stdio now green; F26 startup and F27 ai-smoke refused to measure: a cargo/rustc/go/link was alive) · **WSL: 22 passed, 1 failed (F18)** — carried from 2026-12-09, not re-run tonight | `.aetox-rt/overnight/S/windows-gate3.log:17` (`WINDOWS GATE GREEN`; the log carries no commit stamp, written 20:40) · `docs/reports/2026-12-09-gap-gates.md:25-39` for WSL. F18 stays red by decision D4 | no regression |
| K12 | OS sandbox escape fixtures | `pwsh -File verify/sandbox.ps1` (+ `.sh`) — **neither file exists** (lane X writes them, brief §7.2) | **not measured** | §1.2's "no sandbox" is audit §1: permissions are in-process checks only | Linux pass, Windows unelevated prototype |
| K13 | Warm job via daemon, p50 | `pwsh -File verify/bench/daemon.ps1` — **does not exist**; `cmd/aetox-rt` holds no `serve.go`/`mcp.go` (lane D, brief §7.3) | **not measured** | §1.2's "no daemon" | ≤ 5 ms |
| K14 | MCP server `run_js` | `pwsh -File verify/mcp-server.ps1` | **not measured** — no log of that script exists; its subject (`aetox-rt mcp`, the `run_js` tool of `docs/A1-TOOL-CONTRACT.md` §1) is not in the tree. The script itself exists and asserts the *fixture* server's `add` tool (`Case 'K14.mcp' … 'MCP OK'`), and that stdio flow passes inside `verify/stdio.ps1` | `verify/mcp-server.ps1:55`; `cmd/aetox-rt/` (no `mcp.go`); `.aetox-rt/overnight/S/mcp-final.log` for the stdio case | pass |

### Rows the brief's §1.2 did not have

- **K1 now has a number.** §1.2's Baseline cell says "not measured"; lane T
  produced it, and it is the one row that moved from absent to known rather
  than from one number to another: aetox 1.2 % against bun 76.4 %.
- **K2's companion**: the same run prints `31 extra` — names aetox exports that
  Node does not. It is reported separately and is not part of 1038/1073.

### Where the log and §1.2 disagree

§1.2's baseline column quotes the 2026-12-09 audit, measured on an older binary
with different scripts. Where a Phase-0 log exists on this branch, the table
above carries the log, because that is the number the night started from:

| row | §1.2 (audit) | this branch's Phase 0 log | why they differ |
|---|---|---|---|
| K5 | 1.07× / 1.00× vs bun | 1.29× / 1.50× vs bun | different instrument (`fixtures/audit/startup_bench.py` vs `verify/bench/startup.py`), different binary. `startup-strict.log` shows the same run with `--json` exiting 2 — the flag did not exist yet at `62d07ef`, so the logged run used `run <file>` |
| K6 | 0.55× node | 0.89× node | same load generator as the audit (copied verbatim), different binary: the fs work landed between the audit and `62d07ef`. 0.89 is the bar to beat, not a gain this night made |
| K8 | 482 ms vs bun 356 ms | 1,296 ms vs bun 1,216 ms | `verify/ai-smoke.ps1` discards a warmup and medians `-Runs` (default 3); the audit's pair comes from a single 7,200-package install session (§2.4). Both agree on the ratio's order of magnitude (≈1.1–1.4×), not on the absolute |

### What `not measured` means

No log of that exact command exists on this branch, so no number is claimed. For
K7/K9/K10/K12/K13/K14 the last known figure, where one exists, is named in the
same row with its source and marked as not this night's. Every one of them is
settled by a command in §The commands that fill the open cells below.

---

## Evidence

Brief §3 format. Every number in §Baseline has a row here.

| # | claim | command (exact, copy-pasteable) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E1 | K1 aetox passes 42 of 3493 | `bin\aetox-nodesuite.exe baseline --runtimes=node,aetox,bun,deno --suite=.aetox-rt/node-src --out=.aetox-rt/node-suite` | `.aetox-rt/overnight/T/baseline-node-suite.log` | `aetox: 42/3493 pass (1.2%), 3451 fail, 388 excluded, 103.0 s` | 0 (`baseline exit=0`, line 165) |
| E2 | K1 bun passes 2668 (76.4 %) | same command | same log | `bun: 2668/3493 pass (76.4%), 825 fail, 388 excluded, 654.4 s` | 0 (same line 165) |
| E3 | K1 node passes 3493 of the included set | same command | same log | `node: 3493/3493 in the included set (100.0%)` | 0 (same line 165) |
| E4 | K1 deno passes 18 (0.5 %) | same command | same log | `deno: 18/3493 pass (0.5%), 3475 fail, 388 excluded, 174.7 s` | 0 (same line 165) |
| E5 | K1 the runner excluded only what node could not run on this machine | same command | same log | `node: 3493/3549 of the candidate set (98.4%), 56 become env exclusions` | 0 (same line 165) |
| E6 | K1 the floor is those 42, not a subset chosen by hand | (read the file) | `verify/node-suite-floor.json` | `"included": 3493,` / `"passing": 42,` | n/a — a file |
| E7 | K2 surface is 1038/1073 with the fixed metric | `pwsh -File verify/node-surface.ps1` | `.aetox-rt/overnight/P0/P0.2-surface-rerun.log` | `surface: 1038/1073 names across 39 modules, 35 missing, 31 extra` | 0 (`=== exit code: 0 ===`) |
| E8 | K3 every stdio case passes | `pwsh -File verify/stdio.ps1` | `.aetox-rt/overnight/S/stdio-final.log` | `STDIO GREEN` | 0 (derived: the script prints GREEN only when `$fail -eq 0` and then `exit 0` — `verify/stdio.ps1` tail; the log records no exit code) |
| E9 | K3 binary stdout is node's bytes, and `--json` is byte-identical | same command | same log | `PASS S1.binary bytes 1048576 vs node 1048576, sha256 FBBAB289F7F9… vs FBBAB289F7F9…` · `PASS S1.json-identity 12/12 cases byte-identical to aetox-rt-before.exe (ms and peak_heap_mb normalised)` | 0 (same derivation) |
| E10 | K3 the log holds 16 PASS and 0 FAIL | `grep -c '^PASS ' .aetox-rt/overnight/S/stdio-final.log` | same log | `16` (and `0` for `^FAIL `) | 0 |
| E11 | K4 every scripts case passes | `pwsh -File verify/scripts.ps1` | `.aetox-rt/overnight/S/scripts-final.log` | `SCRIPTS GREEN` | 0 (derived the same way — `verify/scripts.ps1` tail) |
| E12 | K4 `x` and `run dev` work against real packages | same command | same log | `PASS S5.x-tsc x tsc --version -> 'Version 7.0.2', node_modules/.bin/tsc under node -> 'Version 7.0.2'` · `PASS K4.vite-dev run dev: HTTP 200 on http://127.0.0.1:5199/ within 90 s; vite printed http://127.0.0.1:5199/` | 0 (same derivation) |
| E13 | K5 `hello.mjs` is 1.29× bun | `python -I verify/bench/startup.py 30` | `.aetox-rt/overnight/P0/startup.log` | `RATIO hello.mjs  aetox-rt/bun  1.29` | 0 (script prints `PASS:` then `return 0` — `verify/bench/startup.py:210-211`) |
| E14 | K5 `hello.ts` is 1.50× bun | same command | same log | `RATIO hello.ts   aetox-rt/bun  1.50` | 0 (same) |
| E15 | K5 the run was quiet | same command | same log | `builders alive: (none)` | 0 (same) |
| E16 | K6 aetox is 0.89× node | `pwsh -File verify/bench/http.ps1` | `.aetox-rt/overnight/P0/http.log` | `RATIO http aetox-rt/node 0.89` | 0 (prints `PASS: http measured for …` then `exit 0`; failure path exits 1) |
| E17 | K6 aetox is 0.62× bun | same command | same log | `RATIO http aetox-rt/bun 0.62` | 0 (same) |
| E18 | K6 the medians behind the ratios | same command | same log | `http aetox-rt  median    17,420 req/s  N=3  runs 17,149 17,420 18,396` | 0 (same) |
| E19 | K8 aetox is 1.07× bun, medians | `pwsh -File verify/ai-smoke.ps1` | `.aetox-rt/overnight/P0/ai-smoke.log` | `RATIO ai-smoke aetox-rt/bun 1.07` | 0 (prints `PASS: node, aetox-rt and bun printed the same 5 lines` then `exit 0`) |
| E20 | K8 the absolute medians and the cold first run | same command | same log | `ai-smoke aetox-rt  first  59,117 ms  median   1,296 ms  N=3  runs 1,296 1,062 1,608` | 0 (same) |
| E21 | K8 the three runtimes printed the same blocks | same command | same log | `PASS: node, aetox-rt and bun printed the same 5 lines` | 0 (same) |
| E22 | K11 the Windows gate is green tonight, with F25 in it | `pwsh -File verify/windows.ps1` | `.aetox-rt/overnight/S/windows-gate3.log` | `PASS F25 stdio: STDIO GREEN` (line 13) … `WINDOWS GATE GREEN` (line 17) | 0 (derived: `verify/windows.ps1` tail prints GREEN only when `$fail -eq 0`, then `exit 0`) |
| E23 | K11 F26/F27 did not measure, by design of the protocol | same command | same log | `SKIP F26 startup: refused to measure — a cargo/rustc/go/link process is alive (re-run in a quiet window)` | 0 (same derivation; a SKIP is not a FAIL) |
| E24 | K11 WSL is 22/23 with F18 the only red — **not re-run tonight** | `AETOX_BROWSER=… AETOX_HARNESS=… bash verify/check.sh` | no log tonight; `docs/reports/2026-12-09-gap-gates.md:29` | `lines: 22 passed, 1 failed (failed: F18 )` | n/a — carried from the 2026-12-09 report, which records `WAVE A GREEN` |
| E25 | K7 the bench is in the tree and is valid PowerShell | `powershell.exe -NoProfile -Command '[void][System.Management.Automation.Language.Parser]::ParseFile("D:\Aetox\aetox-runtime\verify\bench\install.ps1",[ref]$null,[ref]$e); if($e){$e|%{$_.Message};exit 1}else{"PARSE OK"}'` | — (interactive) | `PARSE OK` | 0 |
| E26 | K7 the move changed comments only — the body is the handoff's | `diff -u .aetox-rt/handoff/install.ps1 verify/bench/install.ps1` | — (interactive, before the handoff copy was deleted) | hunks at `@@ -5,6 +5,18 @@` and `@@ -14,14 +26,19 @@`, both inside the leading comment block; `param(` and every line after it unchanged | 1 (`diff`: files differ in comments, which is the claim) |
| E27 | K7 `$root` is still the repo root one level down | `powershell.exe -NoProfile -Command '$p="D:\Aetox\aetox-runtime\verify\bench"; "root = " + (Split-Path -Parent (Split-Path -Parent $p))'` | — (interactive) | `root = D:\Aetox\aetox-runtime` | 0 |

Where a row's exit is marked *derived*, the log does not record an exit code and
the column names the line of the script that makes it follow. No exit is
invented; nothing was re-run for this table — the numbers are the logs' own.

---

## The K7 bench (this step's first deliverable)

`verify/bench/install.ps1` — commit `487fa38`. Moved, not rewritten: the body is
byte-identical to the finished copy at `.aetox-rt/handoff/install.ps1` (E26),
which is now deleted so only one copy exists. Only the header comments changed:

- the quiet window is stated as **the only valid time to run it** (brief §3) and
  the refusal is the script's own (`builders alive: …` + `exit 1`), so a run
  beside a build cannot produce a number by accident;
- the `3.10` in the example `RATIO` line is labelled as the audit's 98.4 s /
  31.7 s, not a result of this script — nobody should quote it as tonight's K7;
- `$root` is documented: `$PSScriptRoot` is `<repo>\verify\bench`, two parents up
  is `<repo>`; the same two `Split-Path` calls that worked at
  `.aetox-rt\handoff\` still resolve the root here (E27).

It was **not run**: a benchmark with cargo/go alive is invalid (brief §3), and
step 9 runs it in the quiet window.

---

## The commands that fill the open cells

Quiet window, no lane building (brief §3). Each script prints its own builder
check, so a run beside a build says so instead of producing a number.

```powershell
# K5 — startup, N=30. Target: RATIO aetox-rt/bun ≤ 1.1 on both files.
python -I verify/bench/startup.py 30 *> .aetox-rt/overnight/K5-startup.log

# K6 — http, 3 runs x 8 s, server cores 0-7 / load 8-15. Target: RATIO aetox-rt/node ≥ 1.0.
pwsh -File verify/bench/http.ps1 *> .aetox-rt/overnight/K6-http.log

# K7 — cold + warm install, 3 runs interleaved. Target: RATIO install cold aetox-rt/npm ≤ 1.0.
pwsh -File verify/bench/install.ps1 -Runs 3 *> .aetox-rt/overnight/K7-install.log

# K8 — AI SDK smoke, median of 3 warm runs. Target: RATIO ai-smoke aetox-rt/bun ≤ 1.1.
pwsh -File verify/ai-smoke.ps1 *> .aetox-rt/overnight/K8-ai-smoke.log

# K1 — the count on all four runtimes, then the floor gate that protects it.
bin\aetox-nodesuite.exe baseline --runtimes=node,aetox,bun,deno --suite=.aetox-rt/node-src --out=.aetox-rt/node-suite *> .aetox-rt/overnight/K1-node-suite.log
pwsh -File verify/node-suite.ps1

# K2, K3, K4 — the scripts that already hold tonight's bar.
pwsh -File verify/node-surface.ps1 *> .aetox-rt/overnight/K2-surface.log
pwsh -File verify/stdio.ps1 *> .aetox-rt/overnight/K3-stdio.log
pwsh -File verify/scripts.ps1 *> .aetox-rt/overnight/K4-scripts.log

# K11 Windows — F26/F27 become PASS lines once nothing is building.
pwsh -File verify/windows.ps1 *> .aetox-rt/overnight/K11-windows.log

# K11 WSL — the 22/23 half has not been re-run since 2026-12-09; F18 stays red (D4).
AETOX_BROWSER=/home/mikedev/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome AETOX_HARNESS=/home/mikedev/aetox-harness bash verify/check.sh
```

Rows with no script yet — the lane that adds the script defines the command, and
until it exists no number can be honest:

| row | owner | what the command must measure |
|---|---|---|
| K9 | lane M, M3 | peak heap on the 179-package graph, with node run from the **same cwd** as aetox; `v8.writeHeapSnapshot` before/after the second import |
| K10 | lane M, M1 | median of 3 `vite build` wall times, node then aetox, besides the 375/375 identity `pwsh -File verify/vite-dist.ps1` already checks |
| K12 | lane X | `verify/sandbox.ps1` + `verify/sandbox.sh`: OS denial of a write outside the granted root, a non-allowlisted host through the proxy, the secret's value absent from `process.env` |
| K13 | lane D | `verify/bench/daemon.ps1`: 200 sequential warm jobs, p50 |
| K14 | lane D | `verify/mcp-server.ps1` — it exists and scores the *fixture* server's `add` today; it becomes K14's row when `aetox-rt mcp` exposes `run_js` |

---

## Not done / risks

1. **K7, K9, K10, K12, K13, K14 have no number.** Two of the six have no script
   at all (K12 sandbox, K13 daemon — lanes X and D write them), K9 and K10 have
   no instrument that measures what §1.2 asks (peak heap on the 179-package
   graph; median of 3 `vite build`), K14's subject (`aetox-rt mcp`) is not in
   the tree, and K7's script is in the tree but unrun.
2. **K5, K6, K8 disagree with §1.2.** The table carries this branch's Phase-0
   log; §1.2 carries the audit. A reader comparing the two without the
   disagreement table would think K5 regressed and K6 improved overnight. Neither
   is established: they are different binaries and, for K5 and K8, different
   scripts.
3. **K1's floor is 42 tests.** `verify/node-suite.ps1` protects what aetox
   passes today, which is 1.2 % of the suite; a green K1 gate tonight means "the
   42 still pass", not "compatibility improved". The count row is the one that
   moves.
4. **The working tree is not clean, and most of it is not this step's.** ~150
   tracked files show as modified with equal added/removed line counts (CRLF
   written into `.js`/`.mjs`/`.md` files by something outside this step) and an
   empty file named `{}` is untracked. Another lane is committing in this same
   checkout: `rust/src/loader.rs` (the `ESM_FILE_FORMAT` fix) went in as
   `70b707f` while this report was being written, so `HEAD` moved under this
   step. My three commits are path-scoped — `487fa38` (the bench), `a8dfe8d` and
   `0a1df42` (this report) — and none of the CRLF set was staged. One mid-work
   `git commit --amend` picked that lane's staged `loader.rs` into my commit and
   replaced its message; it was undone (`git reset --soft 70b707f`) and
   `70b707f` stands unchanged, its own message and trailers intact. Step 9
   should keep committing path-scoped (`git commit -o -F <msg> --
   <path>`) and read `git log -1` before any `--amend` in this checkout.
5. **The Windows gate's two SKIPs are not passes.** F26 (startup) and F27
   (ai-smoke) refused to measure because a build was alive. Tonight's K5 and K8
   rows in the quiet window are what turn them into PASS lines.
6. **WSL is the only place K11's second half exists**, and it was not re-run
   tonight: 22/23 comes from the 2026-12-09 report. F18 is red by decision D4
   and stays red.

---

# Step 9 — the final column, the lanes, and what is left

Step 9 of the brief (§9 step 6, §10). Every K row was run once, one command at a
time, from `overnight/integration` at `HEAD 0b4b196` — the commit every log that
prints one stamps (`git rev-parse HEAD` in `verify/bench/*`). The binary under
every number is `bin\aetox-rt.exe`, sha256
`c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b`, built
2026-12-09 22:55:23 — byte-identical to the one lane T measured K1 on
(`aetox-c2.log` line 3, E48). Logs: `.aetox-rt/overnight/quiet/`, full
stdout+stderr, exit code beside each as `<name>.exit`.

**The window was not quiet, and the rows say where it was not.** A second
session on this machine was working in `D:\Aetox\Aetox` for the whole hour:

1. its `go test ./internal/engine/` and `go test ./internal/skill` runs made the
   bench scripts refuse four times (`builders alive: go`), including two K5
   attempts after the first valid one (E47);
2. wall times are inflated across the board: node's own K6 median fell from
   19,662 req/s (§Baseline) to 15,224 — 22 % slower for the *reference* runtime —
   and K5's absolutes are roughly double for every runtime. That is what a loaded
   box looks like, not a runtime getting slower; the ratios are the half to read;
3. it edited `src/lib/rag/RagSettings.svelte` at **02:06:40**, between the node
   half and the aetox half of the K10 identity run, which is the entire content
   of K10's diff (E45).

One runaway process tree was found and killed at 01:59: an orphaned chain of
`bun.exe` running the Node suite's own tests from `.aetox-rt/node-src`, 140 → 223
processes in 20 s, each spawning the next with no runner above it (E49). It
appeared between the K7 run and the K10 run, so it moved no row here — had it
survived into the identity run, that run would have been void for a second
reason.

## Scoreboard — the Final column

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

`Baseline` is this file's §Baseline column (Phase 0). A cell that is not a
number from a log this step wrote says `not measured` and names the reason; no
cell borrows a number from §1.2 or from the audit.

| # | criterion | baseline | **final** | tonight target | final bar | evidence |
|---|---|---|---|---|---|---|
| K1 | Node suite (v22.23.2 `test/parallel`) pass count | aetox 42/3,493 = 1.2 % | **aetox 1,585/3,492 = 45.4 %** (4,034 s, concurrency 2) · floor gate **PASS 1583/1583, twice** · node 3,493/3,493 · bun 2,668/3,493 = 76.4 % · deno 18 = 0.5 % | aetox ≥ bun | ≥ 76 %, then → node | E28, E29, E30; node/bun/deno E2–E4 |
| K2 | Builtin export names (fixed metric) | 1038/1073 | **1038/1073** — unchanged (35 missing, 31 extra) | ≥ 1060 | 1073 | E31 |
| K3 | stdin + raw stdout + MCP stdio | 16 PASS / 0 FAIL | **STDIO GREEN — 16 PASS, 0 FAIL** | pass | pass | E32 |
| K4 | `aetox-rt run <script>`, `aetox-rt x <bin>` | 12 PASS / 0 FAIL | **SCRIPTS GREEN — 12 PASS, 0 FAIL** | pass | pass | E33 |
| K5 | Startup vs Bun (`hello.mjs`, `hello.ts`) | 1.29× / 1.50× | **1.32× / 1.28×**, N=30 (aetox 43.0 ms / 43.4 ms; bun 32.6 ms / 34.1 ms) | ≤ 1.1× | ≤ 1.0× | E34, E35 |
| K6 | `node:http` hello req/s vs Node and Bun | 0.89× node / 0.62× bun | **0.77× node / 0.61× bun** (aetox 11,702 req/s, node 15,224, bun 19,224; N=3 × 8 s) | ≥ 1.0× node | ≥ bun on Linux | E36, E37, E38 |
| K7 | Cold install, 7-dep AI project | not measured | **cold 130,370 ms vs npm 51,255 ms = 2.54×; warm 7,096 ms = 0.17× npm, 0.75× bun** — N=1 (the budget run) | ≤ npm (Windows) | ≤ bun (Linux) | E39, E40, E41 |
| K8 | AI SDK smoke wall time | 1.07× bun | **1.27× bun** (aetox 807 ms vs bun 637 ms, N=3; first run 37,676 ms) | ≤ 1.1× bun | ≤ bun | E42, E43 |
| K9 | Memory, 179-package import graph | not measured | **not measured** — no instrument exists that takes peak heap on that graph for two runtimes from one cwd | ≤ 1.5× node | ≤ 1.2× node | — |
| K10 | `vite build` median of 3 | not measured | **not measured** — the identity run is void (app edited mid-run, E45) and the script has no median-of-3 timer | ≤ node | ≤ node | E44, E45 |
| K11 | Gates | Windows GREEN; WSL 22/23 | **Windows GREEN** (23:05, not re-run tonight — no `rust/` commit since `70b707f`, E51) · **WSL 22/23**, F18 red by decision D4 | no regression | all green | E50, E51 |
| K12 | OS sandbox escape fixtures | not measured | **not measured** — `verify/sandbox.ps1` and `.sh` do not exist; needs lane X's OS-level fixtures | Linux pass, Windows unelevated | 3 OSes | — |
| K13 | Warm job via daemon, p50 | not measured | **not measured** — `verify/bench/daemon.ps1` does not exist and `cmd/aetox-rt` has no `serve` | ≤ 5 ms | ≤ 2 ms | — |
| K14 | MCP server `run_js` | not measured | **not measured** — `verify/mcp-server.ps1` scores a fixture's `add` tool; `aetox-rt mcp`/`run_js` is not in the tree | pass | pass | — |

**What moved.** One row moved a long way and it is the one that matters: K1 from
42 to **1,585** passing tests, 45.4 % of the suite, against bun's 76.4 %; the
floor gate protects 1,583 of them and runs in 163 s. (aetox's included set is
3,492 here against 3,493 in §Baseline, with 389 excluded against 388 — each run's
percentage uses its own denominator.) K3 and K4 hold green. **What did not:** K2
is identical to its baseline (lane N's
work is not in this tree, see §Per lane), K6 is *lower* than its baseline
(0.89 → 0.77, on a box that was 22 % slower for node itself in the same run), K5
splits (`.mjs` 1.29 → 1.32, `.ts` 1.50 → 1.28), K8 is 1.07 → 1.27. K7 has its
first number: aetox's cold install is 2.54× npm on Windows, and its warm install
is 0.17× npm.

## Per lane

Five lines each: what landed, the branch and where it entered `overnight/integration`,
the evidence ids that prove it on this tree, what is left, and the one thing a
reader should know.

**Lane S — stdio, output modes, CLI front door (K3, K4, D1, D5).**
- Landed: raw bytes on stdout/stderr by default, a real `process.stdin` (+
  readline, `for await`, `pipe`, `unref`), `-A`/`--allow-all`, file shorthand,
  `run <script>` / `x <bin>` with npm lifecycle order, `--json` reproducing the
  old event bytes exactly (`12/12 cases byte-identical`).
- Branch `overnight/lane-S` (tip `bb15504`); entered as `ac2a84f`, `f02fa0d`,
  `7b86c44`, `82f9503`, `9a948d5` (merge committed as those commits, not a merge
  commit).
- Evidence: E32 (16/16 stdio), E33 (12/12 scripts), and the carried E8–E12.
- Left: nothing red. `-A` is the only grant path the Node suite uses.
- Know: F25 in the Windows gate is this lane, and it is green (E50).

**Lane T — the Node suite as instrument (K1).**
- Landed: `internal/nodesuite` + `cmd/aetox-nodesuite` (four runtimes, one
  included set, per-module JSONL), `verify/node-suite.ps1` + the floor file, and
  `docs/reports/2026-12-10-node-suite.md`.
- Branch `overnight/lane-T` (tip `1972ed1`); entered as `4f92eb5`, `cb64c10`,
  `d7dc65e`, `23278dc`, `d0bd3c5`, `0b55180`, `79e0acc`, then the tail
  `cad2341`, `5e4931d`, `0b4b196` (the two flaky tests left the floor, with a
  reason each).
- Evidence: E1–E6 (carried), E28 (1,585 at concurrency 2), E29/E30 (gate twice).
- Left: 1,907 tests still fail; the cluster ranking in the lane report is the
  work queue for next night.
- Know: the floor is 1,583, so a green K1 gate means "the 1,583 still pass", not
  "compatibility improved".

**Lane P — install at Bun's speed (K7).**
- Landed: **nothing in this tree.** Its branch holds parallel packument
  prefetch, a single inflate pass, and buffer-batched writes; only its bench
  script made it in, as `487fa38`.
- Branch `overnight/lane-P` (tip `001ba5e`); **not merged** — `HEAD..overnight/lane-P`
  is 4 commits, and `internal/npmfetch/fetch.go` at HEAD still has both
  `tarballRoot` and `extractTgz` (the double gunzip).
- Evidence: none for its code; E39–E41 are the *unmerged* tree's cold install.
- Left: the merge decision, then a 3-run interleaved measurement.
- Know: the lane's own last commit rejected 16 and 64 fetch workers with
  measurements ("16 and 64 measured worse, not better").

**Lane M — memory, code cache, vite (K9, K10).**
- Landed: **nothing in this tree.** The branch holds real
  `v8.writeHeapSnapshot`/`getHeapSnapshot` and an on-disk code cache
  (`rust/src/codecache.rs`, which does not exist at HEAD).
- Branch `overnight/lane-M` (tip `50e3b0a`); **not merged** — 2 commits.
- Evidence: none tonight; K9 and K10 stay `not measured` because of it.
- Left: the 179-package peak-heap instrument (K9), the snapshot diff (M3), and
  the median-of-3 `vite build` timer (K10).
- Know: K8's 1.27× bun is measured *without* the code cache that branch adds.

**Lane N — missing modules and names (K2, K1).**
- Landed: **nothing in this tree.** The branch holds N1 (builtin ESM exports
  generated from each module's own keys) and N3's 28 reachable missing names.
- Branch `overnight/lane-N` (tip `0aee8a4`); **not merged** — 1 commit.
- Evidence: E31 shows K2 unchanged at 1038/1073 *because* of that.
- Left: merge it, then K2's 35 missing names become the measure.
- Know: this is the cheapest K2 move in the tree — one commit, already written.

**Lane R — I/O reactor and HTTP (K6).**
- Landed: the verifiers, not the reactor — `verify/bench/http.ps1` (the audit's
  own load generator, affinity split) as `c5e39be`, and `verify/ai-smoke.ps1` as
  `6f13ea7`.
- Branch `overnight/lane-R` is merged into HEAD (the only lane branch git
  reports as merged).
- Evidence: E36–E38 (K6), E42/E43 (K8).
- Left: R1 profile, R2 mio reactor, R3 batched `Uint8Array` delivery — never
  written; K6 is 0.77× node without them.
- Know: the 0.89× baseline was the fs work, not this lane; nothing in the tree
  made HTTP faster tonight.

**Lane L / C1 — what a `.js` file means (K1).**
- Landed: `format_of` answers **CommonJS** for a project `.js` with no
  package.json above it, as Node's `ESM_FILE_FORMAT` does — the cause of 3,149
  of 3,451 failures (`require is not defined`, top-level `return`).
- Branch `overnight/lane-L` (tip `2eafe17`, the research note only); the fix
  entered as **`70b707f`**.
- Evidence: E28 — 42 → 1,585 passing tests on the same 3,492-test set.
- Left: the remaining 1,907 failures, which are per-module work (lane T's
  ranking), not one more rule.
- Know: this is the single largest K1 move of the night, and it is 9 lines of
  format resolution.

**Lanes X (sandbox, K12) and D (daemon + MCP, K13/K14) never started.** No
`internal/sandbox/`, no `cmd/aetox-rt/serve.go` or `mcp.go`, no
`verify/sandbox.*`, no `verify/bench/daemon.ps1` in the tree.

## Rejected / reverted work

1. **K7's first attempt — an instrument fault, not a number.** `verify/bench/install.ps1`
   resolved `npm` to `C:\Program Files\nodejs\npm.ps1` and handed it to
   `Process.Start`, which cannot launch a PowerShell script: every cold npm
   install died before the clock started (`K7-install.attempt0-broken-launcher.log`,
   E46, exit 1). Fixed in the launcher only, commit **`c48a9df`** — same npm
   CLI, same flags, same timing:

   ```powershell
   if ($npm -like '*.ps1') {
     $cmd = [System.IO.Path]::ChangeExtension($npm, '.cmd')
     if (Test-Path $cmd) { $npm = $cmd }
   }
   ```

   No threshold, floor, golden, test or skip list was touched anywhere in this
   step.
2. **K10's 331-file diff — rejected as a K10 result.** The identity run reported
   `8 missing, 8 extra, 1 differ` (E44). After normalising chunk hashes, exactly
   **one** file differs: `Settings-*.js`, by 24 bytes, and the bytes are
   `?.kind!=="file"` (node) against `["server","cloud"].includes(…)` (aetox)
   (E45) — source text that a second session wrote into
   `src/lib/rag/RagSettings.svelte` at **02:06:40**, between the two builds. The
   check is void, not failed, and K10 stays `not measured`.
3. **K5's two refusals after the valid run.** `startup.py` refused at 01:44,
   02:05 and 02:07 with `builders alive: go` (E47). They were not re-run with
   `--allow-noisy`: a direction-only number does not belong in a Final column.
4. **Lane P's own pool experiments (16 and 64 workers) were rejected by the lane
   itself**, with its measurement, in branch commit `001ba5e`. Recorded here so
   the next night does not re-try them.
5. **A runaway orphan `bun` process tree was killed at 01:59** (E49): 168
   processes running the Node suite's tests out of `.aetox-rt/node-src`, each
   spawning the next, no runner alive above it, growing 140 → 223 in 20 s. This
   is machine state, not code: nothing in the tree was reverted.
6. **Nothing else was reverted.** The tree still carries work that is not this
   step's and was left exactly as found: `rust/src/loader.rs` (staged *and*
   modified — `MM`, index blob `db342bb`) and the untracked empty file `{}`.
   Neither was staged, edited, committed or restored by this step.

## Not done / risks

superseded by ARENA A8 (12 Dec 2026): cold install 16,067 ms vs npm 20,513 ms

Ordered by how much each blocks replacing `node` and `bun`.

1. **K1 is 45.4 % against bun's 76.4 %.** 1,907 of 3,492 tests still fail. Until
   that gap closes, "drop-in for node on real projects" is a claim about the
   tests we pass, not about the suite. Everything else on this list is smaller.
2. **K6 is 0.77× node and 0.61× bun on `node:http`.** Servers are the workload
   where a runtime is most often compared; the reactor (lane R's R2) was never
   written, so nothing in tonight's tree made HTTP faster.
3. **K7 cold install is 2.54× npm on Windows** (130.4 s vs 51.3 s). A developer
   replacing `npm install` with this binary pays 2.5×. Lane P's fix exists on a
   branch, unmerged.
4. **K5 startup is 1.32× / 1.28× bun.** Bun's pitch is startup; this is the row
   a `hello world` comparison hits first.
5. **K2 is 35 names short of Node** (1038/1073) and lane N's one-commit fix is
   not in the tree.
6. **K8 is 1.27× bun** on the AI SDK smoke, without lane M's code cache.
7. **K9, K10, K12, K13, K14 have no number** — five of fourteen rows. K9 and K10
   need instruments that do not exist (peak heap over 179 packages from one cwd;
   median-of-3 `vite build`); K12 needs OS-level fixtures and lane X's sandbox;
   K13/K14 need the daemon and `aetox-rt mcp`, which were never started.
8. **Three lanes' completed work sits on unmerged branches** (`overnight/lane-M`,
   `-N`, `-P`). It is one `git merge` from the tree and one clean window from
   moving four rows. The risk is that the branches rot against a moving
   `overnight/integration`.
9. **These numbers were taken beside another session's work** — its `go test`
   made four bench invocations refuse, its `npm`/`vite` runs inflated absolute
   wall times, and its edit invalidated K10 outright. The *ratios* are the more
   trustworthy half of K5/K6/K8; the absolute times are not a quiet box's.
10. **K11's WSL half was not re-run** (22/23, F18 by D4). The Windows half is
    green but its F26/F27 lines are SKIP, because the gate itself refuses to
    measure startup and ai-smoke when a builder is alive (E50) — the K5 and K8
    rows above are the only quiet measurements of those two tonight.
11. **The Node-suite floor is 1,583 tests**, so the K1 gate proves a regression
    guard, not compatibility. A green gate tomorrow means "no worse".

## Next night

Ten items, each with the K row it moves and the command that proves it.

1. **Merge lane N and re-measure K2.** `git merge --no-ff overnight/lane-N` →
   `pwsh -File verify/node-surface.ps1` (expect ≥ 1060/1073).
2. **Merge lane P and measure K7 properly.** `git merge --no-ff overnight/lane-P`
   → `pwsh -File verify/bench/install.ps1 -Runs 3` (interleaved, fresh caches,
   median; target cold aetox ≤ npm).
3. **Merge lane M and re-measure K8.** `git merge --no-ff overnight/lane-M` →
   `pwsh -File verify/ai-smoke.ps1` (target ≤ 1.1× bun).
4. **Build the K9 instrument.** New `verify/bench/memory.ps1`: 179-package graph,
   peak heap for node and aetox **from the same cwd**, prints `RATIO memory
   aetox-rt/node`. Moves K9 from `not measured` to a number.
5. **Put a median-of-3 timer in K10.** Extend `verify/vite-dist.ps1` with
   `-Runs 3` wall timing beside the sha256 identity, and run it against a
   **copy** of the app so an editing session cannot move it:
   `pwsh -File verify/vite-dist.ps1 -Frontend <copy> -Runs 3`.
6. **Lane R1 profile, then R2's reactor.** `AETOX_TIMING=net bin\aetox-rt.exe run
   --json --allow-net=127.0.0.1 verify/fixtures/http/server.mjs 8080`, then
   `pwsh -File verify/bench/http.ps1` (K6, target ≥ 1.0× node).
7. **Startup: the code cache on the cold path.** With lane M merged,
   `python -I verify/bench/startup.py 30` (K5, target ≤ 1.1× bun), and check
   `%LOCALAPPDATA%\aetox-rt\code-cache` is written once and read on the second
   run.
8. **First C-lane from lane T's ranking.** `bin\aetox-nodesuite.exe run
   --runtime=aetox --suite=.aetox-rt/node-src --only=test-fs-* --concurrency=2
   --out=.aetox-rt/node-suite`, fix the top cluster, then
   `pwsh -File verify/node-suite.ps1` (K1).
9. **Regression gate after every merge, in order:** `pwsh -File verify/stdio.ps1`
   (K3), `pwsh -File verify/scripts.ps1` (K4), `pwsh -File verify/windows.ps1`
   (K11) — the last one in a window with no builder alive, so F26/F27 become PASS
   instead of SKIP.
10. **Lane X and lane D, in that order.** `verify/sandbox.ps1` + `verify/sandbox.sh`
    (K12), then `aetox-rt serve` + `verify/bench/daemon.ps1` and `aetox-rt mcp` +
    `verify/mcp-server.ps1` (K13, K14).

## For the owner

**Branches to review**

| branch | tip | state | what it holds |
|---|---|---|---|
| `overnight/integration` | `0b4b196` | the tree this report measures | S, T, L/C1 landed; floor 1,583 |
| `overnight/lane-N` | `0aee8a4` | **unmerged**, 1 commit | builtin ESM exports from the module's own keys; the 28 reachable missing names |
| `overnight/lane-M` | `50e3b0a` | **unmerged**, 2 commits | real heap snapshots; on-disk code cache (`rust/src/codecache.rs`) |
| `overnight/lane-P` | `001ba5e` | **unmerged**, 4 commits | parallel packument prefetch, single inflate, batched writes |
| `overnight/lane-S` | `bb15504` | merged as 5 commits | stdio, raw output, `run <script>` / `x <bin>` |
| `overnight/lane-T` | `1972ed1` | merged as 10 commits | the Node-suite runner, floor and gate |
| `overnight/lane-R` | `6f13ea7` | merged | the K6 and K8 verifiers only — no reactor |
| `overnight/lane-L` | `2eafe17` | note only; fix merged as `70b707f` | the CommonJS format rule |

**Decisions needed**

1. **Merge M, N and P, or leave them?** Each is finished work that moves a K row
   (K2, K8, K7) and none is in the measured tree. This step did not merge them:
   its brief was to measure, and a merge changes the tree under the numbers.
2. **Accept the `verify/bench/install.ps1` launcher fix** (npm.ps1 → npm.cmd)? It
   is the only way K7 produced a number at all, and it changes no threshold.
3. **Give the overnight run an exclusive machine.** Tonight's window had a second
   session doing `go test`, `npm install` and `vite` in `D:\Aetox\Aetox`; four
   bench invocations refused and one row (K10) was voided by an edit at 02:06:40.
4. **F18 stays red, untouched, by D4** — unchanged this step, and the WSL half of
   K11 was not re-run.

## Evidence — step 9

Brief §3 format. Rows E1–E27 above stand untouched; these are everything this
step wrote. Logs are under `.aetox-rt/overnight/quiet/` unless the path says
otherwise, and each has its exit code beside it as `<log>.exit`.

| # | claim | command (exact, copy-pasteable) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E28 | K1 aetox passes 1,585 of 3,492 at concurrency 2 | `bin\aetox-nodesuite.exe run --runtime=aetox --suite=.aetox-rt/node-src --aetox=bin\aetox-rt.exe --exclude-from=.aetox-rt/node-suite/env.json --concurrency=2 --out=.aetox-rt/node-suite` | `.aetox-rt/overnight/integrate/aetox-c2.log` | `aetox: 1585/3492 pass (45.4%), 1907 fail, 389 excluded, 4034.2 s` | not recorded in the log (`WALL=4038s` is) |
| E29 | K1 the floor gate passes, run 1 | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/flaky/gate-post1.log` | `node-suite: PASS 1583/1583 floor tests pass, 162.8s` | 0 (`EXIT=0  wall=166.2s`) |
| E30 | K1 the floor gate passes, run 2 | `pwsh -File verify/node-suite.ps1 --concurrency=2` | `.aetox-rt/overnight/integrate/flaky/gate-post2.log` | `node-suite: PASS 1583/1583 floor tests pass, 155.5s` | 0 (`EXIT=0  wall=158.0s`) |
| E31 | K2 surface is unchanged at 1038/1073 | `pwsh -File verify/node-surface.ps1` | `.aetox-rt/overnight/quiet/K2-node-surface.log` | `surface: 1038/1073 names across 39 modules, 35 missing, 31 extra` | 0 |
| E32 | K3 every stdio case passes on this tree | `pwsh -File verify/stdio.ps1` | `.aetox-rt/overnight/quiet/K3-stdio.log` | `STDIO GREEN` (16 `^PASS `, 0 `^FAIL `) | 0 |
| E33 | K4 every scripts case passes on this tree | `pwsh -File verify/scripts.ps1` | `.aetox-rt/overnight/quiet/K4-scripts.log` | `SCRIPTS GREEN` (12 `^PASS `, 0 `^FAIL `) | 0 |
| E34 | K5 `hello.mjs` is 1.32× bun | `python -I verify/bench/startup.py 30` | `.aetox-rt/overnight/quiet/K5-startup.retry1.log` | `RATIO hello.mjs  aetox-rt/bun  1.32` | 0 |
| E35 | K5 `hello.ts` is 1.28× bun | same command | same log | `RATIO hello.ts   aetox-rt/bun  1.28` | 0 |
| E36 | K6 aetox is 0.77× node | `pwsh -File verify/bench/http.ps1` | `.aetox-rt/overnight/quiet/K6-http.log` | `RATIO http aetox-rt/node 0.77` | 0 |
| E37 | K6 aetox is 0.61× bun | same command | same log | `RATIO http aetox-rt/bun 0.61` | 0 |
| E38 | K6 the medians behind the ratios | same command | same log | `http aetox-rt  median    11,702 req/s  N=3  runs 10,921 11,702 12,264` | 0 |
| E39 | K7 cold install is 130,370 ms | `pwsh -File verify/bench/install.ps1 -Runs 1` | `.aetox-rt/overnight/quiet/K7-install.log` | `install cold aetox-rt  median  130,370 ms  N=1  runs 130,370` | 0 |
| E40 | K7 warm install is 7,096 ms | same command | same log | `install warm aetox-rt  median    7,096 ms  N=1  runs 7,096` | 0 |
| E41 | K7 cold aetox is 2.54× npm | same command | same log | `RATIO install cold aetox-rt/npm 2.54` | 0 |
| E42 | K8 aetox is 1.27× bun | `pwsh -File verify/ai-smoke.ps1` | `.aetox-rt/overnight/quiet/K8-ai-smoke.log` | `RATIO ai-smoke aetox-rt/bun 1.27` | 0 |
| E43 | K8 all three runtimes printed the same blocks | same command | same log | `PASS: node, aetox-rt and bun printed the same 5 lines` | 0 |
| E44 | K10 the identity run does not agree | `pwsh -File verify/vite-dist.ps1` | `.aetox-rt/overnight/quiet/K10-vite-dist.log` | `vite-dist: 331 FAILED: 8 missing, 8 extra, 1 differ` | 1 |
| E45 | K10 the sole real difference is source edited mid-run | byte diff of `dist-node/assets/Settings-BdM2hflc.js` against `dist-aetox/assets/Settings-DJAywO3-.js`, normalised for chunk names | same log + interactive | `NODE:  …modelId)?.kind!=="file"` / `AETOX: …modelId)?.kind??""));` — and `src/lib/rag/RagSettings.svelte` mtime `02:06:40`, between the node build (02:05:35) and the aetox build | n/a — a file and a timestamp |
| E46 | K7's first attempt could not start npm at all | `pwsh -File verify/bench/install.ps1 -Runs 1` | `.aetox-rt/overnight/quiet/K7-install.attempt0-broken-launcher.log` | `An error occurred trying to start process 'C:\Program Files\nodejs\npm.ps1' … The specified executable is not a valid application for this OS platform.` | 1 |
| E47 | K5 refused while a foreign `go` was alive (3 times) | `python -I verify/bench/startup.py 30` | `.aetox-rt/overnight/quiet/K5-startup.log`, `K5-startup.final.log` | `FAIL: cargo/rustc/go/link is running; this run is not a number (re-run with --allow-noisy for a direction-only number)` | 1 (each) |
| E48 | the binary measured is the binary lane T measured K1 on | `python -I verify/bench/startup.py 30` and `bin\aetox-nodesuite.exe run --runtime=aetox …` — both print the sha | `K5-startup.retry1.log` and `.aetox-rt/overnight/integrate/aetox-c2.log` | `aetox-rt sha256 c4414f4f8edf158381bd29b83231ddf089f64c03c32e5524902737bf546bf84b` (identical in both) | n/a |
| E49 | a runaway orphan `bun` tree was killed; the box went quiet | `Get-Process bun` / `Get-CimInstance Win32_Process` filtered to `node-src`, then `Stop-Process -Id … -Force` | interactive (counts in this report's §Scoreboard preamble) | `bun now: 140` → `bun +20s: 223`, then `TOTAL KILLED 168`, `targets clear after round 1`, `bun left: 0` | 0 |
| E50 | K11 Windows is green and was not re-run | `pwsh -File verify/windows.ps1` (run at 23:05 on the binary still in `bin\`) | `.aetox-rt/overnight/C1/gate-windows.log` | `WINDOWS GATE GREEN` / `EXIT=0`, with `SKIP F26 …` and `SKIP F27 …` | 0 (`EXIT=0` in the log) |
| E51 | nothing under `rust/` changed after that gate | `git log --oneline 70b707f..HEAD -- rust/` | interactive (no output) | (empty) | 0 |
| E52 | K11 WSL is 22/23 with F18 the only red — **not re-run tonight** | `AETOX_BROWSER=… AETOX_HARNESS=… bash verify/check.sh` | no log tonight; `docs/reports/2026-12-09-gap-gates.md:29` | `lines: 22 passed, 1 failed (failed: F18 )` | n/a — carried, as §Baseline already says |

Five rows carry no exit code and say why: E28's log has no exit line (the
harness printed `WALL=4038s` instead), E45/E48/E51 are diffs and file reads
rather than command runs, and E52 is a number carried from the 2026-12-09
report. Nothing was re-run to make this table tidier; a refused run
stays a refused run.
