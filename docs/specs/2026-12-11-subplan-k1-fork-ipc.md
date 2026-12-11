# Sub-plan — `child_process.fork` with a real IPC channel

2026-12-11 · parent brief §6.2 (N5, K1) · `fork` is the suite's 52-test cluster (`docs/reports/2026-12-10-node-suite.md:638`) and is not a name to fill in: it needs a channel that does not exist · `path:line` read back in this uncommitted tree.

## What exists today

- `rust/src/js/node/child_process.js:339-341` — `fork()` throws `unsupportedError('node:child_process#fork', 'unimplemented:node:child_process#fork')`; the module's own sentence at `:7-8` says what is missing: an IPC channel and a second runtime process.
- `spawn` and `exec` are real and go to the native layer: `:158` `spawn`, `:188` `N.spawnProcess(command, argsJson, optsJson)`, `:200` the sync twin.
- `rust/src/native.rs:6228-6269` `cb_spawn`: `run` grant at `:6240`, `ChildOpts{cwd, env}` at `:6175-6181`, three piped handles at `:6247-6249`, `cmd.spawn()` at `:6250`; `kill_children` at `:6163-6173` ends a child at job end.
- No channel exists anywhere: a search of `rust/src/js` for `NODE_CHANNEL_FD` and `process.send` returns no hit.
- `process.execPath` is the image the job runs, read per access (`rust/src/js/node/process-extra.js:222-231`) — that is what a forked child has to be started as.
- The cluster: 52 tests in 11 modules, `test-child-process-fork-abort-signal.js` among the samples (`node-suite.md:638`), and the report's queue puts it second (`:658-659`).

## The decision

1. **A real duplex channel, handed to the child at start.** Linux: a socket/fifo pair the child inherits, `NODE_CHANNEL_FD` naming it. Windows: a named pipe the parent creates and the child opens by name. The exact shape each platform's tests can observe — including what they read out of `NODE_CHANNEL_FD` — is step 1's research, read from Node's own `lib/child_process.js` and `lib/internal/child_process.js` in `.aetox-rt/node-src`, not written from memory.
2. **The channel reaches the spawn through `ChildOpts`.** `std::process::Command` cannot pass an arbitrary fd on Windows, so the channel is described as a **path the parent creates** and the child opens, added to `ChildOpts` (`native.rs:6175-6181`) as `ipc: Option<String>`. On Linux a real inherited fd may be the answer instead — step 1 decides by what the tests observe, since `NODE_CHANNEL_FD`'s value is part of the child's observable state.
3. **JSON by default; `serialization: 'advanced'` refused by name if it is not in this round.** Silently downgrading an `advanced` child to JSON is the one failure shape this plan must not produce: it answers a wrong question correctly.
4. **`child.send(msg, handle)` is out of scope and says so in a named error**, taken from Node's source rather than invented here.

## Steps

### 1. Channel and handshake

Research note `docs/notes/2026-12-11-K1-fork.md` first: `fork`'s argument handling, `setupChannel`, the message framing, and each platform's `NODE_CHANNEL_FD`. Then: the parent creates the channel before spawn, the child opens it at start, `connected` flips true, and `process.send` exists only when there is a channel.

**Pass:** `fork('child.js')` returns a `ChildProcess` whose `connected` is `true`, and the child's first `process.send('ready')` reaches the parent's `message` handler.

### 2. Messages, both ways

`process.send(message[, sendHandle[, options]][, callback])` and `on('message', …)` on both ends; JSON serialization with Node's own field-dropping rules; ordering preserved; the callback fires on write.

**Pass:** 100 messages sent in a loop arrive in order; a nested object and a 1 MB string round-trip identically in both directions; `child.send(msg, cb)` calls `cb(null)`.

### 3. `disconnect` and `connected`

`child.disconnect()`, the child's `process.disconnect()`, a `disconnect` event on each end, `connected === false` afterwards, and a named error for a send after it.

**Pass:** each direction leaves both sides with `connected === false` and one `disconnect` event; a send after `disconnect()` throws the channel-closed error, and the test that expects it passes rather than hanging.

### 4. The child's exit and error paths

Three fixtures: a child that throws before opening its channel, a child that calls `process.exit(0)` without disconnecting, a child killed by a signal. `exit` carries `(code, signal)` as it already does for `spawn`.

**Pass:** each fixture ends in exactly one terminal event and a job that exits — never the `job has waited 10.0 s with nothing settling` line (`node-suite.md:636`).

### 5. The parent's kill closes the channel

`child.kill()` and a job's end (`kill_children`, `native.rs:6163-6173`) must close the channel rather than leave a half-open pipe that keeps the loop alive.

**Pass:** ten fork/kill iterations inside one job finish within its timeout, no `connected` stays true, and the child's own log records the channel closing rather than the process vanishing.

## Pass for the whole plan

`pwsh -File verify/node-suite.ps1 --only=test-child-process-fork*` — the count before and after, the before measured on this tree in the same session, both quoted from the log. The 52 (`node-suite.md:638`) is the cluster's size and therefore its ceiling; how many of them this work turns green is `ยังไม่วัด` until that run exists.

## Risks

| risk | why | what makes it visible |
|---|---|---|
| a wrong `NODE_CHANNEL_FD` | it is observable from inside the child, and child code in the tests reads it | step 1 records the value each platform's tests expect before any code is written |
| a named-pipe name collision | the Windows channel is a name in a machine-wide namespace | the name carries the parent's pid and a counter; step 5's loop is the exercise |
| a child that never opens the channel | the parent waits on a channel that will not appear | step 4's first fixture is exactly that, and it must end in `error` + `exit` |
| message framing | length prefix, newline or JSON-per-line decides what a large message does | read from Node's `setupChannel`, not chosen by taste |
| `advanced` serialization | cross-process structured clone is its own implementation | refused by name if not built; never downgraded silently |

## What this does not cover

- The `cluster` module built on top of `fork`.
- Handle passing — `child.send(msg, server)`, `NODE_HANDLE`, `NODE_SOCKET` — and with it forking a server's workers.
- `serialization: 'advanced'`, if step 1 finds it larger than the round allows.
- `fork` from a worker thread, `execArgv` parity beyond what the 52 tests read, and `windowsVerbatimArguments`.
