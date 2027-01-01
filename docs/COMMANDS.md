# The commands

What each command does, and what holds it back. `aetox-rt --help` has every flag. Numbers are in
[the report on the languages](reports/2026-12-25-lanes.md) and in [the arena](ARENA.md).

## Python, Go, Rust, C and C++

CPython, `go`, `cargo`, and `cmake` with GCC do the work: the ones on the computer. [ADR 0006](adr/0006-other-languages-are-lanes.md)
says why, and how each is made to wait less.

- `aetox-rt py [--allow-fs=DIR]... <file.py> | -c <code> | --session` runs Python in a sandbox of the
  operating system: an AppContainer on Windows, bubblewrap with a seccomp filter on Linux. There is no network
  and there are no files but the folders of `--allow-fs`. Every job is a fresh process. Where the
  sandbox cannot be made, the job is refused.
  - `--session` reads `job.start` lines and keeps the next process ready. `--preload=MODULE` imports
    a module into it before the job comes; what the last jobs imported is learned.
  - What the code imports comes with all it needs, and on Windows with its small optional packages (its
    extras up to 40 MB each, 100 MB together). `--with=PACKAGE` is for any other that the code does not
    import by name; when a job missed one that is installed, the answer says which. `--python=PATH` picks the
    interpreter, `--max-memory=1024MB`, `--max-procs=1` and `--timeout=30s` are the limits.
  - On Windows a job that starts another program, such as `git`, needs `--allow-env=PATH` to find it and
    `--max-procs=8` to run it. The program gets the job's sandbox.
  - Needs Windows, or Linux with `bwrap`, user namespaces and kernel 5.3. macOS answers `unimplemented`.
- `aetox-rt go [--cores=N] <go command>` gives the compiler, linker and vet half the logical cores and a larger
  garbage limit; a test or a program gets neither. `go test -run X` of a big package leaves out the
  test files X does not reach. `go run`, and `go test -count=N` of one package, keep what they linked;
  a small package only once it is run again with nothing edited, so that a single run costs what `go` costs.
  `go test ./...` of a module with less than 1 MB of Go is handed to `go` as it is.
- `aetox-rt cargo <cargo command>` copies a dependency that any project here has compiled. On Windows a
  program that is not optimised is linked by the LLD of the same Rust.
- `aetox-rt cmake <cmake arguments>` is for C and C++ with GCC, and is a prototype. Configure with it once
  (`aetox-rt cmake -G Ninja -S . -B build`); `aetox-rt cmake --build build`, `cmake --build build` and `ninja`
  go through it from then on.
  - An object that this computer has made is taken instead of compiled: after a clean, on another branch, in
    another checkout. The debug information, and what an `assert` prints, name the folder it is in. An object that
    holds its folder in another way, as most logging macros do with `__FILE__`, is taken in that folder only.
  - A source that is edited again and again gets its leading `#include` lines precompiled in the background
    (about 150 MB each, six at most). They are used once the source has come out the same with them.
    Not where cmake looks for modules, as it does for C++20 from `cmake_minimum_required` 3.28 on; `CMAKE_CXX_SCAN_FOR_MODULES=OFF`
    ends that.
  - A program that is not optimised is linked by LLD where there is one: `ld.lld` on PATH, or the one of an
    installed Rust.
  - Clang, MSVC, C++ modules, coverage, LTO and a project's own precompiled headers are compiled as ever. A
    launcher you chose, such as ccache, stays.
  - The objects are in `aetox-rt/cc` of the user cache, 4 GB at most. The build folder names this `aetox-rt`: after
    moving it, configure again with `aetox-rt cmake --fresh`.

`go`, `cargo` and `cmake` have the permissions of your account, as they have without the runtime.

### `go` and `cargo` in a sandbox

    aetox-rt go --sandbox test ./...
    aetox-rt cargo --sandbox test

The tool, and every test, build script, macro and program it starts, reads and writes the module or workspace and
nothing else of yours, and has no network but the computer's own loopback. `AETOX_SANDBOX=1` in the environment does the same for
every such line, which is the way to let an agent work alone: set it where the agent is started.

- The flags come before the command of the tool. `--allow-fs=DIR` opens one more folder, `--allow-read=DIR` opens one to read,
  `--allow-env=NAME` passes a variable, `--allow-net=*` opens the network. Each of them asks for the sandbox too.
- Modules and crates are brought in beforehand, outside the sandbox, and nothing of them is run there. Build caches are
  the sandbox's own, one for each project (in `aetox-rt/sandbox` of the user cache, until the project is gone or 30 days unused), so the first build of a project compiles the standard library: 35 to 42 s for a
  small Go test on the computer this was written on, 2.6 s the next time.
- On Windows the folder keeps an entry in its permissions, for these sandboxes alone. `aetox-rt sandbox forget DIR` takes it away.
  The first run in a big folder writes it on every file, about 3 s for 30,000.
