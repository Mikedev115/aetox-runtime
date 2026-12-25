<p align="center">
  <img src="docs/assets/mark.svg" width="104" height="104" alt="Aetox Runtime">
</p>

<h1 align="center">Aetox Runtime</h1>

<p align="center">
  <b>An agent-first JavaScript / TypeScript runtime and toolchain.</b><br>
  Built for the thing that runs code fifty times an hour: an AI agent.
</p>

<p align="center">
  Node and Bun run the application. This runs what the agent asks the application to do.
  Not a replacement — the layer their runtime leaves out: a call that can be killed at a
  limit, a memory bill per session, a refusal that names itself, and a record that replays.
</p>

<p align="center">
  <img alt="fresh isolate per job" src="https://img.shields.io/badge/isolate-per%20job-3fb950?style=flat-square&labelColor=16212b">
  <img alt="permissions by name" src="https://img.shields.io/badge/permissions-fs%20%C2%B7%20net%20%C2%B7%20env-3fb950?style=flat-square&labelColor=16212b">
  <img alt="RSS cap per job" src="https://img.shields.io/badge/RSS%20cap-per%20job-3fb950?style=flat-square&labelColor=16212b">
  <img alt="deterministic mode" src="https://img.shields.io/badge/deterministic-clock%20%2B%20seed-3fb950?style=flat-square&labelColor=16212b">
</p>

<p align="center">
  <img alt="protocol v0" src="https://img.shields.io/badge/protocol-v0-4cc4f7?style=flat-square&labelColor=16212b">
  <img alt="CLI Rust" src="https://img.shields.io/badge/CLI-Rust-b7410e?style=flat-square&labelColor=16212b">
  <img alt="host Rust + V8" src="https://img.shields.io/badge/host-Rust%20%2B%20V8-b7410e?style=flat-square&labelColor=16212b">
  <img alt="license MIT" src="https://img.shields.io/badge/license-MIT-4cc4f7?style=flat-square&labelColor=16212b">
  <a href="verify/windows.ps1"><img alt="windows gate F2–F32 19/19 PASS" src="https://img.shields.io/badge/windows%20gate-F2--F32%2019%2F19%20PASS-3fb950?style=flat-square&labelColor=16212b"></a>
  <a href="fixtures/harness-svelte/golden.txt"><img alt="F18 339/339" src="https://img.shields.io/badge/F18-339%2F339-3fb950?style=flat-square&labelColor=16212b"></a>
</p>

<p align="center">
  <b>Not a Node replacement.</b> The one job Node and Bun were not built for is code a model
  wrote, arriving on someone else's machine: a fresh isolate per job, <code>fs</code>/<code>net</code>/<code>env</code>
  granted by name, a memory cap that kills the one job and lets the rest finish, and a
  deterministic mode that replays a failure exactly.
</p>

## New in v0.4.0: Python, Go and Rust

| | before | aetox-rt | |
|---|---|---|---|
| **Python: a job with numpy, in a session** | 283 ms | **5.7 ms** | **50× faster**; on Linux 56.2 → 2.7 ms |
| **Rust: a new checkout, dependencies built before** | 8.9 s | **2.8 s** | **3.1× faster** |
| **Go: edit and one test, 210,000-line package** | 7.9 s | **6.5 s** | 18% less time, 46% less CPU |
| **Type check after an edit, big Svelte app** | 50.5 s | **5.9 s** | **8.5× faster** |

<sub>CPython, `go`, `cargo` and the project's own checker do the work; before is the same tool alone. What
got slower is in the report too: [`docs/reports/2026-12-25-lanes.md`](docs/reports/2026-12-25-lanes.md) ·
[release notes](docs/releases/v0.4.0.md).</sub>

## JavaScript sessions in numbers

Taken on v0.3.5.

**Where it wins**

