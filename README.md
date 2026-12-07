<p align="center">
  <img src="docs/assets/mark.svg" width="104" height="104" alt="Aetox Runtime">
</p>

<h1 align="center">Aetox Runtime</h1>

<p align="center">
  <b>An agent-first JavaScript / TypeScript runtime and toolchain.</b><br>
  Built for the thing that runs code fifty times an hour: an AI agent.
</p>

<p align="center">
  <a href="verify/check.sh"><img alt="verify F1–F17 PASS" src="https://img.shields.io/badge/verify-F1--F17%20PASS-3fb950?style=flat-square&labelColor=16212b"></a>
  <img alt="F18 284/285" src="https://img.shields.io/badge/F18-284%2F285-d29922?style=flat-square&labelColor=16212b">
  <img alt="protocol v0" src="https://img.shields.io/badge/protocol-v0-4cc4f7?style=flat-square&labelColor=16212b">
  <img alt="CLI Go" src="https://img.shields.io/badge/CLI-Go-00ADD8?style=flat-square&labelColor=16212b">
  <img alt="host Rust + V8" src="https://img.shields.io/badge/host-Rust%20%2B%20V8-b7410e?style=flat-square&labelColor=16212b">
  <img alt="license MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-4cc4f7?style=flat-square&labelColor=16212b">
</p>

<p align="center">
  <b>Status: Slice 1 runs — a job, a corpus, a build, and the harness's own components.</b><br>
  <code>verify/check.sh</code> prints <code>PASS</code> for <b>F1–F17</b> on WSL (Ubuntu, 16 cores,
  7 Dec 2026), each line with the number it saw. <b>F18</b> is reported, not green:
  <b>284 of 285</b> harness components compile byte-identical to node, and the one
  that does not is written up in
  <a href="docs/reports/2026-12-07-f18-harness-svelte.md">docs/reports</a>.<br>
  Windows builds natively and passes <b>F2–F9, F11 and F13</b>
  (<code>verify/windows.ps1</code>, 6 Dec 2026).<br>
  CLI <code>aetox-rt</code> · npm <code>aetox-runtime</code> · protocol v0 (<code>docs/RUN-01.md</code> §4)
</p>

> Aetox Runtime is a separate, open-source project.
> The Aetox harness is not open source, and nothing in this repository changes that.

## What runs today

- `aetox-rt run <file.ts|.js|.mjs>` — one job on a fresh V8 isolate: ES modules
  (static, re-export, dynamic import, cycles, top-level await, `import.meta.url`),
  TypeScript strip-only with a named refusal per unsupported form, the Node/web
  surface below, per-job `fs`/`net`/`env` permissions with named denials, a
  per-job heap cap, and a deterministic mode (fixed clock and PRNG seed).
  `process.argv` is node's shape — `[execPath, entry, ...args]` — so a script
  written for node reads its own arguments from `slice(2)`.
- `aetox-rt test [flags] <dir>...` — many files, one host process, one fresh
  isolate per file, a per-test timeout that kills the isolate and not the host,
  JSON lines per test, and a final report with the RSS watchdog's mechanism.
  `--max-rss=256MB` kills the one job that crosses the cap and lets the other
  nine pass; `--workers=N` runs N host processes in parallel; `--include=GLOB`
  picks the files; a file that imports `vitest` runs on the shim in
  `rust/src/js/vitest.js`, with its suite files sharing one host.
- `aetox-rt build [--out=dist] [--minify] <dir>` — every `*.html` in the
  directory becomes a bundle: esbuild for the module graph, the TypeScript strip
  for `.ts` and `lang="ts"`, and svelte's own compiler for `.svelte` components
  (`internal/bundle`). The Aetox harness builds its own frontend this way.
- `aetox-rt fetch` — lockfile → store: npm tarballs into
  `.aetox-rt/store/node_modules`, sha512 verified, idempotent. Proven with
  `magic-string` (F11) and the 19-package `svelte@5.60.2` tree (F13), including
  the CommonJS packages on the compiler's path (`aria-query`, `axobject-query`).