- cgo needs its compiler: `--allow-env=PATH --allow-read=<folder of gcc>`, unless that is under `/usr` or Program Files.
- `.git` cannot be written on Linux. On Windows it can. What a sandboxed program changed in your project runs with your rights
  when you run it outside. [ADR 0007](adr/0007-a-sandbox-around-the-lanes.md) has the limits.

## JavaScript and TypeScript

- `aetox-rt run <file.ts|.js|.mjs>` — one job on a fresh V8 isolate: ES modules
  (static, re-export, dynamic import, cycles, top-level await, `import.meta.url`),
  TypeScript transformed in full rather than type-stripped — enum, namespace,
  constructor parameter properties, decorators and JSX/TSX all run, and an
  error still names the `.ts` line the person wrote — the Node/web
  surface below, per-job `fs`/`net`/`env` permissions with named denials, a
  per-job heap cap, and a deterministic mode (fixed clock and PRNG seed).
  `--fallback=node` (or `AETOX_FALLBACK=node`) runs what this runtime cannot do on the system's Node, in an OS sandbox with
  the same grants. Not when the program had printed or changed something before.
  Under `--json` a failure has a `kind`: whose it is ([the contract](A1-TOOL-CONTRACT.md#3-the-codes-the-screen-branches-on)).
- `aetox-rt test [flags] <dir>` — many files, one host process, one fresh isolate
  per file, a per-test timeout that kills the isolate and not the host, JSON
  lines per test, and a final report with the RSS watchdog's mechanism.
  `--max-rss=256MB` kills the one job that crosses the cap and lets the other
  nine pass; `--workers=N` drives N host processes at once, and the report says
  `"hosts":N`, `"execution":"parallel"` — the peak it prints is the sum over
  those hosts, so it scales with N.
  The line of a file with failing tests names each of them in `failed`; `message` is what the first one said.
  The tests read the project's folder and nothing else on the disk, where vitest reads all of it.
  `--allow-fs=DIR` adds a folder, and a file that fails after such a refusal says which path it was.
  `--confirm` runs what failed once more with the project's own vitest and takes its word, so that a gap of
  this runtime is not read as a broken test; that run is node's, with the permissions of your account.
  Two kinds of test want node for good: one that needs vitest's own pool (`cloudflare:test`), and one that
  catches requests inside Node's sockets (msw 3). Snapshots are compared, never written.
  `--allow-net`, `--allow-run` and `--allow-native` (a package with a native addon, such as `sharp`) work as they do for `run`.
  In a vitest project a test file need not import `vitest`: with `globals` nothing does. One with no test in it fails, and so
  does an empty `describe`, unless the config has `passWithNoTests`. Elsewhere a script that does not throw passes.
  Of a folder, `.` included, it runs what `vitest run` would: the files the project's config takes, or without one those named
  `*.test.*` or `*.spec.*`. The project's other scripts are left alone; name such a file, or an `--include`, to run it. Only a
  folder with no test in it that is no project (no `package.json`, not the folder you stand in) is run whole.
- `aetox-rt mcp` — the agent's door, MCP over stdio: `run_js`, `run_tests`, `run_build`,
  `run_python` and `run_node`, and a session that keeps its packages loaded across calls (`--stateful`, on by default). Every call
  runs the entry and the project files behind it from what is on disk now, so an edit is
  seen by the next call; `--clean` asks for a fresh isolate per call instead, and pays for
  it. The session's `--allow-*` flags are a ceiling a call can narrow and never raise, and
  a `run_js` call has a limit on its time, its memory (Buffers included) and the output it
  returns, and can be cancelled (F32, `verify/mcp-session.mjs`). `--audit=FILE` writes one JSONL line
  per grant decision, and `aetox-rt replay <audit>:<job>` plays a record back to the same
  stdout, failure and `--json` exit code (0 or 1). `aetox-mcp.json` runs several MCP servers inside one
  budget, killing and restarting the one that crosses it while the rest keep answering.
  What `run_js` cannot do runs on the system's Node by itself, in an OS sandbox with the call's grants; `--fallback=off` ends that.
  `--sandbox` puts `run_node` in the same sandbox.
  A grant is a guardrail, not a boundary: the job's own isolate has no OS sandbox around
  it, so an allowed job can read what the process can read, and `cwd` is where a job runs
  — not a wall ([`A1-TOOL-CONTRACT.md`](A1-TOOL-CONTRACT.md) §5.1). What a job starts is the exception: its
  child process under bubblewrap on Linux (F31) and an `--allow-scripts` lifecycle script
  under bubblewrap or on Windows in an AppContainer (F30) — [`ARENA.md`](ARENA.md) §4.
  The contract is [`A1-TOOL-CONTRACT.md`](A1-TOOL-CONTRACT.md) §5, the measurements are
  [this report](reports/2026-12-10-agent-runtime.md), and the scoreboard is [`ARENA.md`](ARENA.md).
- `aetox-rt fetch` — lockfile → store: npm tarballs into
  `.aetox-rt/store/node_modules`, sha512 verified, idempotent. Proven with
  `magic-string` (F11) and the 19-package `svelte@5.60.2` tree (F13), including
  the CommonJS packages on the compiler's path (`aria-query`, `axobject-query`).
- `aetox-rt install [--frozen] [--allow-scripts=NAME[,NAME...]|*] [--ignore-scripts]` — package.json →
  `node_modules`, the job `npm ci` does, without npm: packuments from the
  registry (`rust/src/cli/pkg`), npm's semver selection and hoisting, a lockfile in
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
- The surface: 50 of the 54 names in Node's `builtinModules` load (v0.4.0, 25 Dec 2026).
  `node:stream/consumers`, `sys`, `trace_events` and `wasi` do not, and a call that is missing
  from a module that loads fails with an error that names it. [`COMPAT.md`](COMPAT.md) has the
  edges. `net` and `child_process` work behind the `net` and `run` grants.
- `aetox-rt build <dir>` — every `*.html` entry bundled with esbuild, Svelte and
  the loaders the harness uses; each page boots in a real browser showing the
  text it was built to produce (F14).
- `aetox-rt dev <dir>` — serves that build, rebuilds on change and reloads the
  page (F21). Full reload, not HMR.
- `aetox-rt check [dir]` — the project's own TypeScript compiler or svelte-check,
  incrementally. A project that uses a Svelte component from outside its folder is checked in full every
  time: an incremental svelte-check takes such a component for `any`.
- `aetox-rt test --dom=auto` — a file that imports `@testing-library/svelte`
  runs inside a real headless browser page and its result comes back over CDP
  (F19); three of the harness's own tests run there unchanged (F20).

## What holds a job back

This is about JavaScript. Python runs inside the sandbox above, `go` and `cargo` when it is asked for; `cmake` has none.

What a job starts is confined where a
backend exists: on Linux with bubblewrap a job's child process runs in a rebuilt root
where a host path it was not granted is absent rather than refused (`verify/sandbox.sh`
S2, F31), and on Windows an `--allow-scripts` package's lifecycle script runs in an
AppContainer with one ACE per granted root (`verify/sandbox.ps1`, F30). The JavaScript job's own
isolate is not inside an OS sandbox: a grant is a guardrail, not a boundary, and an
allowed job can read what the process can read; Windows job children stay unconfined.
Install lifecycle scripts do not run at all unless `--allow-scripts` names their
package; a named one runs with its own working directory, environment and temp, and its
whole tree is killed at the deadline. A machine with no backend (a Linux without
bubblewrap) runs an **allowed** script unconfined — one line says so, naming the
package and that `--allow-scripts` is why it ran. Measured in [`ARENA.md`](ARENA.md) §4 and
[this note](notes/2026-12-11-S3-appcontainer.md).
Everything else on this page is enforced by the runtime itself.

## Limits

- The RSS cap is a **watchdog** (poll `/proc/<pid>/statm` every 2 ms, SIGKILL),
  not a cgroup or job object — cgroup v2 is not delegated to the user on this
  machine, and the report says `"mechanism":"watchdog"`.
- `--workers=N` is real parallelism: N host processes, each with its own
  isolate. The budget line above is about **one** host (17 MB on the esm
  corpus); four workers cost four hosts, and the report's `peak_rss_mb` is the
  sum ([measured here](reports/2026-12-07-bench-native.md)).
- TLS is rustls on the socket thread with Mozilla's root set: `tls.connect`,
  `tls.createServer` and `https.request`/`get`/`createServer` verify the chain
  by default and refuse a server they cannot verify. `getPeerCertificate()`
  answers `{}` — no X.509 parsing is linked — and there are no client
  certificates and no ALPN.
- `child_process` starts a program only when the `run` grant names it
  (`--allow-run=node`, `--allow-run=*`); an unnamed program is refused before
  the process exists. `kill()` ends the direct child, not its tree, and
  `fork()` is refused by name.
- The heap-kill path (`job.killed reason:"heap"`) is wired but no fixture
  exercises it yet; the process-level RSS kill is the tested boundary.
- TypeScript is transformed in full, but decorators are lowered with the
  `experimentalDecorators` rules whatever their flavour: oxc's transformer
  implements no other lowering, and V8 parses no decorator syntax at all, so a
  preserved stage-3 decorator could not run. `.cts` is not routed through the
  transform yet: the CommonJS wrapper path takes the file first.
- Windows reads its RSS cap from `GetProcessMemoryInfo` on the host process:
  the same watchdog, a different source.
- No daemon and no affected-only runs ([`RUN-01.md`](RUN-01.md) §3); `build`, `dev`
  and `check` run one job at a time.
- `--dom` needs a browser: Edge or Chrome on Windows, Chromium/Chrome on
  Linux. A machine without one gets a named failure, never a passing file.
