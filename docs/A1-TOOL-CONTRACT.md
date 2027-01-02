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
`reason` is `timeout`, `rss` or `heap` — the host survives all three. The
failure may also name the source line the job was stopped at,
`"loc":{"file":"spin.mjs","line":3,"col":1}`: it is there when the host saw a
JS frame at that moment, and absent when there was none to name — a kill between
statements, or inside code V8 has no frame for.

## 3. The codes the screen branches on

| code | what the screen does |
|---|---|
| `unimplemented:<module>` | banner naming the API + button "run with node" |
| `unimplemented:export:<spec>#<name>` | same button, same banner, name is `<spec>.<name>` |
| `denied: <kind> <target> (allowed: …)` | show the grant line as written; do not retry |
| `unsupported-syntax:<what>` | point at `loc`; node will not help, the code has to change |
| `killed` with `reason` | show the reason and the time; point at `loc` when the failure carries one; offer "raise the limit" |
| `module:not-found` | offer fetch/install, never the node button |
| `mcp.server.exit` | a supervised MCP server exited on its own — §5.3 |
| `mcp.server.capped` | its restart budget is spent and it stays down — §5.3 |

**`failure.kind` is the field to branch on first.** It says who has to act, so that nobody edits a program for what
its runtime lacks. It is on every failure of every tool, and on `job.error` and failing `test` lines of the CLI:

| kind | what it means |
|---|---|
| `code` | the program is wrong |
| `runtime` | this runtime cannot do it; the program may be right |
| `unsure` | the program threw an error of its own after the runtime had refused or lacked something, which `runtime_limits` names, also when the program caught it |
| `grant` | the caller did not allow it |
| `package` | a package is not installed |
| `limit` | stopped at its time or memory |
| `call` | the tool call itself: wrong arguments, no such file, no node on PATH |

Limits that had the code `error` have `unimplemented:api` since this was added. `job.error` also has `effects: true` when the job
changed a file, connected, started a program or loaded an addon before it failed.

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

## 5. The MCP surface

