# Sub-plan — confine a job's child processes on Linux (bubblewrap bridge)

2026-12-11 · parent brief §7.2 (X3, K12) · today a job's `run` grant is a guardrail and its children inherit the machine · `path:line` read back in this uncommitted tree.

## What exists today

- `rust/src/native.rs:6187-6188` — `child_command` builds `std::process::Command::new(exe)`; `:6246` uses it, `:6250` spawns.
- `:6240` and `:6392` — the `run` grant is checked once, at spawn (`j.allow_run(&exe)`), against the program's base name (`rust/src/host.rs:1026-1044`); the async and sync paths each have their own check.
- `rust/src/host.rs:569` `pub allow_run: Vec<String>`, `:765` `allow_run: spec.allow.run.clone()` — the grant is carried by the job, so it is per job.
- `internal/runner/runner.go:41` `AllowRun []string` → `:250` `Run: nonNil(r.opts.AllowRun)` — the front door's per-job list.
- `internal/sandbox` is reached from one file, `internal/pkg/scripts.go:383`; nothing on the job's path imports it (`docs/ARENA.md:55-56` says the same).
- `verify/sandbox.sh` drives bwrap directly (`:60-70`) in six cases S1-a…S1-f plus one finding S1-a2 (`:16-24`); no case runs a job.
- The numbers the repository quotes are bwrap 0.11.1 (`docs/ARENA.md:57`, `.aetox-rt/compete/S1/sandbox-run.txt:4`).

## The decision

Three ways to get a job's child into a boundary, weighed:

| option | what it buys | what it costs |
|---|---|---|
| (a) wrap the host at spawn; children inherit | one boundary, no per-spawn cost | the boundary becomes per process. The host's own startup — binary, DLLs, prelude, module graph — must also fit inside it, so the bound set becomes "what the runtime needs ∪ what the job was granted", which is not the job's grant. And the warm-pool daemon (K13) reuses one host across jobs whose grants differ, where that union becomes every job's. `spec.Allow.Run` is per job (`host.rs:765`), so this changes the grant model: the owner's decision, not the implementer's |
| (b) the host builds the bwrap argv itself, in Rust | no extra process; the job's own grants honoured per spawn | a second implementation of `wrap.go`, which must not drift |
| (c) a Go helper `aetox-sandbox` the host execs with a JSON spec | one implementation | one extra process per spawn (helper → bwrap → child), and the spec becomes an interface to keep |

**Recommendation: (b)**, with a shared conformance case list as the guard — one JSON file of cases, run through the Go builder (`internal/sandbox`) and the Rust builder and compared case by case. (c) is what (b) costs when it goes wrong; the list is the cheaper insurance.

What a child gets, decided: the job's own `fs` and `net` grants, its `cwd` as the sandbox's working directory (`native.rs:6175-6181`), and its own env (`ChildOpts.env`) — nothing wider. A child of a job is not more privileged than the job.

## Steps

### 0. Record the kernel before any number is repeated

`uname -a`, and `grep -qi microsoft /proc/version` to say whether this is WSL2. The bwrap 0.11.1 figures in the repo come from this machine's Linux environment (`mikedev`, `/etc/subuid`); a Microsoft kernel's user-namespace behaviour is not the same contract.

**Pass:** both lines in the lane's log before the first bwrap command, and every later number labelled with the kernel line it was measured on. If it is WSL2, `bwrap --version` and the S1 probe are re-run and recorded before anything is claimed.

### 1. The builder, in Rust

New `rust/src/sandbox.rs` producing the same line as `internal/sandbox/wrap.go` (`:82` onward): `--die-with-parent --unshare-pid --new-session`, `--unshare-net` unless `Net`, `--tmpfs /`, a read-only bind of each system dir that exists, `Read` then `Write`, `--dev /dev --proc /proc`, `--chdir`, `--clearenv`/`--setenv`, then `--`.

**Pass:** a golden-parity test. `verify/fixtures/sandbox/argv-cases.json` holds cases (grants, cwd, env); a Go test in `internal/sandbox` and a Rust test each emit argv for every case, and the two outputs are identical byte for byte.

### 2. The spawn path uses it

`child_command` returns the wrapped line. When the backend is `none` the argv is left alone and one line says why, in the shape `scripts.go:452` already uses.

**Pass:** a Rust unit test for the argv, and a job run with `--allow-run=*` whose child reads a file inside its granted root (succeeds) and the same file outside it (`ENOENT`).

### 3. Detection, once per process

Mirror `sandbox.go:104-121`: `bwrap --version` plus the real probe line run, with `unshare` downgraded to `none` for the reason at `:432-435`.

**Pass:** on a machine without bwrap nothing is wrapped and one line names what was missing; the log shows the wrapped and the unwrapped face of the same job.

### 4. The gate

`verify/sandbox.sh` gains S2-a (a job's child reads outside its granted root → `ENOENT`), S2-b (the control: the same child with `AETOX_SANDBOX_CHILDREN=0` prints the file and the unconfined sentence appears once) and S2-c (the conformance list through both builders). `AETOX_SANDBOX_CHILDREN=0` is a new switch, the child-process twin of `AETOX_SANDBOX_SCRIPTS=0`.

**Pass:** `bash verify/sandbox.sh` prints `PASS` for S1-a…S1-f and S2-a…S2-c, exit 0; a `FAIL` line carries the command's own output, as the file already does.

## Pass for the whole plan

`bash verify/sandbox.sh` — the six existing cases still pass, and the new case shows a job's child process refused with `ENOENT` for a path outside its granted root, with the unconfined control beside it in the same log. `cargo test` green.

## Risks

| risk | why | what makes it visible |
|---|---|---|
| drift between the two builders | it is (b)'s whole cost | S2-c fails on the case that diverged; the fix is the code, never re-baselining the case list |
| per-spawn cost | one `bwrap` exec per child | `ยังไม่วัด` — no number in this brief; measured on the `run` path in a quiet window, not by cold start |
| a job relying on its children reading elsewhere | a test runner spawning a binary from `~/.nvm`, or a tool under `/home`, stops working | the case list carries the common ones (`node_modules/.bin/*`, `/usr/bin/env`); a failure here is a grant the user adds, not a wall removed |
| `--allow-run=*` with no fs grant | every child that touches anything outside the system dirs now fails | intended; printed once as a behaviour change in the lane report |
| the namespace itself | this machine's kernel is not the one the quoted numbers came from | step 0 |

## What this does not cover

- The host process (option (a)) — the grant-model question belongs to the owner.
- Windows, where a job's children have the same gap; the AppContainer work is `2026-12-11-subplan-windows-appcontainer.md`, and it is script-only.
- The egress proxy (gateway by host, not by namespace), and the audit lines `run` already writes.
- Narrowing a child below the job's grants — e.g. a `--allow-run` name that may spawn but not read.
- macOS.
