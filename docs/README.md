# Documentation

## Using it

- [The commands](COMMANDS.md): what each one does, its limits, and what holds a job back
- [The tool contract](A1-TOOL-CONTRACT.md): the MCP tools, their parameters, answers and error codes
- [The Node surface](COMPAT.md): which `node:` modules load, and their edges
- Release notes: [v0.4.6](releases/v0.4.6.md), [v0.4.5](releases/v0.4.5.md), [v0.4.4](releases/v0.4.4.md), [v0.4.3](releases/v0.4.3.md), [v0.4.2](releases/v0.4.2.md), [v0.4.1](releases/v0.4.1.md), [v0.4.0](releases/v0.4.0.md), which brought Python, Go and Rust, and
  [all of them](releases/)

## How fast it is

- [JavaScript, Python, Rust, Go and video, before and after](reports/2026-12-25-lanes.md), 25 Dec 2026
- [C and C++ with GCC, before and after](reports/2026-12-26-cmake-lane.md), 26 Dec 2026, a prototype
- [Against each project's own tools, many jobs (Thai)](reports/2026-12-26-aetox-rt-vs-tools.md), 26 Dec 2026
- [The first run](reports/2026-12-26-first-run.md): what a single run costs, on the current SvelteKit too, 26 Dec 2026
- [The arena](ARENA.md): the rows it wins against node and bun, and the rows it does not
- [All reports](reports/), each with its date and method

## Working on it

- [Building, checking and releasing](BUILD.md)
- [The specification](SPEC.md): what is built, and what is not
- [Porting](PORTING.md): what goes to Rust and what stays JavaScript

Decisions:

- [0001: the runtime owns the toolchain](adr/0001-runtime-owns-toolchain.md)
- [0002: startup on a native disk](adr/0002-startup-on-a-native-disk.md)
- [0003: DOM tests run in a page](adr/0003-dom-tests-run-in-a-page.md)
- [0004: the RAM gate is the peak of the tree](adr/0004-ram-gate-is-tree-peak-vs-vitest.md)
- [0005: Rust only](adr/0005-rust-only.md)
- [0006: Python, Rust and Go are lanes around their own engines](adr/0006-other-languages-are-lanes.md)
- [0007: a sandbox around Node, go and cargo](adr/0007-a-sandbox-around-the-lanes.md)

## The record

These say what was true on their date and are not kept up: [RUN-01](RUN-01.md) and [RUN-02](RUN-02.md), the first
two runs; [the first gates](HISTORY.md); [notes](notes/); [briefs](specs/); [posts](posts/).
