# Overnight brief — Node-level completeness, Bun-level speed, AI-first

Repo `D:\Aetox\aetox-runtime` · written 2026-12-09 from the audit
`docs/reports/2026-12-09-audit-vs-bun-node.md` (read it first; every baseline number below comes from it).

**To the owner, before sending:** the four decisions in §1.3 are filled in with the recommended choice.
Change any of them here before you hand this file over; the agent treats them as final.
The prompt to give the agent is one line:

    Read docs/specs/2026-12-10-overnight-brief.md and execute it as the orchestrator. Do not stop until §9's stop conditions are met.

---

## 0. Who you are and how you work

You are the **orchestrator**. You do not write most of the code yourself: you split the work into the
lanes in §5–§7, launch each lane as a **sub-agent in its own git worktree** (Agent tool, `isolation: "worktree"`),
verify what each one returns, merge it, and launch the next. You personally do Phase 0 (§4), every merge,
every gate run, and the final report.

Three non-negotiables, stated once here and enforced everywhere below:

1. **Study before code.** Every lane starts with a research note: how Node, Bun and Deno (and, for the
   AI lanes, Cloudflare / Codex / Claude Code's sandbox-runtime) do this exact thing, read from their docs
   or source, with URLs. No code in a lane before its note exists. Answers "from memory" are rejected.
2. **Evidence or it did not happen.** Every claim a lane or you make carries the command, the log file,
   the result line and the exit code (§3). The orchestrator re-runs each lane's headline commands before
   merging. A claim without a log is treated as false.
3. **Never make a red check green by changing the check.** Golden files, floors, thresholds, skip lists
   and test files are not edited to pass. The only allowed edit to an existing gate is the mechanical
   `--json` flag addition in lane S (§5.1 S7).

---

## 1. Goal, scoreboard, decisions

### 1.1 Goal

Aetox Runtime must be usable as a drop-in for `node` / `bun` on real projects (completeness at Node's
level), be at least as fast as Bun on the measured families, and stay the best runtime for AI agents
(sandbox, protocol, MCP). Tonight's job is to move every row of the scoreboard as far as the evidence allows.

### 1.2 Scoreboard — the definition of done

Baselines are 2026-12-09 on MIKEDEV (Windows 11, 16 cores) unless marked. Targets are the bar; "tonight"
is the minimum to call the night a success.

| # | Criterion | Command (after Phase 0) | Baseline | Tonight | Final bar |
|---|---|---|---|---|---|
| K1 | Node test suite (v22.23.2 `test/parallel`) pass count | `pwsh -File verify/node-suite.ps1` | not measured | measured on aetox, node, bun, deno; aetox ≥ bun | ≥ 76% (Deno 2.8 level), then → node |
| K2 | Builtin export names (fixed metric) | `pwsh -File verify/node-surface.ps1` | 1038/1073 | ≥ 1060 | 1073 |
| K3 | stdin + raw stdout + MCP stdio | `pwsh -File verify/stdio.ps1` | fail | pass | pass |
| K4 | `aetox-rt run <script>`, `aetox-rt x <bin>` | `pwsh -File verify/scripts.ps1` | absent | pass | pass |
| K5 | Startup vs Bun (`hello.mjs`, `hello.ts`) | `python -I verify/bench/startup.py 30` | 1.07× / 1.00× | ≤ 1.1× | ≤ 1.0× |
| K6 | `node:http` hello req/s vs Node and Bun | `pwsh -File verify/bench/http.ps1` | 0.55× node | ≥ 1.0× node, Windows + Linux | ≥ bun on Linux |
| K7 | Cold install, 7-dep AI project | `pwsh -File verify/bench/install.ps1` | 98.4 s vs npm 31.7 s | ≤ npm (Windows) | ≤ bun (Linux) |
| K8 | AI SDK smoke wall time | `pwsh -File verify/ai-smoke.ps1` | 482 ms vs bun 356 ms | ≤ 1.1× bun | ≤ bun |
| K9 | Memory, 179-package import graph | see lane M | 2,386 MB peak heap | ≤ 1.5× node, same cwd | ≤ 1.2× node |
| K10 | `vite build` median of 3 | `pwsh -File verify/vite-dist.ps1` | +22.7% vs node (before fs fix) | ≤ node | ≤ node |
| K11 | Gates | `verify/windows.ps1`, WSL `verify/check.sh` | 12/12, 22/23 (F18) | no regression | all green |
| K12 | OS sandbox escape fixtures | `pwsh -File verify/sandbox.ps1` (+ `.sh`) | no sandbox | Linux pass, Windows unelevated prototype | 3 OSes |
| K13 | Warm job via daemon, p50 | `pwsh -File verify/bench/daemon.ps1` | no daemon | ≤ 5 ms | ≤ 2 ms |
| K14 | MCP server `run_js` | `pwsh -File verify/mcp-server.ps1` | absent | pass | pass |

### 1.3 Decisions already taken (owner may edit before sending)

| # | Decision | Choice | Consequence you must implement |
|---|---|---|---|
| D1 | What a program's stdout is | **Raw bytes, like Node.** The JSON event stream moves behind `--json` (identical bytes to today's output) | Every existing gate/fixture that parses `run`'s JSON gets `--json` added (S7). The host protocol (`--host`, used by `test`/`build`) is unchanged. |
| D2 | Which Node the suite is | **v22.23.2** — the Node on this machine, so node itself is the reference in the same run | Re-target to v24/v26 only after K1 ≥ 70%. |
| D3 | Windows sandbox needing admin (sandbox user + firewall) | **Allowed later, not tonight** (needs a UAC prompt nobody will answer) | Tonight: unelevated prototype only; elevated path written behind `aetox-rt sandbox setup` but not run. |
| D4 | F18 golden drift | **Leave red, untouched** | Report it; never re-baseline. |
| D5 | Default permissions | `aetox-rt <file>` / `run <file>` stay **deny-by-default**, plus `-A`/`--allow-all`. `run <script>` and `x <bin>` run the user's own project scripts **with all grants**, and say so once on stderr | Agents keep the safe default; humans replacing `node` in package scripts are not blocked. |