| | aetox-rt | the other | |
|---|---|---|---|
| **Run a script that loads the AI SDKs** | **170 ms** | 225 ms, bun 1.4.5 · 468 ms, node | **1.3× · 2.8× faster** |
| **Start a one-line script** | **22.4 ms** | 25.3 ms, bun 1.4.5 | **1.1× faster** |
| **First call of an agent's session** | **3.1 ms** | 4.8 ms, node MCP server | **1.5× faster** |
| **Every call after it** | **1.13 ms** | 1.65 ms, node MCP server | **1.5× faster** |
| **A new isolate for every call, importing zod** | **15.6 ms** | 70.7 ms, node `vm` | **4.5× faster** |
| **Memory of a session** | **8.4 MB** | 46.7 MB, node MCP server | **5.6× smaller** |
| **Memory of one that has not run anything** | **5.6 MB** | 55.3 MB, node MCP server | **9.9× smaller** |

**Where it does not**

| | aetox-rt | the other | |
|---|---|---|---|
| The first call, when it imports zod | 8.2 ms | 8.2 ms, node MCP server | level; node's server has loaded that zod for itself. One it has not: 9.0 against 93.7 |
| A call that imports zod, p50 | 2.65 ms | 2.79 ms, node MCP server | too close to call |
| Private memory of a waiting session | about 16 MB | about 10 MB, v0.3.4 | the packages it has ready |

<sub>Windows 11, 16 logical cores, node 22, 24 Dec 2026, on a machine doing other work:
`node verify/bench/mcp-calls.mjs --rounds=5 --calls=30 --think=10 --idle=3000`, and 49 interleaved rounds for
startup. Every counted call was checked to have run; memory is the resident set of the whole process tree.
The AI SDK row is v0.3.4's and was not taken again. bun 1.5 was not measured. What changed and what is
still open: [`docs/releases/v0.3.5.md`](docs/releases/v0.3.5.md).</sub>

**Gates:** Windows 19 of 19 lines · Linux 23 passed, 0 failed, 2 skipped · MCP session 70 of 70 on both. Test parity with
vitest was last measured on v0.3.2: 0 files differ of 595, wall 1.29× vitest's at 14 workers and
1.09× at 8, with more memory (`docs/reports/2026-12-16-parity-rebaseline.md`).

CLI `aetox-rt` · npm `aetox-runtime` · protocol v0 (`docs/RUN-01.md` §4)

> Aetox Runtime is a separate, open-source project.
> The Aetox harness is not open source, and nothing in this repository changes that.
> The runtime and its toolchain are the only things this repository holds.

> **What the OS boundary holds, stated first.** What a job starts is confined where a
> backend exists: on Linux with bubblewrap a job's child process runs in a rebuilt root
> where a host path it was not granted is absent rather than refused (`verify/sandbox.sh`
> S2, F31), and on Windows an `--allow-scripts` package's lifecycle script runs in an
> AppContainer with one ACE per granted root (`verify/sandbox.ps1`, F30). The job's own
> isolate is not inside an OS sandbox: a grant is a guardrail, not a boundary, and an
> allowed job can read what the process can read; Windows job children stay unconfined.
> Install lifecycle scripts do not run at all unless `--allow-scripts` names their
> package; a named one runs with its own working directory, environment and temp, and its
> whole tree is killed at the deadline. A machine with no backend (a Linux without
> bubblewrap) runs an **allowed** script unconfined — one line says so, naming the
> package and that `--allow-scripts` is why it ran. Measured in `docs/ARENA.md` §4 and
> `docs/notes/2026-12-11-S3-appcontainer.md`.
> Everything else claimed below is enforced by the runtime itself.

## What runs today

- `aetox-rt run <file.ts|.js|.mjs>` — one job on a fresh V8 isolate: ES modules
  (static, re-export, dynamic import, cycles, top-level await, `import.meta.url`),
  TypeScript transformed in full rather than type-stripped — enum, namespace,
  constructor parameter properties, decorators and JSX/TSX all run, and an
  error still names the `.ts` line the person wrote — the Node/web
  surface below, per-job `fs`/`net`/`env` permissions with named denials, a
  per-job heap cap, and a deterministic mode (fixed clock and PRNG seed).
- `aetox-rt test [flags] <dir>` — many files, one host process, one fresh isolate
  per file, a per-test timeout that kills the isolate and not the host, JSON
  lines per test, and a final report with the RSS watchdog's mechanism.
  `--max-rss=256MB` kills the one job that crosses the cap and lets the other
  nine pass; `--workers=N` drives N host processes at once, and the report says
  `"hosts":N`, `"execution":"parallel"` — the peak it prints is the sum over
  those hosts, so it scales with N.
