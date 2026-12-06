# A1 — the run-JS tool: what the runtime hands the app

status: contract, 7 Dec 2026. The runtime side of A1 is built and gated here;
the screen is the app team's. Every payload below is copied from a real run in
`.aetox-rt/tmp/verify/`, so a UI can be written against it today.

## 1. What the model sees

One tool, named `run_js`. Its parameters are the runtime's own flags, so the
tool cannot drift from the CLI:

| parameter | type | default | what it is |
|---|---|---|---|
| `entry` | string, required | — | the file to run, relative to the project root |
| `args` | string[] | `[]` | `process.argv.slice(2)`, exactly as node |
| `timeout_ms` | number | 30000 | per-job wall limit; the host kills the job, not the process |
| `max_heap_mb` | number | 64 | per-isolate V8 heap cap |
| `allow_fs` | string[] | `[]` | directories the job may read and write |
| `allow_net` | string[] | `[]` | `host[:port]` the job may reach |
| `allow_env` | string[] | `[]` | environment names the job may read |

The result the model gets back is one object: `{ok, ms, runtime, stdout,
stderr, failure}` where `failure` is `{code, message, loc, api, alternative}`
and `api`/`alternative` are filled only for the two "not here, use node" cases
below.

## 2. The events the screen streams

Unchanged protocol lines (`docs/RUN-01.md` §4), one per line on stdout:

```json
{"ev":"ready","v":0}
{"ev":"job.start","id":1,"v":0}
{"ev":"out","id":1,"text":"hello from aetox-runtime","v":0}
{"ev":"job.result","id":1,"ms":7,"ok":true,"peak_heap_mb":1,"runtime":"aetox-rt 0.1.0","v":0}
```

A failure — the exact line a real gate run produced for a module the runtime
does not carry (`.aetox-rt/tmp/verify/f15-require-worker.cjs.out`):

```json
{"code":"unimplemented:node:worker_threads","ev":"job.error","id":1,"loc":{"col":20,"file":"<anonymous>","line":4},"message":"Error: aetox-rt does not implement 'node:worker_threads' — run with node: node <entry>","ms":89,"runtime":"aetox-rt 0.1.0","v":0}
```

A named export it lacks — the same shape, and the code is new on 7 Dec so a
button does not have to parse English (`.aetox-rt/tmp/verify/f15-missing-export.mjs.out`
after the change):

```json
{"code":"unimplemented:export:node:fs#copyFileSync","ev":"job.error","id":1,"loc":{"col":10,"file":"./fixtures/namedapi/missing-export.mjs","line":4},"message":"SyntaxError: The requested module 'node:fs' does not provide an export named 'copyFileSync' — run with node: node <entry>","ms":70,"runtime":"aetox-rt 0.1.0","v":0}
```

A kill: `{"ev":"job.killed","id":1,"reason":"timeout","ms":1001,…}` where
`reason` is `timeout`, `rss` or `heap` — the host survives all three.

## 3. The codes the screen branches on

| code | what the screen does |
|---|---|
| `unimplemented:<module>` | banner naming the API + button "run with node" |
| `unimplemented:export:<spec>#<name>` | same button, same banner, name is `<spec>.<name>` |
| `denied: <kind> <target> (allowed: …)` | show the grant line as written; do not retry |
| `unsupported-syntax:<what>` | point at `loc`; node will not help, the code has to change |
| `killed` with `reason` | show the reason and the time; offer "raise the limit" |
| `module:not-found` | offer fetch/install, never the node button |

The node button's action is the app's: switch the project's runtime to `node`
(`docs/SPEC.md` §4 decision: per-project choice) and run the same entry with the
same `args`.

## 4. What the screen needs from the app's engine

- start a run and stream the lines above (the CLI already prints them);
- cancel a run (the runtime supports it: `CancelOp`, and stdin EOF now kills the
  job — `internal/rtd/parent_test.go`);
- keep the last `runtime` string per run, so the log says who ran it (AETOX-RT-CORE §7.4).

Nothing above needs a new runtime feature. What is **not** in this contract and
must not be assumed: per-project permission defaults, where run logs are stored,
and how many runs may be in flight at once.
