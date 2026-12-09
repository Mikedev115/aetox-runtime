# Overnight 2026-12-10 — the baseline

Step 8 of `docs/specs/2026-12-10-overnight-brief.md`: the K7 bench lands inside
`verify/`, and the scoreboard of §1.2 gets its **Baseline** column from the logs
and commits that exist on `overnight/integration` at `HEAD 79e0acc`
(2026-12-09, MIKEDEV, Windows 11, 16 logical processors). Nothing pushed.

**Scope.** This file holds §Baseline (brief §4 P0.4) and the evidence behind it.
The Final column, §Per lane, §Rejected / reverted and §Next night are step 9's
(brief §10) and are deliberately absent. A cell a quiet-window run has not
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