- The surface: `process`, `console`, `Buffer`, `fs`, `path`, `URL`/`url`,
  timers, `crypto`, `TextEncoder`/`TextDecoder`, `structuredClone`, `atob`/`btoa`,
  `Event`/`EventTarget`/`AbortController`, `fetch` behind the `net` grant.
  Anything outside it fails with a named error and the way out.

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

## The witnesses — `verify/check.sh`, 7 Dec 2026

| # | Line | What the command showed |
|---|---|---|
| F1 | clean build | `cargo build --release`, `cargo clippy --release -- -D warnings`, `go build ./...`, `go vet ./...` — all exit 0, no warning lines |
| F2 | a job runs | `run fixtures/ts/hello.ts` → `job.result ok:true` ms 71, exit 0; `throws.ts` → exit 1, `job.error` `loc` `throws.ts:3` |
| F3 | ES modules | `test fixtures/esm/` → passed 10/10: static, re-export, dynamic, cycle, TLA, `import.meta.url` |
| F4 | TS strip | `test fixtures/strip/` → 12/12 accepted forms pass; 4/4 refused named — `enum@r01:1`, `namespace@r02:1`, `parameter-property@r03:2`, `decorator@r04:2` |
| F5 | the surface | `test fixtures/api/` → passed 12/12; stdout vs Node 12/12 identical |
| F6 | permissions | `test fixtures/perm/` → 3 denials named (`denied: env AETOX_SECRET_TOKEN`, `denied: fs /etc/hostname`, `denied: net example.com`), 6–71 ms each, no hang; the symlink and `import` escapes denied too |
| F7 | budget | `test --max-rss=256MB fixtures/budget/` → 9 pass, `zz-rss-hog` `killed reason:rss`, mechanism `watchdog`, whole-tree peak RSS 17.65 MB (limit 400) |
| F8 | determinism | `test --deterministic fixtures/det/` ×3 identical after ms-strip; `run --deterministic` ×3 identical for 3 files |
| F9 | many isolates, one process | `test --workers=4 --timeout=1s fixtures/isolation/` → 19/20 pass, `zz-endless` timeout at 1000 ms, report `hosts:4`, execution parallel; two files sharing a global name stay separate |
| F10 | against Node | see the table below (`verify/numbers.txt`, same machine, same inputs) |
| F11 | real package | `aetox-rt fetch` then `test fixtures/pkg/` → `magic-string` from the store, `pkg: xabc` equals Node's |
| F12 | parity with Node | every F3–F5 fixture: esm 10/10, strip 12/12, api 12/12 byte-identical to `node --experimental-strip-types` |
| F13 | svelte parity | `test fixtures/svelte/` via `compile.mjs` → 20/20 identical to `svelte@5.60.2` on Node, digest 11396, exit 0 |
| F14 | build path | `verify/bundle.sh` → 8/8 pages built and booted, each with the text it was built for (plain, svelte, loaders, glob, two `x2`, katex) |
| F15 | named API, not silent | a script importing `node:worker_threads` and one importing a missing export both fail with the API named, the machine code (`unimplemented:node:worker_threads`, `unimplemented:export:node:fs#copyFileSync`) and "run with node"; the same files exit 0 on node |
| F16 | files written | `verify/writeback/` → 3 files, byte-identical trees on both runtimes, stdout too |
| F17 | who ran it | every `job.result`, `job.error`, `test` line and report carries `"runtime":"aetox-rt 0.1.0"` |
| F18 | the harness's own components | 285 `.svelte` files of the Aetox frontend, preprocessed once on node, compiled by both: **284/285** byte-identical. The one difference (a comment printed after `case` instead of before) is in `docs/reports/2026-12-07-f18-harness-svelte.md` |

### F10 — this machine, 7 Dec 2026

