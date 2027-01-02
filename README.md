<p align="center">
  <a href="https://mikedev115.github.io/aetox-runtime/"><img src="docs/assets/mark.svg" width="96" height="96" alt=""></a>
</p>

<h1 align="center">Aetox Runtime</h1>

<p align="center">
  <b>Less waiting for the code your AI agent runs, and a wall around it when you ask for one.</b><br>
  It runs JavaScript, TypeScript and Python, and makes your own Go and Rust builds finish sooner.<br>
  It works beside Node, go and cargo, not in their place.<br>
  One program, for Windows and Linux.
</p>

<p align="center">
  <a href="https://mikedev115.github.io/aetox-runtime/">Website</a> ·
  <a href="https://mikedev115.github.io/aetox-runtime/th/">ภาษาไทย</a> ·
  <a href="https://mikedev115.github.io/aetox-runtime/numbers/">Every number</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="https://github.com/Mikedev115/aetox-runtime/releases">Releases</a>
</p>

<p align="center">
  <a href="https://www.npmjs.com/package/aetox-runtime"><img alt="npm" src="https://img.shields.io/npm/v/aetox-runtime?style=flat-square&labelColor=0a0a0a&color=4a4a4e"></a>
  <a href="LICENSE"><img alt="license MIT" src="https://img.shields.io/badge/license-MIT-4a4a4e?style=flat-square&labelColor=0a0a0a"></a>
  <img alt="Windows x64 and Linux x64" src="https://img.shields.io/badge/platforms-Windows%20x64%20%C2%B7%20Linux%20x64-4a4a4e?style=flat-square&labelColor=0a0a0a">
</p>

## Install

    npm install -g aetox-runtime
    aetox-rt version

Or take the archive for your system from the [releases](https://github.com/Mikedev115/aetox-runtime/releases),
unpack it and run `aetox-rt` from there. It has the same program and starts sooner, because the command
that npm installs goes through Node. Each archive has a `.sha256` beside it.

There is no macOS build. Python, Go and Rust are the ones on your computer, and Python on Linux also needs
bubblewrap (`bwrap`).

## Use

Put `aetox-rt` in front of the command you know:

    aetox-rt run hello.ts               a JavaScript or TypeScript file, in a fresh V8 isolate
    aetox-rt test .                     the project's vitest files
    aetox-rt check .                    the project's TypeScript or svelte-check, incrementally
    aetox-rt py --allow-fs=. job.py     Python in a sandbox
    aetox-rt go test ./...              your go
    aetox-rt cargo build                your cargo

[All commands](docs/COMMANDS.md): there are also `build`, `dev`, `install`, `compile` and `replay`.

## Give it to an agent

`aetox-rt mcp` is an MCP server with `run_js`, `run_tests`, `run_build`, `run_python` and `run_node`. In
Claude Code:

    claude mcp add --scope user aetox-rt -- aetox-rt mcp --allow-fs=.

On Windows, when you installed with npm, put `cmd /c` before the second `aetox-rt`. `--allow-fs=.` is the
folder that the session was opened in. A session keeps packages loaded between calls and still runs
what is on disk now. [The contract](docs/A1-TOOL-CONTRACT.md) has every parameter and answer.

What the runtime cannot do goes to your own Node by itself, in a sandbox with the same grants, and every failure says
whether it is the program's or the runtime's: an agent does not mend code for what its runtime lacks.

To let an agent work alone, put `run_node`, `go` and `cargo` behind the same wall:

    claude mcp add --scope user aetox-rt -- aetox-rt mcp --allow-fs=. --sandbox
    aetox-rt go --sandbox test ./...        or AETOX_SANDBOX=1 for every line

## The numbers

| the same work | before | aetox-rt |
|---|---:|---:|
| Python, a job with numpy, in a session | 283 ms | **5.7 ms** |
| the same on Linux, Ubuntu's Python | 56.2 ms | **2.7 ms** |
| Type check after an edit, a big Svelte app | 50.5 s | **5.9 s** |
| Rust, a new checkout, 4 dependencies built before | 8.9 s | **2.8 s** |
| 165 test files, Next.js | 30.9 s | **25.1 s** |
| Go, edit and one test, a package of 210,000 lines | 7.9 s | **6.5 s** |
| *slower:* Go, edit and one test, a small package | **0.75 s** | 0.87 s |

"Before" is `python`, `svelte-check`, `cargo`, vitest or `go` alone. The Python session keeps the next process
ready; one job at a time from a terminal takes 248 ms. Measured with v0.4.0 on 25 Dec 2026, Windows 11, 16 logical
cores, about 30% of them busy with other programs: read the ratios, not the seconds. Linux is WSL 2 on the same computer.
[Every result](https://mikedev115.github.io/aetox-runtime/numbers/), and
[how to run them again](docs/reports/2026-12-25-lanes.md).
[Against the tools of a big Svelte app (Thai)](docs/reports/2026-12-26-aetox-rt-vs-tools.md) has v0.4.3 on a
354-file type check (147.9 → 17.8 s) and four test files (47.4 → 22.3 s), beside the rows that got slower.

Against other runtimes, on v0.3.5 (24 Dec 2026): a one-line script starts in 22.4 ms, bun 1.4.5 in 25.3; a
session that has not run anything holds 5.6 MB, a node MCP server 55.3. [The arena](docs/ARENA.md) has the rows
it wins and the rows it does not.

## What holds code back

| command | files and network | who enforces it |
|---|---|---|
| `py`, `run_python` | no network, only the folders you allow | Windows AppContainer, or bubblewrap on Linux; without it the job is refused |
| `run`, `run_js` | only what you allow by name | the runtime: a guardrail, not a wall |
| `run_node`, `go`, `cargo` with `--sandbox` | the project and what you allow, no network | Windows AppContainer, or bubblewrap on Linux; without it nothing is run |
| `run_node`, `go`, `cargo` without it | everything your account can reach | nothing |

**Do not run code you do not trust with anything but `py` and `--sandbox`**, and remember that a project they may write to is a
project you run later: [what the sandbox does not do](docs/adr/0007-a-sandbox-around-the-lanes.md#what-it-does-not-do). The scripts of npm packages do not run at all
unless `--allow-scripts` names the package. [The details](docs/COMMANDS.md#what-holds-a-job-back).

It works beside Svelte and SvelteKit, not in their place: `check` starts the project's own `svelte-check`, and `test`
runs the vitest files the project already has.

It does not replace Node. On 10 Dec 2026 (v0.2.0) it passed 45% of Node's own test suite (bun: 76%); the
suite has not been run again. Since v0.4.4 the main `node:` modules are Node's own files; of the 792 tests for
them, 441 pass, from 158. What is missing fails with an error that names it: [the Node surface](docs/COMPAT.md).

## Build it

[docs/BUILD.md](docs/BUILD.md) has the build for Windows and Linux, the gates, and how a release is made.

## Licence

MIT, see [LICENSE](LICENSE). The terms of the libraries in the binaries (V8 under BSD 3-Clause, rusty_v8, esbuild)
are in [NOTICE](NOTICE).

Aetox Runtime is a project of its own. The Aetox harness, its first user, is not open source, and nothing here
changes that.
