# M — memory, on-disk code cache, vite parity · research note

2026-12-10 · lane M · base commit 62d07ef2f9eab93351818849b85f0581a5767b93
Written before any code, as the brief requires. Every claim below has the URL I opened.

## 1. Node's module compile cache

Source: <https://nodejs.org/api/module.html#module-compile-cache> (and the anchors
`#moduleenablecompilecachecachedir`, `#portability-of-the-compile-cache`,
`#read-only-compile-cache`, `#limitations-of-the-compile-cache`, opened 2026-12-09).

What is cached: V8 code cache (bytecode) per module. The doc's framing is the reason to
build this at all — *"This may slow down the first load of a module graph, but subsequent
loads of the same module graph may get a significant speedup if the contents of the modules
do not change."*

Generation and write timing — verbatim: *"when the compile cache is enabled and a module is
loaded afresh, the code cache is generated from the compiled code immediately, but will only
be written to disk when the Node.js instance is about to exit."* `module.flushCompileCache()`
exists precisely because a parent that spawns children wants the entries on disk before it
exits. So: collect during the job, write at the end, and make flushing optional.

The key and invalidation:
- *"By default, caches are invalidated when the absolute paths of the modules being cached are
  changed."* Path is part of Node's default key; `portable: true` removes it and keeps the
  layout relative to the cache directory instead.
- *"The compile cache generated is typically only reusable in the same version of Node.js"*,
  and different Node versions' caches *"will be stored separately if the same base directory
  is used"* — the version is part of the location, not only of the key.
- `NODE_DISABLE_COMPILE_CACHE=1` turns it off globally.
- Content: a module whose source changes cannot match, since the cached artifact is bytecode
  for that source (V8 enforces this itself — see §3).

Directory: `NODE_COMPILE_CACHE=dir`, else `path.join(os.tmpdir(), 'node-compile-cache')`.
The doc recommends a tmpdir location *"to avoid filling up the disk with stale cache"* — i.e.
Node does not bound the cache, it relies on the OS cleaning tmp. That is the one place I do
not copy Node: the brief asks for LRU eviction, which is strictly safer.

Read-only mode (`readOnly: true` / `NODE_COMPILE_CACHE_READONLY=1`, added v26.8.0): *"Node.js
then loads whatever entries the directory holds and never writes to it: modules without a
usable entry are compiled as usual but not persisted, module.flushCompileCache() is a no-op,
and the directory is not created if it is missing."* Worth having because a shipped,
ahead-of-time cache is exactly what a runtime that compiles TypeScript on every start wants.

The coverage caveat, verbatim: *"when using the compile cache with V8 JavaScript code
coverage, the coverage being collected by V8 may be less precise in functions that are
deserialized from the code cache. It's recommended to turn this off when running tests to
generate precise coverage."* → the cache must be **off** under `--coverage`. Not "warn", off:
a coverage number that is quietly wrong is worse than a slow run.

## 2. Deno 2.9 — a code cache for lazily loaded ESM

Source: <https://deno.com/blog/v2.9#performance> (opened 2026-12-09).

Verbatim: *"A hello-world program now cold-starts in about half the time it took in 2.8
(34ms down to 17ms). The win comes from lazy-loading node: globals out of the snapshot,
gating the eager Node bootstrap to Node workers, a V8 code cache for residual lazy-loaded ESM
modules, and a minified snapshot (#34450, #35373, #35338, #35183)."*

What I take from it: the big structural wins (lazy `node:` globals, no eager Node bootstrap)
are not mine to make — they belong to the snapshot and to the builtin-ESM lane. What is left
after those is *residual lazily loaded ESM*, and for that Deno's answer is the same on-disk
V8 code cache this lane is building. Deno also treats it as a **cold-start** item, not a
warm-restart one, which is why M4 is measured against K8's first-run-after-install line rather
than only the second run.

## 3. V8 `CachedData` rejection rules

Source: <https://raw.githubusercontent.com/v8/v8/main/include/v8-script.h> (opened
2026-12-09), `ScriptCompiler::CachedData::CompatibilityCheckResult`.

The enum is append-only and *"keys into the `code_cache_reject_reason` histogram"*:

| value | meaning |
|---|---|
| `kSuccess` = 0 | usable |
| `kMagicNumberMismatch` = 1 | not a V8 code cache |
| `kVersionMismatch` = 2 | produced by another V8 version |
| `kSourceMismatch` = 3 | **the source string differs** |
| `kFlagsMismatch` = 5 | **V8's flags differ** |
| `kChecksumMismatch` = 6 | corrupt |
| `kInvalidHeader` = 7 | malformed |
| `kLengthMismatch` = 8 | truncated |
| `kReadOnlySnapshotChecksumMismatch` = 9 | produced against a different read-only snapshot |

