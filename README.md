# Aetox Runtime

An agent-first JavaScript / TypeScript runtime and toolchain.
Built for the thing that runs code fifty times an hour: an AI agent.

**Status: design only. Nothing is built yet.**
CLI `aetox-rt` · npm `aetox-runtime`

> Aetox Runtime is a separate, open-source project.
> The Aetox harness is not open source, and nothing in this repository changes that.

## Why

Node, Deno and Bun were designed for a person at a terminal. The process that runs
tests and builds today is an agent, and it needs different things: output a machine
can parse, a hard ceiling on RAM and CPU, a sandbox it cannot escape, the same result
every run, and a short failure report that does not waste tokens.

The runtime market is no longer empty — Beejs already ships V8-in-Rust with a
capability sandbox, a test runner and MCP tools. What nobody ships is the part this
project is for:

| What an agent needs | Node | Deno | Bun | Beejs | Aetox Runtime |
|---|---|---|---|---|---|
| Machine-readable output by default | — | — | — | partial | **yes** |
| Hard per-job RAM/CPU budget across many jobs | — | — | — | — | **yes** |
| Many isolates under one scheduler, one machine | — | — | — | — | **yes** |
| Deterministic runs (clock, seed, order) | — | — | — | yes | **yes** |
| "Test only what this diff touched" from the import graph | — | — | — | — | **yes** |
| Embeddable as a Rust crate / Go package | — | partial | — | — | **yes** |
| Toolchain in the same binary (dev server, bundle, Svelte) | — | partial | partial | — | **yes** |

## Shape

    ┌──────────── toolchain (Go) ─────────────┐
    │ daemon · job queue · RAM/CPU budget     │
    │ dev server · bundler (esbuild)          │
    │ test runner · package fetch             │
    └───────────────┬─────────────────────────┘
                    │ stdio JSON (versioned protocol)
    ┌───────────────▼─────────────────────────┐
    │ runtime (Rust)                          │
    │  V8 — isolates inside worker processes  │
    │  ES modules · TS strip · source maps    │
    │  permissions (fs / net / env per job)   │
    │  Node API layer — only what we need     │
    │  web APIs: fetch, URL, timers, streams  │
    └─────────────────────────────────────────┘

Two rules the architecture follows:

- **A process hosts many isolates, never one process per test file.** The RAM win
  comes from shared code and no per-file process, not from replacing processes.
- **The hard cap lives at the process, the soft cap at the isolate.** A V8 fatal
  error or native OOM kills its whole process, so the boundary that protects other
  agents' jobs is the process (Windows Job Object / Linux cgroup), not the isolate.
  Permissions are a guardrail with good error messages — the security boundary is
  the OS.

## The bar we hold ourselves to

"Replaces Node for our work" means, in order:

1. Every tool the Aetox harness uses runs on it — vite, vitest, svelte-check, the
   `.exe` build — with no Node installed.
2. The npm packages our AI work actually imports run on it (a named list in
   `docs/SPEC.md`, grown from real failures — never "all of Node").
3. Same input, same output: a run that fails once fails every time.

## Roadmap

| Phase | What | Finish line |
|---|---|---|
| P0 | Cap test workers in the Aetox harness (`maxWorkers`) | one run under ~1 GB. Ships today, outside this repo |
| R1 | Runtime core: V8, ES modules, TS strip, console, timers, fs/path | compiles every `.svelte` file in the Aetox harness with the real Svelte compiler, output byte-identical to Node |
| A1 | AI layer: code sandbox, tool runner, MCP | a model-written script runs inside its cap and provably cannot leave it |
| R2 | Go dev server + build (esbuild + runtime for Svelte) | the dev app runs and the `.exe` builds with no Node installed |
| R3 | Test runner: isolates, budget, JSON, permissions | all 559 test files pass; RAM and time measured against vitest |
| R4 | Daemon, affected-only runs, queue for many agents | two agents test at once inside one 1 GB budget |
| R5 | Package fetch (lockfile → content-addressed store) | fresh clone → build and test with only our binaries |
| R6 | Wider Node compatibility | an outside Svelte project works; repository goes public |

AI first: R1 → A1 → F1 → F2 → A2. The toolchain road (R2–R5) runs alongside.

## Not goals

- A drop-in replacement for every npm package. We grow compatibility from failures.
- Our own JavaScript engine. Research note only — it never blocks this roadmap.
- A second engine in v1. QuickJS-ng is a P2 option for small-RAM machines.
- Being tied to Svelte or to Aetox. Both are a plugin and a user, not a dependency.

## Licence

MIT OR Apache-2.0, at your option.
