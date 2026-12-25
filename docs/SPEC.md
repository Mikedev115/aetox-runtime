# Aetox Runtime — specification

This document is the source of truth for what we build and in what order.
It replaces the first draft of 6 Dec 2026. Every decision below was made on
6 Dec 2026 unless marked otherwise. For what a release does today, start at
[`docs/README.md`](README.md).

## 1. What this is for

A runtime an AI agent uses to run, test and build JavaScript, to run Python in a
sandbox, and to wait less for Go and Rust (since v0.4.0, ADR 0006) — and a base that
other people's frameworks can embed. Two goals, in this order:

- **C — a base.** Embeddable from day one: a Rust crate, and a versioned
  JSON protocol over stdio (`docs/RUN-01.md` §4) that any language can drive.
  A framework puts the runtime inside its own program; it does not shell out
  to a CLI.
- **B — the proof.** The Aetox harness runs its real toolchain on it. Aetox is
  the first user and the proving ground, not the owner.

The scheduler is not a headline, it is the mechanism: a base that cannot keep
many agents inside one budget is not a base.

No framework of ours is planned: on 6 Dec 2026 the decision was to keep the
stack we already use. The runtime must still not depend on one — other
frameworks have to be able to use it without the Aetox harness.

## 2. Non-goals

- No JavaScript engine of our own in v1 (research track only, no date).
- No second engine in v1; QuickJS-ng stays an option behind the engine trait for
  small-RAM machines after v1.
- Not "all of Node". Compatibility grows from real failures.
- No engine of our own for another language. Python, Rust and Go are lanes around
  CPython, cargo and go (ADR 0006, 25 Dec 2026).
- No `node_modules` for the toolchain itself. App packages are fetched as
  tarballs into a content-addressed store.

## 3. Architecture

    front door (Rust) ──stdio JSON── host (Rust) ── isolates (V8)
                            │
                            └── esbuild sidecar (pinned third-party binary)

- **Rust** owns everything we write: V8, the module loader, the Node/web API
  surface, the sandbox, and the toolchain — the daemon, queue, budget
  accounting, dev server, test runner, package fetch and the agent protocol.
  One binary, `aetox-rt`, is the front door; started with `--host` it is the
  protocol loop its verbs drive.
- **esbuild** is a sidecar binary, pinned by version and driven over its
  service protocol (ADR 0005).
- They speak stdio JSON. A runtime crash cannot kill the front door, and
  Windows builds stay simple (no cgo/FFI).

### 3.1 Budgets and crashes

- A worker process hosts many isolates; the process count follows the core count.
- **Hard cap at the process** by a watchdog: the host's RSS is sampled every
  2 ms (`/proc/<pid>/statm` on Linux, `GetProcessMemoryInfo` on Windows) and the
  process is killed when the tree crosses it. cgroup v2 is not delegated to the
  user on the reference machine, so no cgroup backs this; the report says
  `"mechanism":"watchdog"` and `docs/COMMANDS.md` says the same.
- **Soft cap at the isolate** (V8 heap limit), with a clear thrown error.
- A job that trips its cap dies alone; the queue reschedules the rest.

### 3.2 Determinism

Fixed clock, fixed PRNG seed, fixed test order, fixed environment. A run that
fails on one machine fails on the next.

### 3.3 Output

One JSON line per event and per result: source-mapped `file:line`, duration,
first failure in full, the rest one line each.

### 3.4 Permissions

Per job: `fs`, `net`, `env`, `run`. `run` names the programs `child_process`
may start — a base name (`node`, `git`) or `*`. Denied calls return a named error
(`denied: net api.example.com`), never a hang. Documented honestly: this is a
guardrail; the security boundary is the OS-level process sandbox. Python has one
around the job itself; a JavaScript job does not.

## 4. The compatibility bar

Ordered, and measured:

1. **Our tools.** vite, vitest, svelte-check, `.exe` build — no Node installed.
2. **Named packages** our AI work imports. The list lives in this file and grows
   only when a real project fails on it.
3. **Conformance** is the instrument (a fixture suite per API), not the goal.

### 4.2 Named packages — the first real list (Slice 1, 6 Dec 2026)

These run inside the runtime from the package store, with no `node_modules` of
the toolchain and no Node process:

