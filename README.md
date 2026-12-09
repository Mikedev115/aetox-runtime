<p align="center">
  <img src="docs/assets/mark.svg" width="104" height="104" alt="Aetox Runtime">
</p>

<h1 align="center">Aetox Runtime</h1>

<p align="center">
  <b>An agent-first JavaScript / TypeScript runtime and toolchain.</b><br>
  Built for the thing that runs code fifty times an hour: an AI agent.
</p>

<p align="center">
  <a href="verify/check.sh"><img alt="verify F1–F17, F19–F21 PASS; F18 open" src="https://img.shields.io/badge/verify-F1--F17%20%C2%B7%20F19--F21%20PASS-3fb950?style=flat-square&labelColor=16212b"></a>
  <a href="docs/reports/2026-12-07-f18-harness-svelte.md"><img alt="F18 284/285" src="https://img.shields.io/badge/F18-284%2F285-d29922?style=flat-square&labelColor=16212b"></a>
  <img alt="protocol v0" src="https://img.shields.io/badge/protocol-v0-4cc4f7?style=flat-square&labelColor=16212b">
  <img alt="CLI Go" src="https://img.shields.io/badge/CLI-Go-00ADD8?style=flat-square&labelColor=16212b">
  <img alt="host Rust + V8" src="https://img.shields.io/badge/host-Rust%20%2B%20V8-b7410e?style=flat-square&labelColor=16212b">
  <img alt="license MIT" src="https://img.shields.io/badge/license-MIT-4cc4f7?style=flat-square&labelColor=16212b">
</p>

<p align="center">
  <b>Status: Slice 1 and its toolchain run — witnessed.</b> <code>verify/check.sh</code> passes
  <b>F1–F12, F14–F17 and F21</b> on WSL (Ubuntu 26.04, 16 cores, 7 Dec 2026); the two DOM lines
  <b>F19/F20</b> pass on Windows, where Edge is — <code>1/1</code> fixture, <code>3/3</code> harness tests.<br>
  <b>F18 is open</b>: 284 of 285 harness components compile byte-identical to Node, and one
  comment placement differs by 4 bytes (<code>docs/reports/2026-12-07-f18-harness-svelte.md</code>).<br>
  CLI <code>aetox-rt</code> · npm <code>aetox-runtime</code> · protocol v0 (<code>docs/RUN-01.md</code> §4)
</p>

> Aetox Runtime is a separate, open-source project.
> The Aetox harness is not open source, and nothing in this repository changes that.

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
- `aetox-rt fetch` — lockfile → store: npm tarballs into
  `.aetox-rt/store/node_modules`, sha512 verified, idempotent. Proven with
  `magic-string` (F11) and the 19-package `svelte@5.60.2` tree (F13), including
  the CommonJS packages on the compiler's path (`aria-query`, `axobject-query`).
- `aetox-rt install [--frozen] [--ignore-scripts]` — package.json →
  `node_modules`, the job `npm ci` does, without npm: packuments from the
  registry (`internal/pkg`), npm's semver selection and hoisting, a lockfile in
  npm's own v3 shape, and every file a hardlink into the store's per-version
  cache. Workspaces (`workspaces`, either spelling) and `file:`/local-path
  dependencies are installed as links — a junction on Windows, a relative
  symlink elsewhere — with their own dependencies hoisted into the same tree;
  the lockfile records them as `"link": true` beside the directory entry, as
  npm does.
- Install scripts run by default, as in npm and Bun — `preinstall`, `install`
  and `postinstall` for a registry package, `prepare` for a linked directory,
  and all four for the project itself, each in its package, with an allowlisted
  environment, a temporary directory of its own, a deadline (`--script-timeout`,
  300s) and its whole process tree killed when it passes it; `--ignore-scripts`
  turns them off, and a failure names the package and prints the end of what it
  said. Deno blocks install scripts by default; we do not, because a package
  such as esbuild or rollup installs its platform binary from one, and an
  install that skips it produces a tree that cannot run. What is *not* yet
  enforced is path- and network-level confinement of the child process: the
  script gets its own working directory, environment and temp, but not an OS
  sandbox (an AppContainer on Windows, a namespace on Linux) — that is the next
  step, and until it lands a script can read what the user can read.
- `aetox-rt build <dir>` — every `*.html` entry bundled with esbuild, Svelte and
  the loaders the harness uses; each page boots in a real browser showing the
  text it was built to produce (F14).
- `aetox-rt dev <dir>` — serves that build, rebuilds on change and reloads the
  page (F21). Full reload, not HMR.
- `aetox-rt check <dir>` — the project's own TypeScript compiler, run as a job.
- `aetox-rt test --dom=auto` — a file that imports `@testing-library/svelte`
  runs inside a real headless browser page and its result comes back over CDP
  (F19); three of the harness's own tests run there unchanged (F20).
- The surface: `process`, `console`, `Buffer`, `fs`, `path`, `URL`/`url`,
  timers, `crypto`, `TextEncoder`/`TextDecoder`, `structuredClone`, `atob`/`btoa`,
  `fetch` behind the `net` grant (HTTP/1.1 over `http:` and `https:`), and the
  36 `node:` builtins a package graph reaches for — the base set (`events`,
  `stream`, `util`, `os`, `async_hooks`, `module`), the socket stack (`net`,
  `http`, `tls`, `https`, `dns`) and `child_process` behind the `run` grant.
  `fixtures/nodecompat/`, `fixtures/net/`, `fixtures/tls/` and
  `fixtures/child/` are their tests; the surface fixture is byte-identical to
  Node, ESM and CJS. Anything outside it fails with a named error.