Plus `CachedData::rejected`, a `bool` the embedder reads after compilation: V8 sets it when it
consumed the buffer and threw it away.

Two consequences that shape M4:
1. **`kFlagsMismatch` is real.** A cache is only valid under the same V8 flag set. So the key
   must carry the flags that change codegen (we pass `--deterministic`, heap limits, JIT
   settings), and deterministic mode must use its own key rather than trusting the source hash.
2. **`kSourceMismatch` is the only content check, and V8 does it for us.** A cache entry is
   therefore safe to try unconditionally: if the source I hash is the source I compile, V8
   either consumes the entry or rejects it into a fresh compile. The risk of a stale cache
   changing behaviour is nil; the worst case is one wasted compile.

`kReadOnlySnapshotChecksumMismatch` matters here specifically because this runtime *is* a
snapshot embedder (`rust/src/snapshot.rs`) — a rebuilt snapshot invalidates every entry, so
the snapshot's own hash belongs in the key or the cache must be versioned beside it.

## 4. Node `v8.writeHeapSnapshot`

Source: <https://nodejs.org/api/v8.html#v8writeheapsnapshotfilenameoptions> and
`#v8getheapsnapshotoptions` (opened 2026-12-09).

- `writeHeapSnapshot([filename[, options]])` → *"Returns: `<string>` The filename where the
  snapshot was saved."*
- Default name pattern: `'Heap-${yyyymmdd}-${hhmmss}-${pid}-${thread_id}.heapsnapshot'`, where
  `{thread_id}` is 0 on the main thread.
- Options (v19.1.0+, `{ exposeInternals: false, exposeNumericValues: false }`).
- *"Generating a snapshot is a synchronous operation which blocks the event loop for a
  duration depending on the heap size."* → synchronous, not a promise; `getHeapSnapshot`
  returns a `stream.Readable` of the same JSON.
- *"A heap snapshot is specific to a single V8 isolate"*; *"The JSON schema is undocumented and
  specific to the V8 engine"* — so the only honest test of this feature is that the file opens
  in a real consumer (Chrome DevTools), which is what M3 then uses it for.
- v18.0.0: *"An exception will now be thrown if the file could not be written."*

## 5. Decisions this forced

| # | Decision | URL it came from |
|---|---|---|
| D-M1 | **Key = sha256(final source after the TS transform) + V8 version tag + a hash of the V8 flags + the read-only-snapshot hash — and *not* the absolute path.** Node puts the path in its default key; I do not, because V8 already refuses any entry whose source string differs (`kSourceMismatch`) and the path buys nothing but invalidation when a checkout moves. `portable` is Node's opt-in fix for that; making it the only behaviour is simpler and strictly more useful for a runner that runs the same `node_modules` from several places. | <https://nodejs.org/api/module.html#portability-of-the-compile-cache> · <https://raw.githubusercontent.com/v8/v8/main/include/v8-script.h> |
| D-M2 | **Entries are collected in memory during the job and written once, at the end of `module::execute` (a drop guard, so no return path skips it), and the whole cache is off under `--coverage` and under `AETOX_DISABLE_COMPILE_CACHE=1`.** Node writes at process exit, whatever the exit code, and names `--coverage` as a precision hazard; only *successful* compiles produce an entry in the first place, so a job that threw still contributes the modules it did compile — which is what Node does too. | <https://nodejs.org/api/module.html#limitations-of-the-compile-cache> · <https://nodejs.org/api/module.html#module-compile-cache> |
| D-M3 | **`writeHeapSnapshot` is implemented as the real V8 heap profiler** (`HeapProfiler::take_heap_snapshot` in rusty_v8), synchronous, returning the path, Node's default filename pattern, honouring `exposeInternals`; `getHeapSnapshot` returns a readable stream over the same JSON. It is the instrument for M3, so "loadable in Chrome DevTools" is the acceptance, not "returns a string". | <https://nodejs.org/api/v8.html#v8writeheapsnapshotfilenameoptions> |
| D-M4 | **Deno's structural wins are out of scope for this lane.** Lazy `node:` globals and the eager-Node-bootstrap gate are snapshot/builtin-ESM work (other lanes); lane M implements the *residual ESM code cache* those wins leave behind, and measures it against cold start. | <https://deno.com/blog/v2.9#performance> |

A fourth, smaller one, from the same page: Node recommends a directory under `os.tmpdir()`
and never evicts. I keep the brief's `%LOCALAPPDATA%\aetox-rt\code-cache`, added LRU eviction
at a byte ceiling, and treat an unwritable directory as "cache disabled", never as an error —
the same posture Node takes when `enableCompileCache` fails (`FAILED`, the module is compiled
again).