| corpus | runtime | files | wall | peak RSS |
|---|---|---|---|---|
| startup (`ts/empty.ts`) | aetox-rt | 1 | 292.7 ms | 17.6 MB |
| startup (`ts/empty.ts`) | node 22.22.1 | 1 | 429.0 ms | 58.8 MB |
| `fixtures/esm/` | aetox-rt | 10 | 562.4 ms | 17.8 MB |
| `fixtures/esm/` | node 22.22.1 | 10 | 5308.4 ms | 62.2 MB |
| `fixtures/api/` | aetox-rt | 12 | 649.2 ms | 36.9 MB |
| `fixtures/api/` | node 22.22.1 | 12 | 6039.8 ms | 72.4 MB |

Method: `verify/numbers.sh`; each side runs the same corpus with the same flags;
wall clock around the process, peak RSS by sampling the process tree every 2 ms;
startup is a one-empty-file run. Node is slower here because every `.ts` parse
pays for type stripping; ours strips in the same pass as the load.

### Beside other runtimes

`verify/runtimes.sh` runs the same job families on aetox-rt, node, bun and deno
and prints one table; the write-up is
[docs/reports/2026-12-07-runtimes.html](docs/reports/2026-12-07-runtimes.html).
The short version: eight jobs at once cost 30 MB here against 141 MB for bun and
330 MB for eight node processes, per file this runtime is the cheapest at
14.1 ms, and startup is not ours — bun takes 24.8 ms against 310 ms here.

## Limits this slice keeps honest

- The RSS cap is a **watchdog** (poll `/proc/<pid>/statm` every 2 ms, SIGKILL),
  not a cgroup or job object — cgroup v2 is not delegated to the user on this
  machine, and the report says `"mechanism":"watchdog"`.
- `--workers=N` gives N host processes; each has its own isolates, and a killed
  isolate leaves its host running. Fewer workers than files means a file waits
  for a host — there is no queue beyond that.
- `fetch` speaks HTTP/1.1 over `http:` only; `https:` returns a named
  `AetoxUnsupported` error instead of opening a socket.
- The heap-kill path (`job.killed reason:"heap"`) is wired but no fixture
  exercises it yet; the process-level RSS kill is the tested boundary.
- TypeScript is strip-only: no enum, namespace, parameter properties or
  decorators — each refused with `unsupported-syntax:<what>` at file:line.
- Windows reads its RSS cap from `GetProcessMemoryInfo` on the host process —
  the same watchdog, a different source; `verify/windows.ps1` runs F2–F9, F11
  and F13 there. F10, F12 and F18 stay WSL lines, and `clippy` does not run on
  Windows yet.
- F18 is 284/285, not 285/285; `docs/SPEC.md:95` is therefore not met, and the
  line stays reported until it is.
- No daemon, no dev server, no affected-only runs (`docs/SPEC.md` §1).

## Where this is going

- [`docs/SPEC.md`](docs/SPEC.md) — what the product is, phase by phase (R1–R6, A1).
- [`docs/RUN-01.md`](docs/RUN-01.md) — the first run: protocol, surface, finish lines.
- [`docs/adr/0002-startup-on-a-native-disk.md`](docs/adr/0002-startup-on-a-native-disk.md) — why startup is measured on a native disk, and why the target is not "half of node".
- [`docs/A1-TOOL-CONTRACT.md`](docs/A1-TOOL-CONTRACT.md) — what the Aetox app needs to give an agent a run-JS tool.

## Layout

    cmd/aetox-rt/       Go CLI: run | test | build | fetch | version
    internal/           protocol client, runner, bundle, test runner, RSS watchdog, store
    rust/src/           V8 host: loader, TS strip, Node surface, permissions
    fixtures/           the corpus each F-line runs (owned by the judge)
    verify/             check.sh, probe.py, measure.py, numbers.sh, runtimes.sh, README
    docs/               SPEC.md (source of truth), RUN-01.md, reports/, adr/

## Licence

MIT OR Apache-2.0, at your option — see [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).