- `aetox-rt mcp` — the agent's door, MCP over stdio: one tool, `run_js`, and a session
  that keeps its packages loaded across calls (`--stateful`, on by default). Every call
  runs the entry and the project files behind it from what is on disk now, so an edit is
  seen by the next call; `--clean` asks for a fresh isolate per call instead, and pays for
  it. The session's `--allow-*` flags are a ceiling a call can narrow and never raise, and
  a `run_js` call has a limit on its time, its memory (Buffers included) and the output it
  returns, and can be cancelled (F32, `verify/mcp-session.mjs`). `--audit=FILE` writes one JSONL line
  per grant decision, and `aetox-rt replay <audit>:<job>` plays a record back to the same
  stdout, failure and `--json` exit code (0 or 1). `aetox-mcp.json` runs several MCP servers inside one
  budget, killing and restarting the one that crosses it while the rest keep answering.
  A grant is a guardrail, not a boundary: the job's own isolate has no OS sandbox around
  it, so an allowed job can read what the process can read, and `cwd` is where a job runs
  — not a wall (`docs/A1-TOOL-CONTRACT.md` §5.1). What a job starts is the exception: its
  child process under bubblewrap on Linux (F31) and an `--allow-scripts` lifecycle script
  under bubblewrap or on Windows in an AppContainer (F30) — `docs/ARENA.md` §4.
  The contract is `docs/A1-TOOL-CONTRACT.md` §5, the measurements are
  `docs/reports/2026-12-10-agent-runtime.md`, and the scoreboard is `docs/ARENA.md`.
- `aetox-rt fetch` — lockfile → store: npm tarballs into
  `.aetox-rt/store/node_modules`, sha512 verified, idempotent. Proven with
  `magic-string` (F11) and the 19-package `svelte@5.60.2` tree (F13), including
  the CommonJS packages on the compiler's path (`aria-query`, `axobject-query`).
- `aetox-rt install [--frozen] [--allow-scripts=NAME[,NAME...]|*] [--ignore-scripts]` — package.json →
  `node_modules`, the job `npm ci` does, without npm: packuments from the
  registry (`internal/pkg`), npm's semver selection and hoisting, a lockfile in
  npm's own v3 shape, and every file a hardlink into the store's per-version
  cache. Workspaces (`workspaces`, either spelling) and `file:`/local-path
  dependencies are installed as links — a junction on Windows, a relative
  symlink elsewhere — with their own dependencies hoisted into the same tree;
  the lockfile records them as `"link": true` beside the directory entry, as
  npm does.
- **No lifecycle script runs unless it is named.** `preinstall`, `install` and
  `postinstall` for a registry package, `prepare` for a linked directory, and all
  four for the project itself are gated the same way: `--allow-scripts` takes
  package names, matched exactly as each `package.json` spells them, or `*` for
  every one, and every other package keeps its scripts unrun — install places the
  tree and succeeds. That is where this differs from npm and Bun, which run them
  by default: this is an agent runtime, and an install an agent performs from a
  registry must not become that registry's code executing on the machine. Nothing
  is skipped quietly — `install` prints one line naming each package with the
  `preinstall`/`install`/`postinstall` it declared, and the report carries
  `scripts_skipped` and `scripts_ran` beside its numbers. A named script runs in
  its package, with an allowlisted environment, a temporary directory of its own,
  a deadline (`--script-timeout`, 300s) and its whole process tree killed when it
  passes it; a failure names the package and prints the end of what it said.
  `--ignore-scripts` stays accepted for npm compatibility and means the default.
  On Linux with bubblewrap, and on Windows in an AppContainer, the script is
  confined to what its package was granted — a rebuilt root (bubblewrap) or a
  token with no file access beyond one ACE per granted root (AppContainer, F30,
  `verify/sandbox.ps1`); a host path not granted is absent rather than refused.
  A Linux without bubblewrap runs an **allowed** script unconfined and says so in
  one line, naming the package and that `--allow-scripts` is why it ran.