---

## 2. Environment facts (verified 2026-12-09)

- Toolchains: cargo 1.100.0, go 1.27.0, node v22.23.2 (PATH), Python 3.13 (`python -I`).
- Competitors: `.tools\bun\bun-windows-x64\bun.exe` (1.4.5), `.tools\deno\deno.exe` (2.9.8). WSL Ubuntu has node only —
  for Linux numbers download the **same versions** of bun and deno from their official GitHub releases into `~/.aetox-tools/` on ext4 and record the URLs and sha256.
- Build (Windows): `pwsh -File verify/build-windows.ps1` → `bin\aetox-rt.exe` (host + front door), `bin\aetox-rt-tools.exe` (Go). ~50 s incremental + ~22 s snapshot pass.
  It sets `CARGO_TARGET_DIR=$env:USERPROFILE\.cargo\target-aetox` (must be on C:, same drive as the registry, or the v8 crate's symlink fails).
- **A fresh worktree is missing gitignored state** the build and gates need. Before a lane's first build, from the worktree root:
  `New-Item -ItemType Directory -Force bin, .aetox-rt | Out-Null`;
  `New-Item -ItemType Junction -Path .tools -Target D:\Aetox\aetox-runtime\.tools`;
  `New-Item -ItemType Junction -Path .aetox-rt\node-svelte -Target D:\Aetox\aetox-runtime\.aetox-rt\node-svelte` (F13 reads it).
  Anything else a gate line reports missing: junction it from the main checkout the same way and list it in the lane report. Never copy the main checkout's `bin\` into a lane.
- **Per-worktree target dirs:** every lane builds with `-TargetDir "$env:USERPROFILE\.cargo\target-aetox-<lane>"`. One target dir is ~6 GB; C: has ~320 GB free. Never share a target dir between two concurrent builds.
- Gate (Windows): `pwsh -File verify/windows.ps1` → `WINDOWS GATE GREEN`. Gate (WSL): see `verify/README.md`; needs `AETOX_BROWSER` and `AETOX_HARNESS` on ext4 (`docs/reports/2026-12-09-capability-report.md` §5).
- `.aetox-rt/` is gitignored: put logs (`.aetox-rt/overnight/<lane>/…`), the Node source checkout (`.aetox-rt/node-src`) and scratch projects there.
- Key code locations (all verified today):
  - program output → events: `rust/src/host.rs:926` `out_lines` / `err_lines`; single-job loop `rust/src/main.rs:612` `run_one`; front-door dispatch `rust/src/main.rs:73-90`; `run` flag parsing `rust/src/main.rs:~480-520` (`run_cli`).
  - `process.stdin` stub: `rust/src/js/prelude.js:923`; `process.stdin.resume` hook `rust/src/js/node/process-extra.js:86`; readline stub `rust/src/js/node/readline.js:43`.
  - event loop: `rust/src/module.rs:1566` `pump`, `drain_net` `:1361`, `drain_io` `:1405`; queues `rust/src/host.rs:271` `NetState`, `:445` `IoState`.
  - sockets: thread per accepted connection, e.g. `rust/src/native.rs:5606-5640`; bytes cross into JS as one-byte strings (`module.rs:1378`).
  - builtin ESM wrappers with hand-written export lists: `rust/src/module.rs:761-800`; the generic own-keys path exists at `module.rs:688-721`.
  - prelude code cache is in-memory only: `rust/src/module.rs:208-262`; no on-disk cache for user modules.
  - install: packuments fetched one at a time from `Resolver.pickOne` (`internal/pkg/resolve.go:257`); fetch pool `defaultFetchWorkers = 8` (`internal/pkg/link.go:132`); every tarball is gunzipped twice (`tarballRoot` `internal/npmfetch/fetch.go:305` then `extractTgz` `:330`); abbreviated packuments already requested (`registry.go:37`).
  - `v8.writeHeapSnapshot` / `getHeapSnapshot` are named refusals (`rust/src/js/node/v8.js:137-138`).
  - surface metric bug: `verify/node-surface.ps1:76` sums `Have`, which counts names aetox exports beyond Node's.
  - commit convention: messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` (repo commit `d349233`).

---

## 3. Evidence protocol (applies to you and every sub-agent)

Every report — lane or final — has this section, and nothing in the prose may claim more than it shows:

```markdown
## Evidence
| # | claim | command (exact, copy-pasteable) | log file | result line (verbatim) | exit |
|---|---|---|---|---|---|
| E1 | stdin works | `echo abc \| bin\aetox-rt.exe verify\fixtures\stdio\stdin.mjs` | .aetox-rt/overnight/S/e1.log | `ABC` | 0 |
```

Rules:
- Logs live under `.aetox-rt/overnight/<lane>/`, named by evidence id. Full stdout+stderr, never trimmed.
- Before/after numbers come from the **same machine, same session, same quiet window**, with the binary
  built from the commit named in the report (`git rev-parse HEAD` printed in the log).
- Benchmarks: report median, p10, p90 and N. Startup N ≥ 30. HTTP 3 runs × 8 s, server and load
  generator on disjoint cores (Windows: `(Get-Process -Id $pid).ProcessorAffinity`, server cores 0–7,
  load 8–15; Linux: `taskset`). Install: interleave npm/bun/aetox, 3 runs each, fresh cache dirs each run.
- A benchmark run while any `cargo`, `rustc`, `go` or `link` process is alive is invalid — check with
  `Get-Process cargo,rustc,go,link -ErrorAction SilentlyContinue` and put the (empty) output in the log.
- Every report ends with **"Not done / risks"**: what is unfinished, what was not measured, what may be wrong.
  An empty section is suspicious; say why it is empty.
- Forbidden, and grounds to reject a lane: special-casing a benchmark or test file name; editing a test,
  golden, floor or threshold to pass; weakening a permission check; disabling a gate line; claiming a
  number not in a log.

---

## 4. Phase 0 — you do this yourself, before any sub-agent (≈ 1 h)

**P0.1 Freeze today's tree on a branch.** The working tree holds uncommitted work (lanes A–D of
2026-12-09 + the audit). Worktrees branch from commits, so it must be committed first — on a branch, never `main`:
```
git switch -c overnight/base
git status --short            # read it; do NOT stage coverage/ (generated by --coverage)
git add -A -- . ':!coverage'
git commit -m "checkpoint: 2026-12-09 gap lanes A–D and the audit" -m "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
git switch -c overnight/integration
```
Add `/coverage/` to `.gitignore` in that commit's follow-up. Never push. Never touch `main`.

**P0.2 Fix the surface metric.** `verify/node-surface.ps1:76-78`: count matched names as
`Σ (Node − Gap)` over modules, print `extra` (names beyond Node) separately. Evidence: the script prints
`1038/1073` for today's binary, matching its own table. This is a metric fix, not a threshold change.

**P0.3 Promote the audit fixtures to gates.** From `fixtures/audit/`:
- `verify/bench/startup.py` (from `startup_bench.py`; write `hello.*` into `.aetox-rt/bench/`, not next to the script).
- `verify/bench/http.ps1` + `verify/bench/load/` (Go module, built to `.aetox-rt/bench/load.exe`) + `verify/fixtures/http/server.mjs`; affinity split per §3; prints one line per runtime and `aetox/node`, `aetox/bun` ratios.
- `verify/bench/install.ps1`: the 7-dep `package.json` from the audit §2.3, fresh cache dirs per run, interleaved, cold + warm.
- `verify/ai-smoke.ps1`: installs the 7 deps once into `.aetox-rt/ai-proj`, runs `ai-smoke.mjs` on node/aetox/bun, asserts identical output lines, prints wall times.
- `verify/stdio.ps1` and `verify/mcp-server.ps1`, `verify/scripts.ps1` as **expected-to-fail** stubs that already contain the final assertions (lanes S and D make them pass). Each prints `PASS`/`FAIL` per case and exits non-zero on any FAIL.
- Add K3/K5/K8 lines to `verify/windows.ps1` as **F25 stdio, F26 startup, F27 ai-smoke** — F25 starts red; that is expected and recorded.

**P0.4 Baseline scoreboard.** Build, run every K-row command that exists, and write
`docs/reports/2026-12-10-overnight.md` §Baseline with the evidence table. Commit to `overnight/integration`.

---

## 5. Wave 1 — four lanes in parallel (≈ 3–4 h)

Launch S, T, P, M together. Their files are disjoint (ownership column). A lane that needs to touch a
file it does not own stops and reports; you decide.

| Lane | Owns (may edit) | Must not edit |
|---|---|---|
| S stdio + CLI front door | `rust/src/main.rs`, `rust/src/sea.rs`, `host.rs` lines of `Job::send/out_lines/err_lines` and new raw-write helpers, `native.rs` `cb_exit` (≈ line 178) plus new stdio natives appended at the end of the file, `rust/src/js/prelude.js` process/stdio section, `js/node/process-extra.js`, `js/node/readline.js`, `js/node/tty.js`, `cmd/aetox-rt/*`, `verify/*` and `fixtures/*/verify/*` (only the `--json` flag edit), new `verify/fixtures/stdio/*` | `module.rs`, socket code in `native.rs`, `internal/pkg` |
| T Node test suite | new `internal/nodesuite/`, new `cmd/aetox-nodesuite/`, new `verify/node-suite*.{ps1,sh,json,jsonc}` | anything existing |
| P install speed | `internal/pkg/*`, `internal/npmfetch/*` | everything else |
| M memory + code cache + vite | `rust/src/module.rs` compile/instantiate paths (not `pump`/`drain_*`, not the builtin ESM section 680–800), `loader.rs`, `transform.rs`, new `rust/src/codecache.rs`, `js/node/v8.js` heap-snapshot functions, `rust/src/inspector.rs` HeapProfiler | sockets, stdio, `internal/*` |

### 5.1 Lane S — stdio, output modes, CLI front door (K3, K4, D1, D5)

Research note first (`docs/notes/2026-12-10-S-stdio.md`): Node `process.stdin`/`stdout` semantics
(https://nodejs.org/api/process.html#processstdin, #processstdout — pipes vs files vs TTY, sync vs async writes, when stdin keeps the loop alive);
Bun `bun run` resolution of file vs script, `bunx`, and how Bun decides whether a script's `node` means
Node or Bun (https://bun.com/docs/cli/run, https://bun.com/docs/cli/bunx); npm lifecycle order and shell used for scripts
(https://docs.npmjs.com/cli/using-npm/scripts); Deno `-A` (https://docs.deno.com/runtime/fundamentals/security/).

Steps:
- **S1 Raw output mode.** Add `raw: bool` to the job spec (default true for `run`, `-e/-p`, compiled programs; false under `--json` and in `--host` mode).
  In `Job::out_lines/err_lines` (`host.rs:926`), raw mode writes the bytes straight to the process's fd 1/2 (locked, no line splitting, no UTF-8 re-encoding).
  `process.stdout.write(buf)` must carry Buffers/Uint8Arrays as bytes (add a native `writeFd(fd, bytes)`; today strings are routed through events).
  Terminal events in raw mode: `job.error` → Node-style uncaught error text on stderr + exit code 1; `job.killed` → one stderr line `aetox-rt: killed (<reason>) after <ms> ms` + exit code 1 (document); `process.exit(n)` → exit n (fix `native.rs:178` path noted in `docs/reports/2026-12-09-cli.md`).
  `--json` must reproduce today's bytes exactly: diff `run --json` of `fixtures/ts/hello.ts`, `fixtures/ts/throws.ts`, `fixtures/cli/*.mjs` against the pre-change binary (keep the old binary as `.aetox-rt/overnight/S/aetox-rt-before.exe`).
- **S2 Real `process.stdin`.** A `stream.Readable` (reuse the existing `stream.js` Readable), created lazily on first access like Node.
  On first `read/resume/on('data'|'readable')`/async-iteration, start one reader thread that pushes chunks into `j.io` (`host.rs:445`) with a dedicated id; EOF pushes end.
  `isTTY` from `std::io::IsTerminal`. A paused, unref'd stdin must not keep the loop alive; a flowing one must (match Node; cite the doc line).
  `readline.createInterface({input: process.stdin})` yields lines; `readline/promises` too. `setEncoding`, `pipe`, `for await` all work.
- **S3 `-A` / `--allow-all`** in both front doors (Rust `run_cli`, Go `main.go`): fs = all, net = all (add `*` handling to `allow_host`, `host.rs:~906`), env = `*`, run = `*`, native = all. Help text updated.
- **S4 Shorthand:** `aetox-rt <file> [args]` when `argv[1]` is not a verb and is an existing file or ends in `.js .mjs .cjs .ts .mts .cts .tsx .jsx`.
- **S5 `run <script>` and `x <bin>`.** In `run_cli`, if the first positional is not a file and the nearest `package.json` has that script, forward to Go `run-script`.
  New `cmd/aetox-rt/scripts.go`: `pre<name>` → `<name>` → `post<name>` (npm order, cite), shell per npm doc (Windows `cmd.exe /d /s /c`, else `sh -c` — verify), PATH prepends every `node_modules/.bin` up the tree,
  npm env (`npm_lifecycle_event`, `npm_package_name`, `npm_package_version`, `npm_package_json`), args after `--` appended. `node` inside scripts: mirror Bun's documented default and offer the opposite as a flag (`--aetox-node` style; name it after reading Bun's doc).
  `x <bin>`: run from `node_modules/.bin`; if absent, install the package into a cache project under the user cache dir with `internal/pkg` (call it, do not edit it) and run. Grants per D5, printed once on stderr.
- **S6 `compile`** output uses raw mode (`sea.rs`): `hello-c.exe` prints `hi 1` only.
- **S7 Gates:** add `--json` to every `aetox-rt run`/`-e`/`-p` invocation whose output is parsed as JSON in `verify/*.ps1`, `verify/*.sh`, `fixtures/*/verify/*.ps1` (list them with `grep -rln "run " verify fixtures/*/verify`). Mechanical only — show the diff in the report.
- **S8 Fixtures** in `verify/fixtures/stdio/`: stdin uppercase; binary stdout (bytes 0..255 ×4096, sha256 equal to node); 50 MB piped stdout (wall ≤ 1.5× node); readline lines; MCP stdio server from `fixtures/audit/mcp-stdio.mjs` driven by a Node client script using the MCP SDK's `StdioClientTransport` — `initialize`, `tools/list` contains `add`, `tools/call add {a:1,b:2}` → `3`; `-p 1+1` prints `2`; `process.exit(7)` exits 7.

Acceptance (all in `verify/stdio.ps1` + `verify/scripts.ps1`, wired as F25 in `windows.ps1`):
K3 all PASS, K4: in `.aetox-rt/ai-proj` `aetox-rt run` of a `"hello": "node -e \"console.log(1)\""`-style script prints `1`, `aetox-rt x tsc --version` equals `node_modules/.bin/tsc --version` under node, a Vite project's `aetox-rt run dev` serves 200 on its printed URL;
Windows gate green with `--json`; `--json` byte-identity diff empty.

### 5.2 Lane T — the Node test suite as the compatibility instrument (K1)

Research note first (`docs/notes/2026-12-10-T-node-suite.md`): read Deno's runner
(github.com/denoland/deno `tests/node_compat/` — runner, `config.jsonc` shape, how `// Flags:` and `common` are handled,
how a pass is decided) and Bun's (github.com/oven-sh/bun `test/js/node/test/` — vendored `parallel/`, harness, skip lists).
Write down, with links, which test categories each excludes and why. Tracker reference: https://node-test-viewer.deno.dev/.

