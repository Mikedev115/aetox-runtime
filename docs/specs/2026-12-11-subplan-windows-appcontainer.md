# Sub-plan — confine install lifecycle scripts on Windows (AppContainer)

2026-12-11 · parent `docs/specs/2026-12-10-overnight-brief.md` §7.2 (X4, K12) · the one boundary this repository may claim on Windows is a lifecycle script's, not a job's (`docs/ARENA.md:51-70`) · every `path:line` was read back in this uncommitted tree; where the parent brief's number has moved, the tree's is used.

## What exists today

- `internal/sandbox/sandbox.go:94-101` — `Available()` answers `None` off Linux with "a grant is a guardrail, not a boundary (docs/ARENA.md §4, \"for a job\")".
- `internal/sandbox/wrap.go:14-36` `Options{Write, Read, Net, Dir, Env}`; `:57` `Wrap(argv, opts) ([]string, bool, error)`; `:61-63` returns the argv unchanged off Linux.
- `internal/pkg/scripts.go:383` `confineScript` is `Wrap`'s only caller (`sandbox.` appears in one Go file), called once at `:314` with the shell line, the project root, the script's tmp dir and the env; `:321` runs what it returns — `exec.Command(argv[0], argv[1:]...)` — with a process group (`:331`) and a deadline kill (`:338-339`).
- `:424-439` `scriptBackend` answers once per process: `AETOX_SANDBOX_SCRIPTS=0` is `None` with that reason (`:426-429`), unshare is downgraded to `None` (`:432-435`).
- `:446-459` `sayUnconfined` prints, once: `aetox-rt install: lifecycle scripts run unconfined: <reason>` (`:452`).
- The deadline kill on Windows is `taskkill /T /F /PID <direct child>` (`internal/pkg/proc_windows.go:36-40`) — it walks parent links, so one intermediate process is still reached.
- `docs/notes/2026-12-11-S3-appcontainer.md` §2-§3: unelevated on this machine, `CreateAppContainerProfile` → `hr=0x00000000`, SID `S-1-15-2-…`, a child at `S-1-16-4096` (Low) refused `dir C:\Users\phrms` and `type D:\Aetox\aetox-runtime\Cargo.toml` with `Access is denied.` (`:172-176`); verdict `reachable-unelevated` (`:192`); §5 — nothing in the tree calls it.
- No Windows gate exists: `verify/` holds `sandbox.sh` only, so the K12 row's `verify/sandbox.ps1` has to be created here.
- `go.mod:8` pins `golang.org/x/sys v0.0.0-20220715151400-c0bba94af5f8`; whether that version carries `CreateAppContainerProfile`, `DeriveAppContainerSidFromAppContainerName` and `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` is a check, not an assumption.

## The decision

