<img src="https://mikedev115.github.io/aetox-runtime/mark.svg" width="72" height="72" alt="">

# Aetox Runtime

Runs what an AI agent runs, with less waiting: JavaScript, TypeScript, Python, Go and Rust.

    npm install -g aetox-runtime
    aetox-rt version

Windows x64 and Linux x64 (glibc). There is no macOS build.

## Use

    aetox-rt run hello.ts              one job in a fresh V8 isolate
    aetox-rt test .                    the project's vitest files
    aetox-rt check .                   the project's TypeScript or svelte-check, incrementally
    aetox-rt py -c "print(6*7)"        Python in a sandbox: no network, no files but --allow-fs
    aetox-rt go test ./...             your go, with less CPU
    aetox-rt cargo build               your cargo; dependencies are shared between projects

Python, Go and Rust are the ones on your machine. Python on Linux also needs bubblewrap (`bwrap`).

## With an agent

`aetox-rt mcp` is an MCP server with `run_js`, `run_tests`, `run_build`, `run_python` and `run_node`.
In Claude Code:

    claude mcp add --scope user aetox-rt -- aetox-rt mcp --allow-fs=.

On Windows, where `aetox-rt` is a `.cmd` file, put `cmd /c` before the second `aetox-rt`.

`run_js` has no sandbox of the operating system, and `run_node` has the permissions of your account: do
not run code you do not trust.

## More

`aetox-rt` from npm is a small Node script that starts the binary, so each command starts later by
what Node needs to start. The archives of the
[releases](https://github.com/Mikedev115/aetox-runtime/releases) have the binary alone.

[Source, documentation and measurements](https://github.com/Mikedev115/aetox-runtime) · MIT
