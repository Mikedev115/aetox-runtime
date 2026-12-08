# Lane worker — `node:worker_threads` and `node:cluster`

Branch `lane/worker`, worktree `D:\Aetox\wt-worker`, base checkpoint `a4272aa`.
Build: `pwsh -File D:\Aetox\wt-worker\verify\build-windows.ps1 -TargetDir C:\Users\phrms\.cargo\target-aetox-worker`.
Node 22.23.2 is the reference.

## What now works

| Surface | State |
| --- | --- |
| `new Worker(url)`, `new Worker('./x.js')`, `require('worker_threads').Worker` | real OS thread, own V8 isolate, own `Job` |
| `isMainThread`, `threadId`, `workerData` | from the worker's own isolate |
| `parentPort.postMessage` / `parentPort.on('message')` | structured clone both ways |
| `worker.postMessage`, `worker.on('message'\|'error'\|'exit'\|'online')` | |
| `worker.terminate()` → promise of the exit code | V8 `terminate_execution` + a loop check |
| `worker.ref`/`unref`, `hasRef` | |
| `MessageChannel` / `MessagePort`, `port.postMessage`, `port.start`, `postMessage(v, [port])` | ports cross as host objects (endpoint ids) |
| `postMessage(v, [arrayBuffer])` | bytes travel once, the sender's buffer is detached |
| `receiveMessageOnPort` | synchronous, from the port's queue |
| worker stdout / stderr | the parent job's `out` / `err` lines |
| permission grants | the worker's `JobSpec` is built from the parent's `Allow` |
| `cluster` — `isPrimary`, `fork()`, `worker.id`, `online`/`listening`/`exit`, shared port | on top of `worker_threads` |

## The commands and their real output

`fixtures\worker_threads\compare.ps1` runs a fixture under node and under
`bin\aetox-rt.exe run`, prints both, and compares line by line.

### 1. `basic.mjs` + `worker.mjs`

```
pwsh -File fixtures\worker_threads\compare.ps1 -Fixture fixtures\worker_threads\basic.mjs

node exit 0 / aetox exit 0
--- node (3 lines)
got Uint8Array 3 false true
reply 49 Uint8Array
exit 0
--- aetox (3 lines)
got Uint8Array 3 false true
reply 49 Uint8Array
exit 0
--- aetox job events
{"v":0,"ev":"job.result","id":1,"ok":true,"ms":24,"peak_heap_mb":2,"runtime":"aetox-rt 0.1.0"}
IDENTICAL
```

The worker line proves the clone: `Uint8Array` on the far side, length 3,
`isMainThread` false, `threadId` non-zero.

### 2. `eight.mjs` — eight workers, 20k SHA-256 rounds each

```
pwsh -File fixtures\worker_threads\compare.ps1 -Fixture fixtures\worker_threads\eight.mjs

node exit 0 / aetox exit 0
--- node (8 lines)
0 a36e264c2ef28b31
1 d270968b9d5f9438
2 2bfda9446e529f36
3 763d62a21bfdfabf
4 aa7d6d618d59fae7
5 cb2a7a945c20d45a
6 fcad31f92be9b57c
7 35d00ed4edbd1d26
--- aetox (8 lines)
0 a36e264c2ef28b31
1 d270968b9d5f9438
2 2bfda9446e529f36
3 763d62a21bfdfabf
4 aa7d6d618d59fae7
5 cb2a7a945c20d45a
6 fcad31f92be9b57c
7 35d00ed4edbd1d26
--- aetox job events
{"v":0,"ev":"job.result","id":1,"ok":true,"ms":343,"peak_heap_mb":2,"runtime":"aetox-rt 0.1.0"}
IDENTICAL
```

Peak RSS of the whole process tree, `Get-Process` every 100 ms from a pwsh
wrapper (workers are threads, so the one process is the whole tree):

```
$p = Start-Process -FilePath "D:\Aetox\wt-worker\bin\aetox-rt.exe" `
  -ArgumentList @('run','fixtures\worker_threads\eight.mjs') -WorkingDirectory "D:\Aetox\wt-worker" `
  -RedirectStandardOutput ... -RedirectStandardError ... -PassThru -NoNewWindow
while (-not $p.HasExited) { $ws = (Get-Process -Id $p.Id).WorkingSet64; ... ; Start-Sleep -Milliseconds 100 }

aetox-rt:  peak 69.4 MB, exit 0,  series: 15, 69.4
node:      peak 168.8 MB, exit 0, series: 31.8, 168.8
```

**The 60 MB budget is not met: 69.4 MB measured.** See "What is still missing".

### 3. `terminate.mjs` — a worker spinning forever

