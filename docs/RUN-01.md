# RUN-01 — Slice 1: one job, witnessed

The first run of the runtime team. Its job is not "R1 done"; it is **one real
job, executed by our own binaries, proven on this machine, with every claim
backed by a command**.

Everything below is fixed before the seats start. A seat that needs a change to
§4 (the protocol) or §6 (the finish lines) asks the head first.

## 1. Why this boundary — measured, not assumed

| Fact | How it was measured | Consequence |
|---|---|---|
| The `v8` crate does not build on native Windows here | `cargo build` → `symlink_dir failed: privilege not held`; a plain `New-Item -ItemType SymbolicLink` fails the same way (Developer Mode off, not elevated) | The run builds **on WSL only** (`Ubuntu 26.04`, cargo 1.93.1, 16 cores, 7 GB RAM) |
| The `v8` crate builds on WSL | crate 158.0.0 compiled and linked; only our 15-line probe failed, on the 158 scope API | Rust + V8 is viable; pin `v8 = "=158.0.0"` |
| Windows does build, once the target dir shares a drive with the cargo registry | the `symlink_dir ... privilege not held` above comes from the v8 build script's `gn_root` link, which it creates only when target and crate source sit on different drives; with `CARGO_TARGET_DIR` on C: the same crate 158.0.0 links with MSVC (14.44) | Native Windows build: `verify/build-windows.ps1`; gate `verify/windows.ps1` (F2–F9, F11, F13; added 6 Dec 2026, after this run) |
| `svelte@5.60.2`'s compiler imports 9 third-party packages plus `Buffer` | `npm pack svelte@latest` → grep over `src/compiler`: esrap, estree-walker, is-reference, @jridgewell/remapping, @jridgewell/sourcemap-codec, locate-character, magic-string, zimmerframe, estree | Svelte parity cannot be a first-slice item; it needs the package store, so it is Wave B |

## 2. In this run

- One binary: `aetox-rt` (Rust, since the rust-only move of 14 Dec 2026) — the
  only thing a person types, and with `--host` the host that holds V8 and runs
  jobs. (The first run had two: a Go CLI and the Rust `aetox-rtd` host.)
- One JSON-line protocol between front door and host (§4), over stdio.
- ES modules: static import, re-export, dynamic import of a relative path,
  cycles, top-level await, `import.meta.url`.
- TypeScript transformed in full: enum, namespace, constructor parameter
  properties, decorators and JSX/TSX all run, and a compile error still names
  the `.ts` line the person wrote.
- The Node/web surface listed in §5 — the seed of SPEC §4.2's named list.
- Per-job permissions for `fs`, `net`, `env`, with named denials.
- A per-job heap cap and a per-process RSS cap, with the mechanism actually
  used reported in the JSON (`cgroup` / `rlimit` / `watchdog`).
- Deterministic mode: fixed clock, fixed PRNG seed, sorted test order.
- `aetox-rt test`: many files, many isolates, **one** host process, one JSON
  line per test, a per-test timeout, failures isolated from each other.
- A package store fed from a lockfile, proven with one real package
  (`magic-string`), so `import 'magic-string'` works with no `node_modules`.
- `verify/check.sh`: one command that runs every finish line and prints
  `PASS`/`FAIL` per line with its number.

## 3. Not in this run