## Download and run

Every release carries one archive per platform, with the CLI and its host side by side:

| platform | archive |
|---|---|
| Windows x64 | `aetox-rt-<version>-windows-x64.zip` |
| Linux x64 | `aetox-rt-<version>-linux-x64.tar.gz` |
| macOS Apple silicon | `aetox-rt-<version>-macos-arm64.tar.gz` |
| macOS Intel | `aetox-rt-<version>-macos-x64.tar.gz` |

Unpack it and run from that directory — no Node, no Rust toolchain, no install step:

    ./aetox-rt run hello.ts
    ./aetox-rt test --dom=auto .

The CLI finds `aetox-rtd` beside itself, which is the archive's layout; a
`target/release` build tree works too, and `AETOX_RTD=/path/to/aetox-rtd`
overrides both. Each archive has a `.sha256` beside it on the release page. The
npm name `aetox-runtime` is reserved and carries no binaries yet.

Where each platform keeps the icon and the display name:

| platform | what carries it |
|---|---|
| Windows | inside `aetox-rtd.exe`: Explorer, Task Manager and the file's Properties read the icon and `Aetox Runtime` out of the exe |
| macOS | `Aetox Runtime.app` in the archive holds both binaries and `aetox.icns`; `./aetox-rt` beside it is a symlink into the bundle, and the CLI resolves it |
| Linux | `./install.sh` puts `share/applications/aetox-runtime.desktop` and the `hicolor` icons under `$PREFIX`, which is what the app menu and the dock draw; a bare ELF carries no icon |

## Build and run

WSL is the reference build. Windows builds natively with the MSVC toolchain:
Visual Studio Build Tools with the C++ workload, and
`rustup toolchain install stable-x86_64-pc-windows-msvc`.

    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && cargo build --release'
    wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && go build -o bin/aetox-rt ./cmd/aetox-rt'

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

## The witnesses — `verify/check.sh`, 6 Dec 2026

| # | Line | What the command showed |
|---|---|---|
| F1 | clean build | `cargo build --release`, `cargo clippy --release -- -D warnings`, `go build ./...`, `go vet ./...` — all exit 0, no warning lines |
| F2 | a job runs | `run fixtures/ts/hello.ts` → `job.result ok:true` ms 68, exit 0; `throws.ts` → exit 1, `job.error` `loc` `throws.ts:3` |
| F3 | ES modules | `test fixtures/esm/` → passed 10/10: static, re-export, dynamic, cycle, TLA, `import.meta.url` |
| F4 | TS strip | `test fixtures/strip/` → 12/12 accepted forms pass; 4/4 refused named — `enum@r01:1`, `namespace@r02:1`, `parameter-property@r03:2`, `decorator@r04:2` |
| F5 | the surface | `test fixtures/api/` → passed 12/12; stdout vs Node 12/12 identical |
| F6 | permissions | `test fixtures/perm/` → 3 denials named (`denied: env AETOX_SECRET_TOKEN`, `denied: fs /etc/hostname`, `denied: net example.com`), 9–73 ms each, no hang |
| F7 | budget | `test --max-rss=256MB fixtures/budget/` → 9 pass, `zz-rss-hog` `killed reason:rss`, mechanism `watchdog`, whole-tree peak RSS 272 MB (limit 400) |
| F8 | determinism | `test --deterministic fixtures/det/` ×3 identical after ms-strip; `run --deterministic` ×3 identical for 3 files |
| F9 | many isolates, one process | `test --workers=4 --timeout=1s fixtures/isolation/` → 19/20 pass, `zz-endless` timeout at 1000 ms, report `hosts:1` |
| F10 | against Node | see the table below (`verify/numbers.txt`, same machine, same inputs) |
| F11 | real package | `aetox-rt fetch` then `test fixtures/pkg/` → `magic-string` from the store, `pkg: xabc` equals Node's |
| F12 | parity with Node | every F3–F5 fixture: esm 10/10, strip 12/12, api 12/12 byte-identical to `node --experimental-strip-types` |
| F13 | svelte parity | `test fixtures/svelte/` via `compile.mjs` → 20/20 identical to `svelte@5.60.2` on Node, digest 11396, exit 0 |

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
- On macOS the RSS cap is not enforced: the sampler is a stub there
  (`internal/rtd/sampler_other.go`), so `--max-rss` neither reports a peak nor
  kills a job. Linux and Windows enforce it.
- `--dom` needs a browser: Edge or Chrome on Windows, a PATH entry or an
  `/Applications` bundle on macOS, Chromium/Chrome on Linux. A machine without
  one gets a named failure, never a passing file.

## Layout

    cmd/aetox-rt/       Go CLI: run | test | build | dev | check | fetch
    internal/           protocol client, runner, RSS watchdog, store
    rust/src/           V8 host: loader, TS strip, Node surface, permissions
    fixtures/           the corpus each F-line runs (owned by the judge)
    verify/             check.sh, probe.py, numbers.sh, README
    docs/               SPEC.md (source of truth), RUN-01.md (this run)

## Licence

MIT — see [LICENSE](LICENSE). The terms of the libraries linked into the
binaries (V8 under BSD 3-Clause, rusty_v8, esbuild, `golang.org/x/sys`) are in
[NOTICE](NOTICE), where Node and Bun carry theirs.