```
pwsh -File fixtures\worker_threads\compare.ps1 -Fixture fixtures\worker_threads\terminate.mjs

node exit 0 / aetox exit 0
--- node (1 lines)
terminated 1
--- aetox (1 lines)
terminated 1
--- aetox job events
{"v":0,"ev":"job.result","id":1,"ok":true,"ms":221,"peak_heap_mb":2,"runtime":"aetox-rt 0.1.0"}
IDENTICAL
```

`1` is Node's exit code for a terminated worker. The parent does not hang: the
job ends 21 ms after the terminate.

### 4. `error.mjs` — a worker that throws

```
pwsh -File fixtures\worker_threads\compare.ps1 -Fixture fixtures\worker_threads\error.mjs

node exit 0 / aetox exit 0
--- node (2 lines)
error boom
exit 1
--- aetox (2 lines)
error boom
exit 1
--- aetox job events
{"v":0,"ev":"job.result","id":1,"ok":true,"ms":12,"peak_heap_mb":2,"runtime":"aetox-rt 0.1.0"}
IDENTICAL
```

### 5. `cluster.mjs` — four forks on one port, twenty requests

```
node fixtures\worker_threads\cluster.mjs
.\bin\aetox-rt.exe run --allow-net=127.0.0.1 fixtures\worker_threads\cluster.mjs

node exit 0 / aetox exit 0
online 4
listening 4
answered 20
at least two true
exited 4

stderr (not compared): node "workers seen 3", aetox "workers seen 4"
```

The distinct-worker count is printed to stderr because it is not stable across
runs or implementations (node itself gave 3 of 4 here); the compared line is
the claim the fixture makes, `at least two`.

### Regressions, still green

```
bin\aetox-rt.exe test --timeout=10s fixtures\esm\
{"v":0,"ev":"report","total":10,"passed":10,"failed":0,"timeouts":0,"killed":0,"hosts":1,
 "peak_rss_mb":17,"mechanism":"none","wall_ms":56,"workers":1,...}

compare.ps1 -Fixture fixtures\vm\basic.mjs        → IDENTICAL (6/6 lines)
compare.ps1 -Fixture fixtures\crypto\basic.mjs    → IDENTICAL (9/9)
compare.ps1 -Fixture fixtures\crypto\asym.mjs     → IDENTICAL (3/3)
bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\net\http-roundtrip.mjs
  → http-roundtrip ok 14 checks
```

`fixtures\namedapi\worker.mjs` and `require-worker.cjs` used to assert the
"unimplemented" refusal. They now print what node prints:

```
node   fixtures\namedapi\worker.mjs          → worker_threads: online, exit 0
aetox  run fixtures\namedapi\worker.mjs      → worker_threads: online, exit 0
node   fixtures\namedapi\require-worker.cjs  → worker_threads: online, exit 0
aetox  run fixtures\namedapi\require-worker.cjs → worker_threads: online, exit 0
```

## Files changed

| File | What |
| --- | --- |
| `rust/src/worker.rs` (new, ~1030 lines) | endpoints, worker handles, the worker thread and its job, structured clone (serializer/deserializer with a `MessagePort` host object), the loop's drain, the natives |
| `rust/src/host.rs` | `JOB` becomes thread-local (`install_job`/`clear_job`); `Job` gains `allow`, `ports`, `workers`, `self_worker`, `shared_ports`; `guard_isolate`; `Job::new`/`snapshot_bytes` reachable from the worker; `kill_all` at job end |
| `rust/src/module.rs` | `pump` drains worker queues, counts workers as open handles, wakes on them, and ends a worker the parent terminated while it slept; `killed_check` visible to the worker module |
| `rust/src/native.rs` | the eleven new natives on `__aetox` + their external-reference entries; `cb_net_listen` joins a process-wide listener when `cluster` asks; `shared_listener` |
| `rust/src/loader.rs` | `cluster` added to `BUILTINS` (38 → 39) |
| `rust/src/js/nodecompat.js` | `worker_threads` rebuilt for real; the three host hooks installed at load time; the `cluster` module |
| `rust/src/main.rs` | `mod worker;` |
| `fixtures/worker_threads/*` | the five fixtures, their worker scripts, and `compare.ps1` |
| `docs/reports/2026-12-08-lane-worker.md` | this file |

No dependency was added, so `Cargo.lock` is untouched. `verify/check.sh` and
`docs/COMPAT.md` were not edited (see below).

## What is still missing, and why

### The memory budget: 69.4 MB against 60 MB

Measured, not guessed:

* eight idle workers (a scratch fixture, since deleted) put the process at
  **40.2 MB** — that is what nine isolates cost before any work;