Steps:
- **T1 Fetch the suite** (this is a download the owner authorises by sending this brief):
  `git clone --depth 1 --branch v22.23.2 --filter=blob:none --sparse https://github.com/nodejs/node .aetox-rt/node-src`
  then `git -C .aetox-rt/node-src sparse-checkout set test/common test/parallel test/fixtures`. Record the size on disk.
- **T2 Runner in Go** (`internal/nodesuite`, CLI `cmd/aetox-nodesuite`): enumerate `test/parallel/test-*.{js,mjs,cjs}`;
  parse the `// Flags:` header; classify before running: `requires-internals` (`--expose-internals`, `internalBinding`), `requires-flag-unsupported`, `platform-skip` (decided by running on node: a test that fails on **node itself** on this machine is `env` and excluded for every runtime).
  Run each test with cwd = `test/parallel`'s parent semantics Node uses (verify in Node's `tools/test.py`), timeout 60 s, concurrency = cores/2, for `--runtime=aetox|node|bun|deno`.
  aetox runs with `-A` once lane S lands; until then `--allow-fs=<node-src> --allow-fs=<tmp> --allow-net=127.0.0.1 --allow-net=localhost --allow-env=* --allow-run=*`.
  Pass = exit 0 (and not killed). Output: `.aetox-rt/node-suite/<runtime>.jsonl` (test, module, status, ms, first stderr line, exit) and a Markdown summary per module (module = the token after `test-`, e.g. `test-fs-*` → `fs`).