- The surface: `process`, `console`, `Buffer`, `fs`, `path`, `URL`/`url`,
  timers, `crypto`, `TextEncoder`/`TextDecoder`, `structuredClone`, `atob`/`btoa`,
  `fetch` behind the `net` grant (HTTP/1.1 over `http:` and `https:`), and the
  36 `node:` builtins a package graph reaches for — the base set (`events`,
  `stream`, `util`, `os`, `async_hooks`, `module`), the socket stack (`net`,
  `http`, `tls`, `https`, `dns`) and `child_process` behind the `run` grant.
  `fixtures/nodecompat/`, `fixtures/net/`, `fixtures/tls/` and
  `fixtures/child/` are their tests; the surface fixture is byte-identical to
  Node, ESM and CJS. Anything outside it fails with a named error.

## Where this competes

Against a resident node MCP server — the SDK's own client, the same fixture and the same
machine, three rounds of `verify/arena.ps1` on 10 Dec 2026 (node v22.23.2,
`@modelcontextprotocol/sdk` 1.32.2; commit `b34defc`). Node's better engine is the
opponent, aetox runs its default `--stateful` session, and a row inside 5% would be a draw.
The v0.3.1 measurements against node, bun and deno — startup, the AI SDK smoke,
`node:http` and install — are in
[`docs/reports/2026-12-16-http-and-k8.md`](docs/reports/2026-12-16-http-and-k8.md);
the v0.3.0 page stays beside it for the window it recorded.
The all-in-one table with the v0.3.0 window beside every row is [`docs/reports/2026-12-16-overview.md`](docs/reports/2026-12-16-overview.md).

| row | aetox | opponent (best) | result |
|---|---|---|---|
| a small call in one session, p50 | **0.81 ms** | 1.12 ms (node-import) | 1.38× faster (node-vm 1.58 ms) |
| a call that imports zod, p50 | **1.45 ms** | 1.63 ms (node-import) | 1.12× faster (node-vm 34.1 ms) |
| the first call of a session | **2.3 ms** | 3.6 ms (node-import) | 1.6× faster |
| a script that loads the AI SDKs, `run` | **170 · 179 ms** | 225 · 226 ms (bun 1.4.5) | 1.3× faster (node 468 · 466 ms) |
| memory of one session, whole process tree | **23.3 MB** | 55.9 MB (node-import) | 2.4× smaller |
| cold start, spawn → initialize | **9.3 ms** | 188 ms (node-import) | 20× faster |
| replay of a recorded call | identical 3/3 | — | nothing to compare |
| MCP servers under one budget | 168 MB peak; the hog killed in 16 ms, restarted | one uncapped process each | capped |
| cold install, 7-dep AI project | **16,067 ms** | 20,513 ms (npm, cold, same project) | 1.28× faster (**0.78×** npm) |
| `node:http` hello server, 50 keep-alive connections | **70,827 req/s · 30.5 MB** | 42,194 req/s · 59.5 MB (bun) | 1.68× bun, 2.16× node (32,842 · 63.0 MB); RSS 0.51× bun, 0.48× node |