1. **Scripts only.** A job stays a guardrail (`docs/ARENA.md:51-54`, owner's call). Nothing here touches `run`'s path, so the sentence at `sandbox.go:100` stays true for a job and keeps its "for a job" qualifier.
2. **`Wrap` keeps its `(argv, wrapped, err)` shape.** A security-capabilities attribute list has no argv spelling, so on Windows `Wrap` returns a **self-exec shim**: `[<tools.exe>, "sandbox-exec", <json spec>]`. The shim creates or opens the profile, maps the ACEs, `CreateProcess`es the real shell inside the container with inherited std handles, waits, and exits with the child's code. Why not change the signature: `scripts.go:321` is the only consumer and already takes a plain argv, and the shim leaves the timeout exactly one direct child to kill (`proc_windows.go:36-40` reaches the rest).
3. **The denial is the container's default; ACEs exist only for grants.** A `Write` root gets one MODIFY ACE (read, write, execute, delete) — a write-only ACE fails a postinstall that writes a binary and then runs it. A `Read` root gets read+execute. Nothing else gets an ACE and the Package SID sees nothing else: that is the denial the spike observed on `C:\Users\phrms`, with no ACE added. No traverse ACEs are needed — the container's token keeps `SeChangeNotifyPrivilege` enabled (§2(c) `:149`).
4. **`Net=true` is refused, not faked.** An AppContainer reaches the network only through the `internetClient` capability, which widens the container past the grant model and was not tested (§4). With `AETOX_SANDBOX_NET=1` the run prints, once, exactly:

   `aetox-rt install: AETOX_SANDBOX_NET=1 is not honoured on windows: an AppContainer needs the internetClient capability to reach the network, which this runtime does not grant; the script runs without network`

   and then runs the script with `Net: false`. A network that silently is not there becomes a package fetch failing later under a worse sentence.
5. **Profile name:** `Aetox.Runtime.Scripts.<pid>` — stable for the life of the process (create-or-open, so a repeat run in one process is idempotent), unique across concurrent installs. The doc's rules: ≤64 characters, `[-_. A-Za-z0-9]+` (§1 `:22`).

## Steps

### 1. Profile and SID lifecycle

New `internal/sandbox/appcontainer_windows.go` behind `//go:build windows`: `CreateAppContainerProfile` treating "already exists" as the open path, `DeriveAppContainerSidFromAppContainerName` for the SID (`FreeSid` afterwards), `DeleteAppContainerProfile` in a `defer`. The first command is `go doc golang.org/x/sys/windows.CreateAppContainerProfile`; a missing symbol raises the dependency, no cgo.

**Pass:** `go test ./internal/sandbox -run TestAppContainerLifecycle -count=1` twice in a row; the log says `created` on run 1 and `existing` on run 2, and `deleted` plus "folder remains = False" on both.

### 2. ACL mapping and cleanup

`windows.SetNamedSecurityInfo` per grant: MODIFY for `Options.Write`, read+execute for `Options.Read`, nothing for the rest. Each path's original DACL is recorded and restored in the same `defer` that deletes the profile. The script's tmp dir (`scripts.go:314`) is granted explicitly rather than relying on the profile's `TEMP`/`TMP` reroute (§1 `:21`), because `scripts.go:323` hands the script the caller's own env.

**Pass:** a probe writes inside the granted root (succeeds) and outside it (`Access is denied.`); `icacls <root>` before and after the run is identical — the ACE went in and came out.

### 3. Launch, and the shape `Wrap` returns

`InitializeProcThreadAttributeList` + `UpdateProcThreadAttribute(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, {CapabilityCount: 0})`, `EXTENDED_STARTUPINFO_PRESENT`, and `lpApplicationName` set to the full path — the spike's matrix (§2(b) `:97-111`) is the evidence that a null application name fails 3 and a null cwd fails 123. The `sandbox-exec` subcommand is hidden from `--help` and documented at the top of the file.

**Pass:** `Wrap` returns three elements with `wrapped == true`; a probe whose child exits 7 makes the shim exit 7; the child's three-line output arrives byte-identical to the unconfined run in the same test.

### 4. A real postinstall, both kinds

Two fixture packages under `verify/fixtures/sandbox/ac/`: one whose `postinstall` unpacks a prebuilt binary and executes it, one whose `postinstall` calls `cmd.exe /c echo`. They are ordinary `package.json` files run by `RunScripts` (`scripts.go:131`) — no special case anywhere.

**Pass:** the run's log names each package with its exit code and first failing line, and says which broke and why. A broken fixture is a recorded result, never a skip.

## Pass for the whole plan

The S2 proof, on Windows: a fixture postinstall reading `%USERPROFILE%\.aetox-outside-secret` is denied by the OS, and the same script under `AETOX_SANDBOX_SCRIPTS=0` prints the secret. `verify/sandbox.ps1` is created as the Windows twin of `verify/sandbox.sh` — one `PASS`/`FAIL` line per case carrying the command's own output, exit 2 when the machine has no backend — holding those two cases plus a check that the ACEs and the profile are gone. The `sayUnconfined` line (`scripts.go:452`) is absent on a confined run and present, once, with `AETOX_SANDBOX_SCRIPTS=0`.

## Risks

| risk | why it bites | what makes it visible |
|---|---|---|
| toolchains need broad disk access | `C:\Program Files`, `%LOCALAPPDATA%`, the npm cache sit outside every grant; nothing under them runs | step 4 reports the packages that break; the fix is a grant decided by measurement, never a looser ACE |
| ACE cleanup | a crash between step 2 and its `defer` leaves ACEs on the user's tree | `icacls` before/after in the pass line; a leftover profile is re-opened and re-deleted next run |
| profile reuse | two concurrent installs on one name share a DACL and one deletes the other's | the `<pid>` suffix; the concurrency case itself is `ยังไม่วัด` and is not claimed |
| the pinned `x/sys` may lack the calls | the whole design rests on three symbols | step 1 runs before any code; the failure is one command's output |
| the shim's I/O | inherited std handles are the only channel a container can use here | byte-identical output in step 3, not a sampled line |

## What this does not cover

- A job: `run`, `test`, `build` and the Rust host's `run`-grant children stay a guardrail (`docs/ARENA.md:51-54`); the child-process half is `2026-12-11-subplan-bwrap-bridge.md`.
- The network inside the container, LPAC (`PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`) and any capability grant (spike §4).
- The elevated design — sandbox user and firewall, `aetox-rt sandbox setup` — which the owner deferred.
- macOS, and the egress proxy of the parent brief's X2.
- Cost: the shim and the per-script profile are timed in step 4; `ยังไม่วัด` here.