- **T3 Floor + gate:** `verify/node-suite-floor.json` = the aetox passing set; `verify/node-suite.ps1 [--only=GLOB]` fails if any floor test fails (a test may leave the floor only with a reason string reviewed by the orchestrator).
- **T4 Baseline report** `docs/reports/2026-12-10-node-suite.md`: totals for all four runtimes on the same included set, per-module table,
  and the **failure clusters for aetox** (group by error code / first stderr line), ranked by how many tests each cluster fails. This ranking is Wave 3's work queue.

Acceptance: node passes ≥ 95% of the included set (sanity of the runner); bun and deno numbers produced by the same runner; full aetox run wall time recorded; floor file committed.

### 5.3 Lane P — install at Bun's speed (K7)

Research note (`docs/notes/2026-12-10-P-install.md`): https://bun.com/blog/behind-the-scenes-of-bun-install and https://bun.com/docs/pm/cli/install
(syscall counts, binary manifest cache, ISIZE preallocation, libdeflate, hardlink/clonefile, network concurrency 64);
https://deno.com/blog/v2.8#performance and the PRs it names (denoland/deno #32364, #32416, #32400, #32408, #32511, #32541 — read the diffs).

Steps — measure after **each** step with `verify/bench/install.ps1` and keep only what helps:
- **P1 Instrument**: `install --verbose` ends with one JSON line `install.report` {resolve_ms, packuments, packument_bytes, fetch_ms, tarballs, tarball_bytes, extract_ms, link_ms, files, hardlinks}.
- **P2 Parallel packument prefetch** (Deno #32416): when a packument is parsed and a version picked, start fetching its dependencies' packuments on a bounded pool; `Resolver.pickOne` (`resolve.go:257`) then hits the cache. Resolution order and results must stay byte-identical (lockfile diff = empty).
- **P3 Pipeline tarballs**: start the tarball download the moment a version is picked, not after the whole tree resolves.
- **P4 Concurrency + HTTP/2**: try 16/32/64 workers (`link.go:132`); make sure the transport negotiates h2 with the registry (custom `http.Transport` needs `ForceAttemptHTTP2` — verify in Go docs) and log the protocol.
- **P5 One inflate pass**: remove the double gunzip (`fetch.go:305` + `:330`) — take the root from the first header during extraction.
- **P6 Faster inflate**: benchmark stdlib `compress/gzip` vs `github.com/klauspost/compress/gzip` (pure Go, no cgo) on the real store tarballs; adopt only if ≥ 1.5× and add a justification comment in `go.mod`'s style of `rust/Cargo.toml`. Preallocate from the gzip ISIZE trailer (Bun).
- **P7 Write path**: dedupe `MkdirAll` with a per-package set; bounded parallel file writes; measure Windows `CreateFile` cost before/after.

Acceptance: K7 tonight target; `go test ./internal/pkg/... ./internal/npmfetch/... -count=1` passes; lockfile for the 7-dep project byte-identical to before; `install --frozen` on the harness frontend still equals `npm ci` (path diff 0, as in `docs/reports/2026-12-09-capability-report.md`); warm install not slower than baseline (8.75 s).

### 5.4 Lane M — memory, compile cache, vite (K8, K9, K10)

Research note (`docs/notes/2026-12-10-M-memory-cache.md`): Node compile cache (https://nodejs.org/api/module.html#module-compile-cache — what is cached, key, invalidation, write-at-exit, readOnly, coverage caveat);
Deno 2.9's code cache for lazily loaded ESM (https://deno.com/blog/v2.9#performance); V8 `CachedData` rejection rules; Node `v8.writeHeapSnapshot` (https://nodejs.org/api/v8.html#v8writeheapsnapshotfilenameoptions).

Steps:
- **M1 Re-measure `vite build`** (`verify/vite-dist.ps1`) on today's tree first — the fs work landed after the last build number. Report it before changing anything.
- **M2 `v8.writeHeapSnapshot` / `getHeapSnapshot`** for real (rusty_v8 heap profiler; output loadable in Chrome DevTools). This is both a Node-completeness item and your tool for M3.
- **M3 The 2.4 GB graph.** Reproduce the narrowed case from `docs/reports/2026-12-09-vm-realm.md` (`import("svelte-check")` then `import("svelte-preprocess")` = 1,733 MB vs node 1.0 MB). Take snapshots before/after the second import, diff by constructor and retainer path, find the owner of the growth, fix it. Then run the 179-package fixture with **node run from the same cwd as aetox** (the old 70 MB node baseline was invalid — it imported 1/179).
- **M4 On-disk code cache** for user ESM and CJS: compile with `CachedData` when present, collect `create_code_cache()` for modules that had none or were rejected, write at job end. Key = sha256(final source after TS transform) + V8 version + relevant flags. Dir: `%LOCALAPPDATA%\aetox-rt\code-cache` / `$XDG_CACHE_HOME/aetox-rt/code-cache`. Off when `--coverage` (precision, per Node's caveat) and with `AETOX_DISABLE_COMPILE_CACHE=1`. Bounded size with LRU eviction. Deterministic mode must stay deterministic.
- **M5 TS transform cache** keyed by content hash — only if measurement shows oxc time matters on `ai-smoke` or vite.

Acceptance: K8 (second-run wall), first-run-after-install ≤ 2× second run; K9; K10 with 375/375 identical; `fixtures/cli/verify/cli-coverage-sea.ps1` still exact; Windows gate green.

---

## 6. Wave 2 — after S is merged (≈ 3–4 h)

### 6.1 Lane R — I/O reactor and HTTP (K6)

Owns: socket/TLS/child-pipe sections of `rust/src/native.rs` (≈ lines 4900–6300), `host.rs` `NetState`/`SockEntry`, `module.rs` `drain_net` only, `js/node/net.js`, `js/node/http.js`, `js/node/https.js`, `tls.rs`, new `rust/src/reactor.rs`. Must not edit: stdio code (S), compile paths (M), builtin ESM section (N).

Research note (`docs/notes/2026-12-10-R-reactor.md`): mio (`Poll`, `Registry`, `Waker`, the Windows backend), Deno's net/HTTP serving path and what changed in 2.9's own HTTP/1.1 path (https://deno.com/blog/v2.9, the PR it names),
Bun's uSockets loop (github.com/oven-sh/bun `packages/bun-usockets`), Node's llhttp + how `net.Socket` reads, rustls's sans-IO `Connection` API (`read_tls`/`process_new_packets`/`write_tls`).

Steps:
- **R1 Profile first.** Add `AETOX_TIMING=net` counters: accept→first byte, thread spawn, queue push→pop latency, `__aetoxNetEvent` call time, JS HTTP parse time, write syscall count. Record one breakdown at 50 connections. The fix order follows the breakdown, not this list.
- **R2 Reactor:** one mio reactor thread per job; listeners and connections are non-blocking and registered there; reads go into pooled buffers; writes are queued per socket and flushed on writable; the isolate is woken through the existing condvar (or a `Waker`). TLS on the same reactor via rustls sans-IO. `h2` stays on its current threads this wave (note it).
- **R3 Bytes as bytes:** deliver data as `Uint8Array` over an `ArrayBuffer` backing store made from the `Vec<u8>` (no one-byte string, `module.rs:1378`), and **batch**: one JS call per drain with all queued events.
- **R4 Only if R1 shows JS parsing dominates:** native HTTP/1 head parser (`httparse` crate) exposed to `http.js`.
- **R5 If time:** child-process pipes and stdin (from S) onto the reactor.

Acceptance: K6 on Windows (affinity split) **and** WSL ext4 with Linux bun/deno; during 1,000 concurrent keep-alive connections the host's thread count stays ≤ 32 (log `(Get-Process -Id …).Threads.Count`); `verify/net-wire.ps1`, `verify/tls-wire.ps1`, `verify/web-platform.ps1`, F23, Node-suite `net`/`http`/`https`/`tls` floor all green; node-suite counts for those modules do not drop.

### 6.2 Lane N — missing modules and names (K2, K1)

Owns: new `rust/src/js/node/*.js` files, new `rust/src/sqlite.rs`, `rust/src/nodecompat.rs` ordering, `module.rs` builtin ESM section (≈ 680–800) only, **append-only** registrations at the end of `native.rs` and its external-reference list, `rust/Cargo.toml` (new deps with justification comments in the file's existing style).

Research note (`docs/notes/2026-12-10-N-modules.md`): Node's rule for builtin ESM named exports (https://nodejs.org/api/esm.html#builtin-modules), `node:sqlite` API for v22.23 (https://nodejs.org/api/sqlite.html), `node:repl`, `node:inspector`, `node:trace_events`, `node:wasi` docs; Bun's per-module status (https://bun.com/docs/runtime/nodejs-compat) for what "done" looked like there.

Steps, ordered by Node-suite impact once T's ranking exists (until then, this order):
- **N1 Builtin ESM exports from the module's own keys** (replace hand-written lists at `module.rs:761-800` with the generic own-keys generation at `:688`), so every name `require` sees is importable. Evidence: a script that diffs `Object.keys(await import('node:X'))` vs node for all builtins → no missing names.
- **N2 `node:sqlite`** with `rusqlite` (`bundled` feature): `DatabaseSync`, `StatementSync`, parameters, `iterate`, `constants`, errors; behind the `fs` grant for file databases, `:memory:` always allowed. Node suite `test-sqlite*` → floor.
- **N3 The 35 names** from the fixed metric (audit §2.6): `timers` active/enroll/unenroll/_unrefActive, `buffer` File/resolveObjectURL, `stream.compose`, `perf_hooks.createHistogram`, `tls` getCACertificates/setDefaultCACertificates, `http` CloseEvent/MessageEvent, `v8` remaining, `net`/`child_process` internals. Each with a behaviour check against node, not just presence.
- **N4 `node:repl`** (vm + readline on S's stdin), **`node:inspector`** module (Session over `rust/src/inspector.rs`), **`node:trace_events`**, **`node:wasi`** (preview1 host functions with grant checks) — in Node-suite-impact order.
- **N5** re-check the 2026-12-09 list: `child_process.fork` + IPC, `dns.resolve*`, unix domain sockets / Windows named pipes, `BroadcastChannel`, `vm.Module`, TLS SNI `addContext`. Close what the suite ranks highest.

Acceptance: K2 ≥ 1060 with the fixed metric; every new module has its Node-suite tests in the floor; anything not done still throws the named `unimplemented:` error (A1 contract codes unchanged).

---

## 7. Wave 3 — compatibility loop and the AI layer (rest of the night)

### 7.1 C-lanes — close Node-suite failures, module by module (K1)

From T4's ranking, launch up to four C-lanes at once, each owning one module family's JS files
(`rust/src/js/node/<module>*.js`) plus append-only native additions. Per lane, loop:
pick the largest failure cluster → run one failing test on node and aetox side by side → read Node's
implementation of that API (github.com/nodejs/node `lib/`) → fix → rerun the module's subset → add newly
passing tests to the floor → next cluster. Never edit a test. Stop at 3 h or when the module reaches
Bun's ratio from https://bun.com/blog/bun-v1.4 (e.g. fs 349/358, stream 254/262, http 403/415), whichever first.
Priority order unless T4 says otherwise: fs, stream, events, buffer, process, child_process, net, http, url/path/util, crypto, zlib, worker_threads, timers.

### 7.2 Lane X — OS sandbox, egress proxy, audit log (K12)

Owns: new `internal/sandbox/`, new `internal/egress/`, launch path in `internal/rtd/` (spawn only), new audit hook in `host.rs` grant functions (`allow_*`, append-only logging call).

Research note (`docs/notes/2026-12-10-X-sandbox.md`): https://www.anthropic.com/engineering/claude-code-sandboxing and https://github.com/anthropic-experimental/sandbox-runtime (two boundaries, proxy design, resolved-address checks, per-OS mechanism, limitations);
https://openai.com/index/building-codex-windows-sandbox/ (write-restricted token, synthetic SID ACLs, why AppContainer/Windows Sandbox/MIC were rejected, elevated design);
https://blog.cloudflare.com/dynamic-workers (`globalOutbound`, credential injection); Node's own caveat that `--permission` "does not protect against malicious code" (https://nodejs.org/api/permissions.html); Deno permission audit (`DENO_AUDIT_PERMISSIONS`).

Steps:
- **X1 Audit log:** `--audit=<path>` writes JSONL `{ts, job, kind, target, decision}` for every grant check, allow and deny.
- **X2 Egress proxy (Go):** HTTP CONNECT + plain HTTP proxy with domain allowlist (wildcards, ports), resolve-then-check (drop loopback/link-local/metadata unless granted), named 403 on deny; secret injection: `--secret NAME=env:VAR --secret-host NAME=api.example.com` puts a placeholder in the job and the real value only on requests to that host. The runtime's `fetch`/`net`/`child_process` env route through it when sandboxed.
- **X3 Linux:** wrap the host (and so every child) in bubblewrap: read-only root, rw binds only for `--allow-fs` paths, no network namespace except the proxy socket; fall back to Landlock when bwrap is missing. Test in WSL.
- **X4 Windows unelevated prototype (D3):** write-restricted token + synthetic SID with write ACEs only on granted roots (Codex's first design); network = proxy env + documented limitation. Write the elevated path (`aetox-rt sandbox setup`: sandbox user + firewall rule) but do not run it.
- **X5 macOS:** generate the Seatbelt profile and unit-test its text; mark unverified on hardware.

Acceptance: `verify/sandbox.ps1` / `verify/sandbox.sh`: a job with `--allow-run=*` and no fs grant spawns `cat /etc/hostname` / `cmd /c type C:\Windows\win.ini` → denied by the OS on Linux; on Windows a write outside the granted root is denied by the OS; a child `curl` to a non-allowlisted host fails through the proxy; the secret's real value never appears in `process.env` or the child's environment; audit lines = grant checks in F6.

### 7.3 Lane D — daemon, warm pool, MCP server (K13, K14)

Owns: new `cmd/aetox-rt/serve.go`, `cmd/aetox-rt/mcp.go`, new `internal/daemon/`, a `prewarm` command in the `--host` protocol (`rust/src/proto.rs` + a small handler in `main.rs`'s host loop — coordinate after S is merged).

Research note (`docs/notes/2026-12-10-D-daemon-mcp.md`): Cloudflare Dynamic Workers / Code Mode (https://blog.cloudflare.com/dynamic-workers, https://developers.cloudflare.com/agents/api-reference/codemode), MCP specification for stdio and Streamable HTTP transports (modelcontextprotocol.io), `docs/A1-TOOL-CONTRACT.md`, SPEC R4.

Steps:
- **D1 `prewarm`:** the host creates the next isolate from the snapshot before a job arrives.
- **D2 `aetox-rt serve`:** Go daemon keeping N warm hosts (N = cores/4 default), budgets from SPEC §3.1, JSON-RPC on a local pipe/socket.
- **D3 `aetox-rt mcp`:** MCP server over stdio exposing `run_js` exactly per `docs/A1-TOOL-CONTRACT.md` §1 (parameters = runtime flags, result `{ok, ms, runtime, stdout, stderr, failure}`), backed by the daemon when running.
- **D4 Code Mode hook (design + minimal):** a job may receive typed bindings that call back to the daemon (no ambient network); document the shape, implement one example binding.

Acceptance: K13 p50 ≤ 5 ms over 200 sequential jobs; two agents × 50 jobs concurrently under a 1 GB RSS budget (SPEC R4 line); K14: a Node script with the MCP SDK client lists `run_js`, runs `console.log(1+1)` → stdout `2`, and a denied fs read returns the `denied:` code.

---

## 8. The sub-agent prompt (use verbatim, fill the brackets)

```
You are lane [ID] of the Aetox Runtime overnight run. Your working copy is a git worktree on branch
lane/[ID]-[slug], created from overnight/integration at [commit]. Read, in order:
docs/specs/2026-12-10-overnight-brief.md §0, §2, §3 and your lane section §[N]; then
docs/reports/2026-12-09-audit-vs-bun-node.md.

Rules:
- Edit only the files your lane owns (brief §5 table / your section). If you must touch another
  file, stop and report why instead.
- Research note first, with URLs you actually read. No code before it exists.
- Build with: pwsh -File verify/build-windows.ps1 -TargetDir "$env:USERPROFILE\.cargo\target-aetox-[ID]"
- Commit on your branch only, small commits, each message ending with
  "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>". Never push. Never touch main.
- Never edit a test, golden, floor, threshold or skip list to pass. Never special-case a file name.
- Time box: [H] hours. If an approach fails twice, write down both attempts with evidence and stop.
- Do not run benchmarks for your final numbers while other builds may be running; give the
  orchestrator the exact commands and it will run them in a quiet window. You may run them for
  direction, labelled "noisy".

Your final message is a report with exactly these sections:
1. Summary (5 lines max)
2. Research note path + the 3 decisions it led to, each with its source URL
3. Files changed (git diff --stat against the base commit)
4. Evidence table (brief §3 format) — every claim in 1 and 5 must have a row
5. Acceptance criteria of your lane: each PASS/FAIL with its evidence id
6. Not done / risks
7. Exact commands the orchestrator should re-run to verify you (copy-pasteable)
```

---

## 9. Orchestration loop, merging, stop conditions

**Loop.**
1. Phase 0 (§4).
2. Launch Wave 1 (S, T, P, M) — four sub-agents, `isolation: "worktree"`, each branched from `overnight/integration`.
3. As each returns: read the report; **re-run its §7 commands yourself** on the lane branch; reject (send back with your log) if any evidence does not reproduce or a rule in §3 was broken.
4. Merge accepted lanes into `overnight/integration` one at a time (S first when several are ready). After each merge: build, `verify/windows.ps1`, `verify/node-suite.ps1` (once T has landed), `verify/stdio.ps1`. A regression means a line or case that was PASS before the merge is FAIL after it (F25 starts red by design in Phase 0 and only counts once lane S has turned it green). If anything regresses, `git reset --hard` **the integration branch only** to the pre-merge commit and send the lane back with the failing log.
5. When S is merged, launch Wave 2 (R, N). When T's baseline exists and S is merged, start Wave 3 C-lanes as slots free up (max four sub-agents alive at any time). Start X and D when at most two other lanes are running.
6. Quiet window (no lane building): run the whole scoreboard (§1.2) on `overnight/integration`, Windows first, then WSL (`check.sh`, Linux bench rows on ext4).
7. Write the final report (§10).

**Never:** push; merge into `main`; delete a lane branch before the final report; run the elevated Windows sandbox setup; answer a UAC prompt; change §1.3 decisions.

**Stop conditions** — stop launching new work when any holds, then do steps 6–7:
- every K-row reached its "Tonight" target; or
- it is 07:00 Asia/Bangkok on 2026-12-10; or
- two consecutive merges regressed the gates and a third attempt is not obviously different.

---

## 10. Final report — `docs/reports/2026-12-10-overnight.md`

1. **Scoreboard** — §1.2 table with three numeric columns: Baseline (Phase 0), Final (quiet window), Target; each cell linked to an evidence id.
2. **Per lane** — 5 lines: what landed, branch + merge commit, headline evidence ids, what is left.
3. **Evidence** — the full §3 table for everything in 1–2, re-run by you in the quiet window.
4. **Rejected / reverted work** — what, why, log.
5. **Not done / risks** — honest list, ordered by how much it blocks "replace node and bun".
6. **Next night** — the next ten work items, each with the K-row it moves and the command that will prove it.
7. **For the owner** — branches to review (`overnight/integration` and every `lane/*`), and any decision you needed and did not have.

---

## 11. Sources the brief itself relies on

- Audit with all baselines: `docs/reports/2026-12-09-audit-vs-bun-node.md`
- Deno 2.8 / 2.9: https://deno.com/blog/v2.8 · https://deno.com/blog/v2.9 · tracker https://node-test-viewer.deno.dev/
- Bun 1.4 / compat / install: https://bun.com/blog/bun-v1.4 · https://bun.com/docs/runtime/nodejs-compat · https://bun.com/blog/behind-the-scenes-of-bun-install · https://bun.com/docs/pm/cli/install
- Node: https://nodejs.org/api/module.html · https://nodejs.org/api/permissions.html · https://nodejs.org/api/single-executable-applications.html
- AI sandboxes: https://blog.cloudflare.com/dynamic-workers · https://developers.cloudflare.com/agents/api-reference/codemode · https://www.anthropic.com/engineering/claude-code-sandboxing · https://github.com/anthropic-experimental/sandbox-runtime · https://openai.com/index/building-codex-windows-sandbox/ · https://deno.com/blog/introducing-deno-sandbox