Named so nobody thinks they were forgotten: svelte parity (Wave B at the
earliest, needs §1's nine packages), the daemon and queue for many agents,
affected-only runs from the import graph, the dev server, the bundler, Windows
Job Objects, an editor/LSP, and any `.exe` build. The Aetox harness is not
touched — not one file under `D:\Aetox\aetox`.

## 4. Protocol v0 — frozen

One JSON object per line. The front door writes to the host's stdin; the host writes to
stdout. The host's stderr carries human logs only, never protocol.

    → {"v":0,"op":"job.start","id":1,"job":{
         "entry":"fixtures/ts/hello.ts","cwd":"…","argv":[],
         "env":{"K":"V"},
         "allow":{"fs":["…"],"net":["…"],"env":["…"]},
         "limits":{"heap_mb":64,"timeout_ms":1000},
         "deterministic":{"clock_ms":1700000000000,"seed":42}}}
    → {"v":0,"op":"job.cancel","id":1}
    → {"v":0,"op":"shutdown"}
    ← {"v":0,"ev":"ready"}
    ← {"v":0,"ev":"job.start","id":1}
    ← {"v":0,"ev":"out","id":1,"text":"one line, no trailing newline"}
    ← {"v":0,"ev":"err","id":1,"text":"…"}
    ← {"v":0,"ev":"job.result","id":1,"ok":true,"ms":12,"peak_heap_mb":9}
    ← {"v":0,"ev":"job.error","id":1,"code":"denied: net api.example.com",
       "message":"…","loc":{"file":"a.ts","line":3,"col":7},"ms":4}
    ← {"v":0,"ev":"job.killed","id":1,"reason":"rss|heap|timeout","ms":900,
       "loc":{"file":"a.mjs","line":3,"col":1}}

`loc` names the **source** file the user wrote, never the stripped output. On
`job.error` it is always there. On `job.killed` it is **optional**: it is present
when the host saw a JS frame at the moment it stopped the job, and names the line
that was running — the one line a person needs to see what spun. A kill that
lands with no frame to name (between statements, or inside code V8 has none for)
carries no `loc`, and a reader must not assume one.
CLI exit codes: `0` every job passed, `1` a job failed, `2` usage or internal
error.

## 5. The surface §5 of SPEC calls "named packages" starts here

`process` (argv, env, exit, cwd, platform, versions) · `console` · `Buffer`
(alloc/from/slice/length/toString utf8|hex|base64) · `fs` readFileSync,
writeFileSync, existsSync, readdirSync, statSync, mkdirSync · `path` join,
resolve, dirname, basename, extname, sep, posix · `URL`, `url.fileURLToPath`,
`url.pathToFileURL` · timers (`setTimeout`, `setInterval`, `clearTimeout`,
`clearInterval`, `setImmediate`, `queueMicrotask`) · `crypto.randomUUID`,
`getRandomValues`, `randomBytes` · `TextEncoder`, `TextDecoder` ·
`structuredClone` · `atob`, `btoa` · `fetch` behind the `net` grant.

Anything outside this list must fail with a named error, not a silent
`undefined`.

## 6. Finish lines — the only definition of done

Each is one line in `verify/check.sh`, one owner, and a number.

| # | Proves | Command | Must show |
|---|---|---|---|
| F1 | clean build | `cargo build --release` + `clippy -D warnings` | exit 0, no warnings |
| F2 | a job runs | `aetox-rt run fixtures/ts/hello.ts` | `job.result ok:true`, exit 0; and `throws.ts` → exit 1 with `loc` on the `.ts` line |
| F3 | ES modules | `aetox-rt test fixtures/esm/` | every case in §2 passes, cycles included |
| F4 | TS strip | `aetox-rt test fixtures/strip/` | 12 accepted forms pass, 4 refused forms give `unsupported-syntax:<what>` at file:line |
| F5 | the surface | `aetox-rt test fixtures/api/` | each §5 name behaves as Node does (golden per case) |
| F6 | permissions | `aetox-rt test fixtures/perm/` | 3 denials named (`denied: net …`), each under 200 ms, no hang |
| F7 | budget | `aetox-rt test --max-rss=256MB fixtures/budget/` | the 1 GB job is `killed reason:rss`; the other 9 pass; runner peak RSS ≤ 400 MB; `mechanism` reported |
| F8 | determinism | `aetox-rt test --deterministic fixtures/det/` ×3 | three outputs byte-identical |
| F9 | many isolates, one process | `aetox-rt test --workers=4 --timeout=1s fixtures/isolation/` | the endless job is `timeout`, 19 pass, host process count = 1 in the report |
| F10 | against Node | the F3/F5 corpus under `node --experimental-strip-types` and under `aetox-rt` | a table: wall time, peak RSS, startup, per corpus, this machine |
| F11 | real package | `aetox-rt fetch` then `aetox-rt test fixtures/pkg/` | `magic-string` imported from the store, output equals Node's |
| F12 | parity with Node | every F3–F5 fixture | stdout byte-identical to `node --experimental-strip-types` |

**Wave B, only after every F1–F12 line is green**

| # | Proves | Command | Must show |
|---|---|---|---|
| F13 | svelte parity | `aetox-rt test fixtures/svelte/` with 20 fixtures | output byte-identical to `svelte@5.60.2` run on Node |

## 7. Who owns what — file boundaries, not job titles

| Seat | Owns | Never touches |
|---|---|---|
| head (main assistant) | `docs/RUN-01.md` (§4 is the protocol — one copy, never a second), `Cargo.toml` (workspace), `README.md`, this run's order and gates | the three trees below, while a wave is running |
| rt-core | `rust/src/` host — loader, strip, API surface, permissions, heap cap | `rust/src/cli/`, `verify/` |
| rt-toolchain | `rust/src/cli/` — front door, protocol client, caps, runner, store, bundler, report | `verify/` |
| rt-verify | `verify/` — fixtures, goldens, `check.sh`, the numbers script, the judge of every F-line | `rust/` |

## 8. Order — one continuous run, no approval step

The run is started once and ends once. Nobody waits for a yes between stages;
the only condition between Wave A and Wave B is Gate A being green, and the
head checks that itself.

1. Head freezes §4 and lays the skeleton.
2. Wave A starts all three seats at once: rt-core on F2–F6/F8, rt-toolchain on
   F1/F7/F9/F10/F11, rt-verify on the corpus and `check.sh` written against
   §4 — the verifier does not read the implementations before writing its
   fixtures.
3. Gate A: the head runs `verify/check.sh`. Each red line goes back to its
   owner with the command and the output. At most three fix rounds per line.
4. Wave B starts the moment every F1–F12 line is green — same seats, same run,
   no separate decision.
5. Gate B, then the report: every F-line with its number, what is still open.

**Hard budget: four hours from the first seat starting.** At the budget the
head stops the wave, keeps whatever is green, and writes the report. A run that
ends at the budget with eight green lines is a finished run; a run that never
ends is not.

## 9. Rules every seat works under

- Build and run inside WSL: `wsl -d Ubuntu -e bash -lc 'cd /mnt/d/Aetox/aetox-runtime && …'`.
  A Windows build is not attempted; §1 is why.
- Dependencies: what `rust/Cargo.toml` lists, plus the pinned esbuild sidecar
  (ADR 0005). Nothing else without the head's yes.
- No `git` writes from a seat — no commit, tag, push, branch. The head commits.
- No file outside `D:\Aetox\aetox-runtime`. No network except crates.io and
  the npm registry. No keys, no money.
- A claim without a command behind it is not a result. Report per F-line:
  `PASS`/`FAIL`, the command, the number, the files touched.
- Three failed attempts on one F-line is a stop: report what was tried and
  what blocks it, and move on.

## 10. How this run ends

Green Gate B: `README.md` status changes from "design only" to what actually
runs, with the F10 table pasted in, and SPEC §4.2 gets its first real list.

Red Gate A or B: the same report, with the failing lines named and their
output, and nothing claimed that did not run. That is still a finished run.
