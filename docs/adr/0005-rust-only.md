# ADR 0005 — Our code is Rust, full stop

- Status: accepted
- Date: 2026-12-14
- Deciders: mike (the move itself, and both shape decisions below); main assistant
  (the staged order and the gate rule)
- Supersedes: ADR 0001's decision 1 ("the machinery is ours, in Go and Rust") and
  its consequence of putting the bundler's plugins in Go.
- Specification: `docs/specs/2026-12-14-rust-only.md`

## Context

The tree already moved one verb: `aetox-rt` (Rust) is both the front door and the
host, `run` is its own, and every other subcommand is forwarded to a Go binary
beside it (`rust/src/main.rs:97-112`, `forward_tools` at `:445`). What is left in
Go is the toolchain: 22,231 lines over 93 files under `cmd/` and `internal/`
(`internal/bundle` 4,239, `internal/pkg` 3,898, `internal/mcpserver` 2,022,
`internal/browser` 1,712, `internal/tests` 876, `internal/mcpsupervisor` 858,
`internal/runner` 681, `internal/rtd` 546, `internal/sandbox` 279,
`internal/dev` 236, `internal/protocol` 159, plus the rest, and `cmd/aetox-rt`
3,197 / `cmd/aetox-nodesuite` 1,001).

Two facts made this the expensive direction, and both are paid knowingly:

1. **esbuild is a Go library.** It is the reason ADR 0001 chose Go for the
   toolchain. Removing our Go does not remove esbuild: it becomes a sidecar
   binary, and the three plugin hooks the bundler uses today
   (`internal/bundle/bundle.go:143-153`, `config.go:79-125`, `css.go:17-23`)
   have to cross that process boundary.
2. **The V8 build stays.** One toolchain instead of two, but the `v8` crate's
   Windows build requirements (`docs/RUN-01.md:14-16`) do not change.

## Decision

1. **Every line we write is Rust.** `cmd/` and `internal/` are deleted when their
   verbs have moved; `go.mod` goes with them.
2. **esbuild stays as a sidecar binary**, pinned by version, driven from Rust.
   It is third-party and is not counted as Go we own. The alternative — a Rust
   bundler engine — was rejected because the build path's parity with vite is
   not established: the comparator exists (`verify/vite-dist.ps1`, sha256 per
   file) and the last recorded result is a difference, not a match
   (`docs/notes/2026-12-12-what-does-not-pass.md:30`). An engine swap would
   rebuild that evidence on a new engine instead of preserving it.
3. **Two binaries, both Rust.** The front door `aetox-rt` and the host stay
   separate processes: crash isolation, the sandbox target and the parallel-file
   runner depend on it (`docs/SPEC.md:36-42`). Protocol v0 (`docs/RUN-01.md:49`)
   keeps its shape.
4. **The move is absorbed verb by verb behind the existing front door.** The
   gate calls `bin/aetox-rt`, which already routes each verb, so a verb that
   turns native changes no command, no F-line and no test invocation. Nothing is
   deleted until its replacement passes the same lines.
5. **What stays JavaScript stays.** The Node/web prelude (22,620 lines under
   `rust/src/js/`) and the three third-party JavaScript pieces (`svelte`'s
   compiler, the TypeScript compiler API) are the product's semantics, not
   toolchain. "Rust only" is about the code we own.

## Consequences

- The gate loses its Go half when the last verb moves: `verify/check.sh:74-87`
  builds two toolchains today and `F1` asserts both (`:124`). Until then, both
  must keep building.
- The bundler's plugin hooks are the one place where a port is a redesign, not a
  translation. It sits in the last ticket on purpose, so it cannot block the
  other verbs.
- `aetox-rt-tools` disappears from packaging, the release archives and the
  documents that name it (`README.md:226-229`).
- `docs/PORTING.md`'s rule "the toolchain … stays Go" is dead; its replacement
  says Rust for an algorithm or syscall, JavaScript for an object protocol.