* during `eight.mjs` each worker's own V8 heap reports, from inside the
  worker, `total_heap_size` ≈ **5 MB** (`used_heap_size` ≈ 2 MB), so the eight
  of them are ≈ 40 MB on top of a ≈ 12 MB parent-and-process base;
* node, doing the same work with its own eight worker threads, peaks at
  **168.8 MB**. This runtime is 2.4× lighter and still 9.4 MB over the bar.

What was tried and did not move it:

| Knob | Result |
| --- | --- |
| `heap_limits(512 KB, 32 MB)` instead of `(2 MB, 256 MB)` | 70.3 MB — no change |
| `heap_limits(2 MB, 24 MB)` | 68.8 MB — no change |
| `--max-semi-space-size=2` and `=1`, set before `V8::initialize()` | 70.0 / 70.5 MB — no change (and the flag is process-wide, so it was reverted) |
| worker thread stack 1 MB instead of the 2 MB default | 69.4 MB — no change (reverted: V8 reads its JS stack limit off the thread stack, and 1 MB is less recursion than node gives a worker) |
| `heap_limits(2 MB, 8 MB)` | workers died: the near-heap-limit callback fires and stops the job |

So the cost is nine isolates' fixed footprint — the deserialised prelude heap
per isolate plus V8's own per-isolate structures — not the messaging and not
the fixture's allocations. Getting under 60 MB means shrinking what one isolate
starts with (a prelude/snapshot question, which is not this lane), or a
process-wide GC-tuning decision for the whole runtime (`--max-semi-space-size`
at `V8::initialize()`), which measured no better anyway. **This needs your
decision**: accept 69 MB for eight workers, or make the per-isolate prelude
footprint a piece of work of its own.

### Smaller gaps

* `BroadcastChannel` still throws `unimplemented:node:worker_threads#BroadcastChannel`.
  It needs a process-wide named registry with the same thread-safe queue the
  ports use; nothing else in this lane depended on it.
* `worker.getHeapSnapshot()` throws `AetoxUnsupported` (as it did before).
* `worker.on('error')` carries an `Error` built from the worker's message
  text, not the worker's own error object: the message matches node, the
  `stack` and the original class (`TypeError` shows as `Error`) do not.
* `setEnvironmentData`/`getEnvironmentData` are per-isolate; in node they are
  process-wide and cross workers.
* `moveMessagePortToContext` returns the port unchanged. A vm context here is
  another context in the same isolate, so the port already works there, but it
  is not a new object bound to that context the way node's is.
* `cluster`: workers are threads of one process, so `process.pid` is the same
  in all of them and `cluster.worker.id` is the identity that differs. Node's
  cluster forks processes, which is why its pids differ; matching that would
  need `child_process.fork` (unimplemented here) plus Windows socket-handle
  duplication.

### Two assertions elsewhere that this lane breaks

`verify/check.sh:404-405` assert the opposite of what is now true:

```
f15_one worker.mjs "node:worker_threads" "unimplemented:node:worker_threads"
f15_one require-worker.cjs "node:worker_threads" "unimplemented:node:worker_threads"
```

Both files now print `worker_threads: online` and exit 0, exactly as node does,
so those two lines fail. `verify/check.sh` is off-limits to this lane and
`docs/COMPAT.md:46` still says a second isolate is absent — both need the
owner's edit. The comments at the top of
`fixtures/namedapi/worker.mjs` and `require-worker.cjs` ("this runtime does not
start a worker") are now stale for the same reason.

## Decisions I made

* **A worker is a job.** `JOB` became thread-local instead of a new parallel
  mechanism, so a worker gets the module graph, timers, sockets, napi and the
  event loop the CLI already has, and the prelude snapshot is reused exactly as
  `snapshot.rs` documents.
* **Structured clone is V8's serializer**, with `MessagePort` as a host object
  that writes its endpoint id. A port therefore transfers by number and the
  receiving isolate resolves it in a process-wide registry; nothing but bytes
  and ids crosses a thread boundary.
* **`parentPort` is the worker's handle**, not a channel: worker→parent
  messages queue on the handle, so `message` before `exit` is the order the
  worker made.
* **A terminated worker that is asleep is ended by the loop, not the
  interrupt.** V8's `terminate_execution` only lands when JS runs, and an idle
  worker is in a condvar wait; `pump` checks the handle's flag each turn.
* **`cluster` shares one listening socket** through `netSharePorts` +
  a process-wide listener keyed by `host:port`, with a 1 ms pause after each
  accepted connection so four accepting threads take turns instead of one
  taking the queue.