`aetox-rt mcp` puts five tools behind MCP over stdio: `run_js`, which is §1's and
unchanged, and the four §6 adds — `run_tests`, `run_build`, `run_node`, `run_python`. JSON-RPC
2.0, one JSON object per line, the same framing as RUN-01 §4 and the same process
the CLI runs. A session serves one client until stdin closes. Its flags are the
session's defaults:

    aetox-rt mcp [--cwd=DIR] [--audit=FILE]
                 [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                 [--sandbox] [--fallback=node|off]

`--cwd` is the project root: what every `entry` resolves against. `--audit` is
§5.4 below. The three `--allow-*` flags are the session's grants — a call may
narrow them for its own job; nothing in a call widens them. A call that names
nothing runs with all of them; one that names something outside them is refused
before it runs, `ok:false` with `denied: <kind> <target> (allowed: …)`. Paths are
compared as the filesystem knows them, links followed, and a relative
`--allow-fs` means the project root's whatever `cwd` a call asks for. Up to
v0.3.2 `run_js` added the call's names to the session's instead of narrowing them.

### 5.1 `run_js`, and one parameter §1 did not have

The tool is §1's, with three additions:

| parameter | type | default | what it is |
|---|---|---|---|
| `cwd` | string | the session's `--cwd` | the job's working directory; `entry` resolves against it |
| `max_rss_mb` | number | 256, or `max_heap_mb` + 192 when that is more | resident-set limit for the whole job, Buffers included, looked at every few milliseconds (a job over it for less than that is not stopped); past it the host is killed, the call answers `killed` with reason `rss`, and the next call gets a new host |
| `max_output_bytes` | number | 32768 | bytes of `stdout`, and of `stderr`, to return; a longer stream keeps its start and its end around one line, `... [aetox-rt: N bytes of output omitted here] ...` |

`entry`, `args`, `timeout_ms`, `max_heap_mb`, `allow_fs`, `allow_net` and
`allow_env` keep §1's meanings and defaults exactly; a screen written against §1
needs no change beyond knowing `cwd` exists.

**Every call runs its entry, and every project file behind it, from what is on
disk at that moment.** What a session keeps between calls is its packages
(`node_modules` and the store): they stay loaded until one of their files
changes, one of them fails while loading, or one of them has imported a project
file, and then all of them are loaded again. A change is a file's size or times,
its directory's, or its package's `package.json` and root. Where a specifier leads
and what a `package.json` says are asked again on every call, with `--clean` as
well; v0.3.3 remembered both for the life of the session. `globalThis` and the built-in
prototypes also outlive a call; a session that must not share them is started
with `--clean`, a new isolate per call. Up to v0.3.2 an entry that had run was not
run again: the call answered `ok:true` with an empty `stdout`.

The host starts with the session, not with the first call, so a session that never
calls `run_js` holds one too (about 5 MB resident on Windows and 16 private). What a package file compiled to is kept
on disk per project, beside the code cache (`rust/src/modcache.rs`), and used only
for the file it was made from; `AETOX_DISABLE_COMPILE_CACHE=1` turns both off.

`cwd` is where a job runs, **not a boundary**. Measured 10 Dec 2026: `cwd` may be
`C:/Windows` or `<root>/..` and the call is accepted; the grants still decide
what the job may read, reach and see. And an `fs` grant does not cover the module
loader — with `--allow-fs` naming one directory, a job whose `cwd` sits outside it
still `import`s a module from there, while `fs.readFileSync` on that same file is
refused with `denied: fs … (allowed: …)`. That is SPEC §3.4's guardrail doing
exactly what it claims and no more; the boundary that would close it is the
OS-level sandbox.

### 5.2 The result, unchanged

One text block holding the object §1 defines: `{ok, ms, runtime, stdout, stderr,
failure}`, and `failure` is `{code, message, loc, api, alternative}`. `ms` is the
job's own duration as the host measured it; the round trip a model waits for is
that plus ~1.5 ms of transport (measured: host 3 ms, client 4.5 ms on a
`console.log(1+1)` job in a warm session).

A failed job is **not** a protocol error: the result carries `failure` and
`isError` stays `false`, so a screen branches on `failure.code` — the codes in §3
— and never on `isError`. `run_js`'s result did not move when §6's tools arrived:
`Result` is still exactly `{ok, ms, runtime, stdout, stderr, failure}`, and the
three new tools answer with their own object instead.

**What the runtime cannot do is answered by Node.** When `kind` is `runtime` or `unsure`, or a native addon was denied, the file runs again
on the system's Node, in an OS sandbox with the grants of the call. The answer is then Node's, with `lane: "node"`, and `fallback` holds the
first failure. An error like `x.y is not a function` is taken to Node too; when Node fails as well, the first failure stands and its
`alternative` says so. Otherwise `alternative` says why there was no second run:

- the program had changed something before it failed; it is never run twice then
- no `--allow-fs` covers the entry and the working folder, since the sandbox opens nothing else
- the network grant names hosts, and the sandbox has all of the network or none
- on Windows, the program gives a child process a pipe, which Windows allows no program in a sandbox
- there is no Node, or none that can: 22.15 or later on Windows

A session started with `--fallback=off` has none of this. A second run counts from its own start, with the same `timeout_ms` and `max_rss_mb`.

A session serves **one job at a time**. Measured: a call that runs into its
500 ms timeout takes 923 ms end to end, and two calls sent at once take 1415 ms —
the second waited for the first's 500 ms. Parallelism is bought with sessions,
not with calls.

`notifications/cancelled` stops the running call and drops a queued one; neither
is answered, as MCP asks. `run_js`, `run_node` and `run_tests` stop at once.
`run_build` works inside the server process and cannot be interrupted: it finishes,
unanswered, before the next call starts. `ping` is answered while a call runs.

### 5.3 The codes §3 did not have

| code | what the screen does |
|---|---|
| `mcp.server.exit` | a supervised server exited on its own; if its restart budget allows, it is being restarted — retry once, then show it as down |
| `mcp.server.capped` | that server's restart budget is spent and it stays failed; every other server in the session keeps answering — show this one as down, do not retry |

Both belong to the supervising form of the session, `aetox-rt mcp --config
aetox-mcp.json`, where the tools are the configured servers' tools namespaced
`<server>__<tool>` rather than `run_js`. The neighbouring codes there are
`mcp.server.timeout` and `mcp.server.rss` (a server killed for its memory
budget); `verify/mcp-server.ps1` asserts the `rss` one, the hog being killed and
restarted while the other two keep answering.

### 5.4 The audit, and what replay does not promise

`--audit=FILE` writes one JSONL line per decision the host made — `kind`
(`fs`, `net`, `env`, `run`, `native`), `target`, `decision` (`allow`/`deny`),
`rule` — plus one `"kind":"job"` record at the start that holds the entry, argv,
grants, limits, the values of the granted environment names (all of them under
`--allow-env=*` or `-A`, so the file is as private as they are) and, under
`--deterministic`, the clock and seed. `run`, with or without `--json`, writes it
as `mcp` does; up to v0.3.2 a plain `run` wrote the decisions and no record, so
its file could not be replayed. Five decisions
give five decision lines and nothing else (measured: three `allow` and two `deny`
from `fixtures/audit/grants.mjs`, in the order they happened).

`aetox-rt replay <audit>:<job>` re-runs that record: same entry, same argv, same
grants, same limits, same clock and seed. Measured: a UUID, `Math.random()` and
`Date.now()` all come back identical, a throwing job's `job.error` comes back
identical but for `ms`, and a job recorded by `aetox-rt mcp --audit` replays
through the MCP surface's own record. A record with no `lane` is a host job and
replays exactly as it always has. A replay prints the event stream and exits as
`run --json` does, 0 when the job ended well and 1 when it did not: a program that
ended a plain `run` with 7 through `process.exit(7)` replays with 1, and one that
only set `process.exitCode` replays with 0.

A job in the **node lane** is audited the same way and answers the same
question. With `--audit`, `run_node` writes one `"kind":"job"` record before
node is spawned — `"lane":"node"`, the resolved `entry` and `cwd`, the `argv`,
`limits.timeout_ms` as the job actually ran under it, and `max_rss_mb` — and
nothing else, because node makes no grant decision for the host to write:
measured, two `run_node` calls give two records and zero decision lines.
`aetox-rt replay <audit>:<n>` on such a record runs **the system node** with the
recorded entry, argv, directory and wall limit in the host's place, and emits
what a replay of an aetox job emits: one `out` event per line of stdout, `err`
per line of stderr, then one terminal `job.result` or `job.killed` whose `ok` and
`ms` are that run's own. It exits 0 when the job exited 0, 1 when it did not, and
2 when the replay could not start it at all. **What a node-lane replay does not
promise** is node's own determinism, which nothing pins: same file, same argv,
same directory, same limit, and whatever the world gives that run —
`Math.random()`, `Date.now()` and a `fetch` come back as they come back. The
recorded `max_rss_mb` is kept for the record and not re-applied: a replay is
stopped by the wall clock, and on Windows the process tree goes with the kill.

**What replay does not promise** is the part the record never held:

- network answers — a replay of a job that called `fetch` can return different
  bytes, and a denial stays a denial only because the grant was recorded;
- file contents and directory listings — the record names paths, not what was in
  them; a replay reads whatever is there now;
- filesystem metadata — mtimes, sizes, inode-ish identity;
- the host environment beyond the granted names, and anything else time- or
  machine-dependent that deterministic mode does not pin.

So "replay reproduces a job" means: everything the job *did* with what the
record holds. A job whose output depends on the world outside that list is
reproducible only while the world is.

## 6. The session's other tools

Four tools join `run_js` so a session can do the rest of a project's work in one
call each, and each answers **one object a model can act on** rather than a wall
of stdout: `run_tests` (a whole test directory, lane `isolate`), `run_build` (a
web project, lane `isolate`), `run_node` (a job on the system Node, lane
`node`) and `run_python` (Python in an OS sandbox, §6.5). `run_js` is §1's and did not change.

Grants: the session's `--allow-*` are a **ceiling**. A call may narrow one for its
own job; nothing in a call adds one. `run_tests` and `run_build` take `fs` from
that ceiling only, and a call whose directory the ceiling does not cover is
refused with `denied: fs <dir> (allowed: …)` — the §3 code, unchanged. `run_node`
has no grants of its own: node runs with the machine's permissions, which is
what makes it the escape hatch §3's button uses. In a session started with `--sandbox` it has the session's (§6.3).

### 6.1 `run_tests`

| parameter | type | default | what it is |
|---|---|---|---|
| `dir` | string, required | — | the test directory, resolved against the session's project root. Runs what the project's vitest config takes, else the `*.test.*` and `*.spec.*` files; only a plain folder with neither is run whole |
| `include` | string | — | only files whose basename matches this glob, e.g. `*.test.ts` |
| `timeout_ms` | number | 120000 | wall limit for **one test file**: past it the host stops that file and the run goes on |
| `allow_fs` | string[] | `[]` | narrows the session's `--allow-fs` for this call |
| `allow_net` | string[] | `[]` | narrows `--allow-net` |
| `allow_env` | string[] | `[]` | narrows `--allow-env` |

A test sees the values of the environment names the session grants, plus
`NODE_ENV`, `CI`, `TZ`, `LANG` and the temporary directory's; any other name reads
as `undefined`, as an unset one does under vitest.

The files are chosen the way `aetox-rt test <dir>` chooses them, sorted by path: what
the project's vitest config takes, elsewhere what is named `*.test.*` or `*.spec.*`.
A plain folder of scripts with none of those, which has no `package.json` and is not the
session's root, gives every `.ts/.mts/.js/.mjs` file in it. Any other answers `no-tests`.
They run through **one** suite — one host for the whole call, each file in its own
isolate. A file that imports `vitest` reports its tests; a plain module that runs
and does not throw counts as one pass, so `fixtures/esm`'s ten modules answer
`10 passed, 0 failed (1 host, 193 ms)`.

In a vitest project every file its `include` takes reports its tests, whether it
imports `vitest` or not. The project is the nearest folder from `dir` up to the
session's root that has a `vitest` or `vite` config, an `aetox.config.json`, or
`vitest` in its `package.json`, as far as this call may read it. Its `globals`,
`include`, `exclude` and `passWithNoTests` hold for `dir`; its aliases and
`setupFiles` only where `dir` is that folder.

A test file with no test in it is one failure, as it is under vitest: `path: No
test suite found in file …`. So is each `describe` that would run and holds none,
`path: <suite> > <suite>: No test found in suite <suite>`. What is skipped or todo is not,
nor is anything under `passWithNoTests`, nor a module whose name is no test's, such
as a helper that imports `vi`.

The first line is the verdict a model acts on: **counts, then what the call
cost** — `<P> passed, <F> failed (<N> host[s], <ms> ms)`. `N` is how many host
processes the call paid for (`1` for an ordinary run; more only when a host died
and was replaced), and `ms` is the whole call — the same number the result's own
`ms` carries.
`timeout_ms` is per file, not per call: a file that runs past it is **killed**,
counted as one failure whose message reads `killed (timeout)`, and the next file
still runs — so `fixtures/isolation` with `timeout_ms: 1000` answers
`19 passed, 1 failed (1 host, …)` with `zz-endless.ts: killed (timeout)` as the
failure. `rss_peak` is the highest resident set the call's one host reached, in
MB, read from the same sampler `aetox-rt test` reports as `peak_rss_mb`; it is
what the call cost, not a limit.

A failing **test** is named `path: <suite> > <test>: <message>`, and carries
`file:line` when the runtime's `vitest` shim puts the error's stack in the
failure; the shim in this tree reports a name and a message only, so a thrown
assertion has no place yet and the digest prints the line without a window
rather than inventing one. A failure the bundler or the host itself reports — a
file that does not compile, a missing import — carries `file:line:col` in its
message and always gets its five source lines.

### 6.2 `run_build`

| parameter | type | default | what it is |
|---|---|---|---|
| `dir` | string, required | — | the project root holding the `*.html` entries, resolved against the session's |
| `out` | string | `"dist"` | output directory, relative to the project |
| `minify` | boolean | `false` | minify the output |

The build is `aetox-rt build`'s: every `*.html` at the project root is an entry,
the modules those pages name are bundled (TypeScript, `.svelte`, CSS, asset
imports) and hashed into `out/assets`. It runs in-process, so there is no Node
process and no host job; a build that cannot run answers `ok:false` with
`failure.code` `build`, or `denied: fs …` for a directory the session did not
grant.

The digest counts **pages, not files**: its first line is the `*.html` documents
the build wrote under `out`, at any depth, so a hashed `assets/main-*.js`, the
stylesheet split out of it, or a file copied from `public/` is one of the files
on the second line and never a page. The second line is `out <absolute path> —
<N> files in <ms> ms` — the directory as an absolute path, every file the build
wrote, and what it cost — and the lines after it are those pages one each,
relative to `out`: the first twenty, then a single `…`, so a model opens a page
without deriving where the build put it. `rss_peak` is **this process's** peak
resident set in MB (`GetProcessMemoryInfo` on Windows, `VmHWM` in
`/proc/self/status` on Linux), never a child's: the build runs in the tools
process, so the figure is what the build cost the session that made the call.

### 6.3 `run_node`

| parameter | type | default | what it is |
|---|---|---|---|
| `entry` | string, required | — | the file to run, resolved against `cwd` |
| `args` | string[] | `[]` | `process.argv.slice(2)`, exactly as node |
| `timeout_ms` | number | 30000 | wall limit; past it the process is killed |
| `max_rss_mb` | number | 256 | resident-set limit; past it the process is killed |
| `cwd` | string | the session's project root | the job's working directory |

**With `aetox-rt mcp --sandbox`** the lane runs in an AppContainer or bubblewrap: it reads and writes the folders of the session's
`--allow-fs`, sees the variables of `--allow-env`, and has no network unless the session has `--allow-net=*`. An entry outside those
folders is `denied: sandbox`, and so is every call on a computer where the sandbox cannot be made. `rss_peak` and the limit are then
of all its processes together. `replay` does not run such a record again. `AETOX_SANDBOX=1` asks for it as the flag does.

Without the flag the lane runs **the system `node`** — the one on `PATH`, with the machine's own
permissions — as `node <entry> <args…>`, and two limits govern it: `timeout_ms`
on the wall clock and `max_rss_mb` on the resident set, sampled every 15 ms.
Past either one the whole **process tree** is killed, not just the one process:
on Windows the child is put in a Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`,
terminated on the limit) and on Unix it leads its own process group, which is
signalled with `SIGKILL`; nothing the job started outlives the call. A timeout
answers `failure` `{code:"killed", reason:"timeout"}`, a memory kill
`{code:"killed", reason:"rss"}`, and a non-zero exit `{code:"exit",
message:"node exited with code N"}`. `rss_peak` is the peak the sampler actually
saw, in MB — reported whether the job finished or was killed, so a kill for
`rss` always shows a figure above `max_rss_mb`. A build of the runtime that
cannot find node answers `{code:"no-node"}` rather than failing the session.
When the session was started with `--audit=FILE`, each call writes one
`"kind":"job"` record with `"lane":"node"` before node is spawned — no decision
line, and `aetox-rt replay` re-runs it from that record (§5.4).

### 6.4 The result, and the digest

`run_tests`, `run_build` and `run_node` answer with **one** object, the same shape for all three:

```json
{"ok":true,"lane":"isolate","ms":193,"rss_peak":20,"digest":"10 passed, 0 failed (1 host, 193 ms)","failure":null}
```

| field | what it is |
|---|---|
| `ok` | the work ran and passed; a failed run is `ok:false` with `failure`, never a protocol error |
| `lane` | `isolate` — the runtime's own host ran it; `node` — the system Node did |
| `ms` | the whole call as the session measured it |
| `rss_peak` | peak resident set in MB where the session can read it (a `node` job's own sampler; `0` when it cannot — `run_tests` reports the peak of the host it ran the files on, the number `aetox-rt test` prints as `peak_rss_mb`, and `run_build` what `build` reports) |
| `digest` | the text to read — below |
| `failure` | §1's object, `code`/`message`/`loc`/`reason` filled as the failure needs |

`digest` is SPEC §3.3 ("first failure in full, the rest one line each") extended
to every tool, in this order and nowhere else:

1. **counts**, on the first line: `<P> passed, <F> failed (<N> host[s], <ms> ms)`
   for `run_tests` — what it found and what it cost — `<N> pages built, <F>
   failed` for `run_build`, `<P> passed, <F> failed (node exit <code>)` for
   `run_node`. A module that is no test file counts as one pass, a test file with
   no test in it as one failure (§6.1); a file killed at `timeout_ms` counts as
   one failure and the run continues.
2. **the first failure in full**: its name, its message, and `file:line:col` when
   the failure names a place;
3. **the source around it** — exactly five lines either side of that point (`±2`),
   each as `path:line: text`, read from disk. A file that cannot be read leaves
   the block out; the digest never invents a line;
4. **every remaining failure** on one line as `name: message`, and a count of the
   ones past the fortieth, so a broken directory cannot become a wall of text.

`run_node`'s digest carries the program's own output between the counts and the
failure (stdout, then `--- stderr` and its lines; the last 200 lines of a long
output, with how many were dropped) because for an escape-hatch run the output
*is* the answer.

A refusal has no counts of its own: `0 passed, 0 failed`, then the failure line —
`denied: fs <dir> (allowed: …)`, `no-tests`, `not-found`, `no-node`. The codes
stay in the same family §3 lists, so a screen that branches on the prefix
`denied: fs ` needs no new case.

### 6.5 `run_python`

| parameter | type | default | what it is |
|---|---|---|---|
| `code` | string | — | the program |
| `file` | string | — | instead of `code`: a `.py` file, relative to the project root |
| `args` | string[] | `[]` | `sys.argv[1:]` |
| `packages` | string[] | `[]` | installed packages the code needs but does not import by name; when it missed one, `stderr` begins with its name |
| `timeout_ms` | number | 30000 | wall limit; past it the job is killed |
| `max_memory_mb` | number | 1024 | memory the job may commit |
| `allow_fs` | string[] | `[]` | folders this call may use, within the session's `--allow-fs`; the first is the working directory |

The answer has the shape of `run_js`'s (§1). Each call is a fresh CPython process in an
AppContainer on Windows or bubblewrap on Linux: no network, and no files but `allow_fs`,
which starts empty in every call. Where the sandbox cannot be made the call is refused
(`docs/adr/0006-other-languages-are-lanes.md`).