| Package | Version | Proven by |
|---|---|---|
| `magic-string` | 0.30.21 | F11 — imported from the store, output equals Node's |
| `svelte` (compiler) | 5.60.2 | F13 — 20 fixtures compiled byte-identical to Node, whole dependency tree (19 packages, including the CommonJS `aria-query` / `axobject-query`) loaded from the store |

The list grows from a real failure, never from a wish: a package is added here
only after a fixture proves it end to end (fetch → import → output compared to
Node on the same machine).

## 5. Phases and finish lines

| Phase | Work | Finish line (measured) |
|---|---|---|
| P0 | Aetox harness: cap test workers | one run under ~1 GB; before/after table |
| R1 | Runtime core: V8, ES modules, TS strip, console, timers, fs/path; exposed as a Rust crate and driven over protocol v0 from the first commit | every `.svelte` file in the harness compiles, byte-identical to Node |
| A1 | AI layer: code sandbox (heap cap, time limit, no fs/net), tool runner, MCP | what a job starts is confined at the OS level where a backend exists: on Linux a job's child process in a rebuilt root (bubblewrap, F31), and an `--allow-scripts` lifecycle script there or in a Windows AppContainer (F30). The job's own isolate is enforced by the runtime, not the OS; a job's child process on Windows stays unconfined (v0.3.2, 15 Dec 2026) |
| R2 | Dev server + build in Rust on the esbuild sidecar (runtime for Svelte) | dev app runs; `.exe` builds with Node uninstalled |
| R3 | Test runner: isolates, budget, JSON, permissions | parity holds on the 16 Dec 2026 595-file snapshot `fe-snapshot-b99689` — differing 0 against vitest at 8 workers, and 1,1,0 at 14 where the one differing file each round is vitest's own `STACK_TRACE_ERROR` flake (vitest-red-we-green; green→red 0 every round) — but the parallel sidecar-build pool attempt (16 Dec 2026) missed the finish line: wall ratio 1.01× at 8 and 1.17× at 14 (target ≤ 1.00), tree peak 4,728 vs 4,152 MB at 8 and 6,808 vs 5,557 MB at 14 (target ≤ vitest). See `docs/reports/2026-12-16-test-transform-pool.md` |
| R4 | Daemon, affected-only runs from the import graph, queue | two agents at once inside one 1 GB budget |
| R5 | Package fetch into a content-addressed store | fresh clone → build + test with only our binaries |
| R6 | Wider Node compatibility | an outside Svelte project runs; repo goes public |

Order: **R1, then A1, then the toolchain (R2–R6)** (AI first). The runtime is
the only project in this repository.

DOM tests (R3): 372 of 559 files need a DOM. Both routes are measured —
(a) jsdom inside the runtime, (b) one real headless Edge over CDP.

## 6. Decisions

| # | Decision | Why |
|---|---|---|
| D1 | Build the runtime on V8 in Rust, toolchain in Rust too (ADR 0005, 14 Dec 2026 — superseded the Go toolchain of 6 Dec 2026) | runtime ≠ engine; V8 matches the engine the shipped app already uses |
| D2 | Embeddable from R1; freeze the extension API at 1.0 only after a real embedder has shipped on it | a base nobody can call is a slogan |
| D3 | Name: **Aetox Runtime**, npm `aetox-runtime`, CLI `aetox-rt` | borrows the brand's trust; renaming later is cheaper than starting anonymous |
| D4 | Licence: MIT, the `LICENSE` file (6 Dec 2026 said MIT OR Apache-2.0) | fits V8 (BSD), the `v8` crate and esbuild (MIT) |
| D5 | One repository; the runtime is the only project here | the framework was dropped on 6 Dec 2026, so there is no second codebase to name |
| D6 | QuickJS-ng deferred to P2; own engine research has no date | neither helps "replaces Node"; they cost months |
| D7 | P0 ships immediately, independent of this project | it is the actual RAM pain, and it is one config line |

## 7. Risks

- **Node API surface.** The largest task. Grow it from a list of failing tests.
- **A stable API is a promise.** Keep the extension API small and versioned.
- **The market moved.** Beejs and others already ship sandbox + one-binary
  runtimes. Our differentiation is the scheduler, the toolchain and embedding —
  if that is not true, the project is late and should be re-scoped, not defended.
- **Scope.** Months of work with no revenue. P0 answers the original pain today.

## 8. Open

- The named package list for §4.2 (filled in during A1).
- Serverless as a target (one binary first, serverless only if a user asks).