The session rows are `node verify/bench/mcp-calls.mjs` on v0.3.4, 24 Dec 2026, and only calls
that ran are counted. Before v0.3.3 this table held 0.30 ms, 0.35 ms and 6.70 MB, which were
wrong: a session answered a repeated file without running it, and the memory left out the host
process (`docs/reports/2026-12-23-mcp-session.md`). With `--clean`, a small call is 1.43 ms and one
that imports zod 7.7 ms: isolation per call, faster than node's `vm` and behind its `import()`.
`docs/ARENA.md` §2 is the same table with
its evidence column. A8 is the install row, and not a session: 16,067 ms cold against
npm's 20,513 ms on the same 7-dependency project, `pwsh -File verify/bench/install.ps1
-Phase cold -Only aetox-rt` on the tree of `821c891`, one cold run each side (N=1, said
plainly). On the v0.3.1 tree (16 Dec 2026, N=3, same project, quiet window) cold was
14,272 ms against npm's 17,963 ms and bun's 66,914 ms, and warm 4,539 ms against npm's
7,352 ms and bun's 10,291 ms.

## What it does not compete on

Four more rows from `docs/ARENA.md` §3 (`--clean`, above, is the fifth), each with the number that keeps it out:

- **a call that will not stop at 500 ms** — aetox stops it at 579 ms and answers the next
  call in 4.9 ms; node's `vm` server stops it at 516 ms and answers in 2.0 ms, so this is
  a draw, not a win, and node's `import()` server never stops it at all (the client gave up
  at 3,004 ms). `job.killed` still carries no source frame — `M7` is red until protocol v0
  gives it one.
- **`vite build`** — node 90.62 s, aetox 111.17 s (+22.7%), median of 3; the 375 output
  files are identical.
- **Node's own test suite** — 1,585 of 3,492 (45.4%) against bun's 76.4% (2,668 of 3,493).
  Compatibility is a floor here, not a race.
- **standalone process startup** — ahead of bun since v0.3.5, by an eighth: `.mjs` 22.4 ms against
  25.3, `.ts` 22.7 against 25.8 (24 Dec 2026, bun 1.4.5). A margin that size is not a reason to
  choose a runtime, and every call here runs inside a session.

## Also in the box

These are a build and a dev loop, not the reason the runtime exists — each runs one
job at a time, and each is measured against the cost gates before it stays.

- `aetox-rt build <dir>` — every `*.html` entry bundled with esbuild, Svelte and
  the loaders the harness uses; each page boots in a real browser showing the
  text it was built to produce (F14).
- `aetox-rt dev <dir>` — serves that build, rebuilds on change and reloads the
  page (F21). Full reload, not HMR.
- `aetox-rt check [dir]` — the project's own TypeScript compiler or svelte-check,
  incrementally.
- `aetox-rt go`, `aetox-rt cargo`, `aetox-rt py` — the person's own Go, Rust and
  Python with less waiting (Python on Linux needs bubblewrap;
  [numbers](docs/reports/2026-12-25-lanes.md), [why](docs/adr/0006-other-languages-are-lanes.md)).
- `aetox-rt test --dom=auto` — a file that imports `@testing-library/svelte`
  runs inside a real headless browser page and its result comes back over CDP
  (F19); three of the harness's own tests run there unchanged (F20).

## Install

    npm install -g aetox-runtime

That brings the binary of your platform behind a small Node script
(`packaging/npm`). Without npm, take an archive as below.

## Download and run

Every release carries one archive per platform — Windows and Linux for now; macOS is
out of the release matrix until those two are solid:

| platform | archive |
|---|---|
| Windows x64 | `aetox-rt-<version>-windows-x64.zip` |
| Linux x64 | `aetox-rt-<version>-linux-x64.tar.gz` |

Unpack it and run from that directory — no Node, no Rust toolchain, no install step:

    ./aetox-rt run hello.ts
    ./aetox-rt test --dom=auto .

One binary is both the front door and the host — `aetox-rt` — with the
`esbuild` sidecar beside it, which is the archive's layout. A `target/release`
build tree works too, and `AETOX_RTD=/path/to/aetox-rt` overrides the host.
Each archive has a `.sha256` beside it on the release page. The npm packages are
made from these archives, so the binaries are the same.

Where each platform keeps the icon and the display name:

| platform | what carries it |
|---|---|
| Windows | inside `aetox-rt.exe`: Explorer, Task Manager and the file's Properties read the icon and `Aetox Runtime` out of the exe |
| Linux | `./install.sh` puts `share/applications/aetox-runtime.desktop` and the `hicolor` icons under `$PREFIX`, which is what the app menu and the dock draw; a bare ELF carries no icon |

Both draw the same mark: `docs/assets/mark.svg`, rendered into the `.ico` and the
hicolor tree by `scripts/make-icons.ps1`.

## Build and run

WSL is the reference build. Windows builds natively with the MSVC toolchain:
Visual Studio Build Tools with the C++ workload, and
`rustup toolchain install stable-x86_64-pc-windows-msvc`.

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && cargo build --release'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && target/release/aetox-rt --make-snapshot rust/assets/prelude.snapshot'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && cargo build --release --features embedded-snapshot && cp target/release/aetox-rt bin/aetox-rt'

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt run fixtures/ts/hello.ts'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt test --timeout=1s fixtures/isolation/'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && ./bin/aetox-rt fetch && ./bin/aetox-rt test fixtures/pkg/'

The judge is one command:

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && bash verify/check.sh'

On Windows:

    pwsh -File verify/build-windows.ps1
    pwsh -File verify/windows.ps1
    .\bin\aetox-rt.exe run fixtures\ts\hello.ts

`build-windows.ps1` keeps `CARGO_TARGET_DIR` on C: on purpose: the `v8` crate's
build script symlinks `gn_root` into the target dir when that dir and the cargo
registry sit on different drives, and a non-elevated Windows session may not
create symlinks (`docs/RUN-01.md` §1). It copies `aetox-rtd.exe` into
`target\release\` so `aetox-rt.exe` finds it.

`clippy` and the official Node used as the parity oracle are project-local and
git-ignored: `.tools/clippy/bin` (distro clippy 0.1.93 — this machine has no
rustup) and `.tools/node/bin/node` (official v22.22.1 — the distro Node is built
without amaro, so `--experimental-strip-types` is unavailable in it).

## History — the F-line witnesses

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

## Limits this slice keeps honest

- The RSS cap is a **watchdog** (poll `/proc/<pid>/statm` every 2 ms, SIGKILL),
  not a cgroup or job object — cgroup v2 is not delegated to the user on this
  machine, and the report says `"mechanism":"watchdog"`.
- `--workers=N` is real parallelism: N host processes, each with its own
  isolate. The budget line above is about **one** host (17 MB on the esm
  corpus); four workers cost four hosts, and the report's `peak_rss_mb` is the
  sum (`docs/reports/2026-12-07-bench-native.md`).
- TLS is rustls on the socket thread with Mozilla's root set: `tls.connect`,
  `tls.createServer` and `https.request`/`get`/`createServer` verify the chain
  by default and refuse a server they cannot verify. `getPeerCertificate()`
  answers `{}` — no X.509 parsing is linked — and there are no client
  certificates and no ALPN.
- `child_process` starts a program only when the `run` grant names it
  (`--allow-run=node`, `--allow-run=*`); an unnamed program is refused before
  the process exists. `kill()` ends the direct child, not its tree, and
  `fork()` needs an IPC channel this runtime does not have.
- The heap-kill path (`job.killed reason:"heap"`) is wired but no fixture
  exercises it yet; the process-level RSS kill is the tested boundary.
- TypeScript is transformed in full, but decorators are lowered with the
  `experimentalDecorators` rules whatever their flavour: oxc's transformer
  implements no other lowering, and V8 parses no decorator syntax at all, so a
  preserved stage-3 decorator could not run. `.cts` is not routed through the
  transform yet: the CommonJS wrapper path takes the file first.
- Windows reads its RSS cap from `GetProcessMemoryInfo` on the host process —
  the same watchdog, a different source; `verify/windows.ps1` runs F2–F9, F11
  and F13 there. F10 and F12 stay WSL lines, and `clippy` does not run on
  Windows yet.
- No daemon and no affected-only runs (`docs/RUN-01.md` §3); `build`, `dev`
  and `check` run one job at a time.
- `--dom` needs a browser: Edge or Chrome on Windows, Chromium/Chrome on
  Linux. A machine without one gets a named failure, never a passing file.

## Layout

    rust/src/           aetox-rt: V8 host, loader, TS transform, Node surface, permissions
    rust/src/cli/       the front door: run | test | build | dev | check | fetch | install | mcp, RSS watchdog, store
    tools/              benchmark and N-API symbol tools (cargo package aetox-dev-tools)
    fixtures/           the corpus each F-line runs (owned by the judge)
    verify/             check.sh, probe.py, numbers.sh, README
    docs/               SPEC.md (source of truth), RUN-01.md (this run)

## Licence

MIT — see [LICENSE](LICENSE). The terms of the libraries linked into the
binaries (V8 under BSD 3-Clause, rusty_v8, esbuild) are in
[NOTICE](NOTICE), where Node and Bun carry theirs.
