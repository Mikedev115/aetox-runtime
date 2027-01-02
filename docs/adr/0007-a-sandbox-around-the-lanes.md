# ADR 0007 — A sandbox around Node, go and cargo, and Node for what this runtime lacks

- Status: accepted. Built for Windows and Linux; the gate is `verify/sandbox-lanes.mjs`
- Date: 2027-01-01
- Deciders: mike (that an agent may work alone behind a wall of the system, and must never
  be sent to mend a program for what its runtime lacks); main assistant (the shape)
- Extends: [ADR 0006](0006-other-languages-are-lanes.md), whose Python lane had the only sandbox

## Context

Two things went wrong for agents.

1. **A limit of the runtime read like a bug.** Some limits had a code of their own
   (`unimplemented:node:wasi`). Others were `code: "error"`, as a thrown exception of the program is:
   `inspector.Session.connect()`, `dns.resolveTlsa`, `process.binding`. Worst was a package that catches
   the refusal of its native addon and throws words of its own. An agent then edits a program
   that has nothing wrong with it.
2. **`run_node`, `go` and `cargo` had all the rights of the account**, and `run_node` was the
   way out that every such error named.

## Decision

1. **Every failure says whose it is**, in `kind`: `code`, `runtime`, `unsure`, `grant`, `package`, `limit`.
   `unsure` is a program that threw after the runtime had refused or lacked something, which
   `runtime_limits` names, also when the program caught it.
2. **What is the runtime's goes to the system's Node by itself**, in the sandbox of the operating system
   and with the grants of the call. Never outside it: a grant that is refused here must not be
   had by failing in the right way.
3. **Not twice.** A job that wrote a file, connected or started a program before it failed is not run again.
   The answer says why, and that `run_node` would do it from the start.
4. **`v8.nope is not a function` may be either.** Node is asked. If it fails too, the program is told so.
5. **The same sandbox for `go` and `cargo`**, for all they start: tests, build scripts, macros, programs. It is
   asked for (`--sandbox`, any `--allow-*`, or `AETOX_SANDBOX=1`), because a build that talks to a
   database on another host, or takes its compiler from a folder of the person's, would stop working.
   Where it was asked for and cannot be made, nothing runs.
6. **What the sandbox keeps is kept apart.** A build cache shared with the person's own would carry what a
   sandboxed program wrote into their next build. Modules and crates are brought in
   outside, by `go mod download` and `cargo fetch`, which run none of them and check each against the lock file.

## How

- **Windows:** an AppContainer and a job object for each program. A folder is opened by naming a capability on it that
  only these containers hold. The entry **stays** when the program has ended. Putting it on and taking it off
  rewrites every file below: 3.2 s each time for 30,000 files, and two programs in one project would take
  it from under each other. It opens the folder to nobody else. `aetox-rt sandbox forget DIR` removes it. It is on the project,
  and to read on the `bin` and `lib` of a Rust that rustup installed, which are some 150 files. No other folder of a tool is touched.
- **Linux:** the bubblewrap of the Python lane, with its seccomp filter. `.git` is read-only in it.
- **Node on Windows** needs a small file loaded first (`rust/src/node/sandbox.cjs`). Node looks for the
  real path of a module from the disk down and ends when it may not look at `C:\`. And it makes named
  pipes for `child_process`, trying name after name when Windows refuses; a container is refused every
  one, so it never returned. Such a call now fails at once and by name.
- Node's installer closes its folder to containers, and only an administrator can open it. So
  `node.exe` is copied once into the cache of the sandbox.

## What it does not do

- **`run_js` itself is still a guardrail.** The isolate has no OS sandbox around it.
- **A project is open as a whole.** A sandboxed program can change the sources, and what is run later outside
  the sandbox runs with the account's rights. On Windows that includes `.git`, where a hook can be left: Windows
  ignores an entry that refuses a capability, and an integrity label did not hold either. Both were tried.
- **The network is all or nothing.** Neither system's sandbox knows host names. A call whose grant names a host
  is not run again on Node, and `go --allow-net=api.test` is refused.
- On Windows a Node in the sandbox cannot give a child a pipe, so `vite`, `vitest` and `exec()` do not run there.
- `go` and `cargo` are not faster in it: none of what ADR 0006 does for them is used. The first build of each project
  compiles the standard library again.
- cargo's registries other than crates.io, set in the person's own `config.toml`, are not known to it.
- macOS has no such sandbox here.
