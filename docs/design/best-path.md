# The best path for this runtime, read off Node's, Deno's and Bun's own code

date: 2026-12-07 · author: the coding session that measured
`docs/reports/2026-12-07-bench-native.md` and `docs/COMPAT.md`

The question: how do the three runtime that already run npm packages do it, and
which of their choices is ours? Every claim below was read in their source, not
recalled.

## What each one actually does

**Node** (`nodejs/node`, `lib/`): the entire module surface is JavaScript —
`lib/fs/promises.js`, `lib/net.js`, `lib/internal/streams/*.js` — sitting on a
thin internal binding (`internalBinding('fs')`) whose implementation is C++ over
libuv. Resolution order for a package entry is **`exports`, then `main`**; Node
has no `module` field at all, so a package that ships an ESM build beside a
CommonJS one is always loaded through `main` by Node.

**Deno** (`denoland/deno`, `ext/node/polyfills/`): Node compatibility is
TypeScript in the deno repo. `fs.ts` writes the **callback form** and builds the
promise form with `new Promise` on top of it; `net.ts` does the same over
`op_net_*` ops. The ops are where the real work lives, and they are async on a
tokio reactor.

**Bun** (`oven-sh/bun`, `src/js/node/`): Bun carries **Node's own JS files**
(MIT header intact) and retargets them to Zig bindings — `fs.ts` still calls the
same function names, but `binding.read` is Zig. Callbacks route through the
promise path (`settleCallback(require("node:fs/promises").rm(...))`).

## What that says about our shape

All three keep the same split we already have: a JavaScript surface, a thin
native bridge, and the interesting decisions in the bridge. Our `prelude.js` +
`native.rs` is that shape. The gap was never the architecture; it was the
missing pieces on both sides of it.

## Taken today, because their code says so

1. **`main` before `module`.** Node has no `module` field. We preferred it, so
   six packages were loaded through an ESM file inside a CommonJS package and
   died on `Unexpected token 'export'` — files Node never reads. Fixed in
   `rust/src/loader.rs` (`pkg_dir_entry`); +6 packages on the smoke.
2. **One implementation, the other form on top.** Deno's `fs.ts` writes the
   callback form and derives promises; Bun keeps promises and derives callbacks.
   We did Deno's: `fs.readFile` → `defer`, `fs.promises.readFile` → `promisifyCb`
   (`rust/src/js/nodecompat.js`). Same behaviour as Node for both forms.
3. **A dot in a file name is not an extension.** `./polyfills/array.from` is a
   file called `array.from.js`; our probes read `.from` as an extension and gave
   up. Both probes now append `.js` when the extension is not one Node knows
   (`loader.rs`, `probe_file` and `probe_cjs`).
4. **Stubs that tell the truth, not stubs that lie.** `tty.isatty()` returns
   false because a job has no terminal; `process.report.getReport()` exists
   because rollup reads it while loading; `readline.createInterface` returns an
   interface that never yields a line because nothing can type into a job. Each
   unblocked a package without pretending a capability exists.

## The path from here, in the order their code argues for

1. **Async ops, then `net`.** Deno and Bun both put IO behind an op layer that
   posts back to the loop; we have no such layer, and every remaining module of
   consequence (`net`, `https`, `http`, `dns`, `worker_threads`) needs it. The
   smallest version that pays: a Rust thread per connection plus a channel the
   job's timer pump drains — the same posting the host already does for timers.
   Until that exists, `fetch` is the only network call and vite, undici and ws
   stay out.
2. **`child_process` behind a `run` grant.** Node's `child_process` is libuv
   `uv_spawn`; ours would be `std::process::Command` with the grant checked in
   the same place as `fs` (`host.rs::allow_module`). It is the difference between
   a dev server that can run a tool and one that cannot.
3. **V8 startup snapshot.** This is the only way back under the floor budget:
   the prelude is now 3.3 ms of every job (C4), and adding 12 modules cost
   1.0 ms/file on the floor corpus (C3 4.0 → 5.0 ms, the one budget line that
   now breaks). Node's answer is a compiled-in snapshot (`node::SnapshotBuilder`)
   and Deno's is the same; ours is `v8::SnapshotCreator` plus a build step. It
   also buys startup, where bun beats us 2–5×.
4. **Compile cache on disk**, keyed by path + mtime + content hash, the way
   Node's `NODE_COMPILE_CACHE` does it. The body-heavy row on NTFS is 1.84× bun;
   the measured split (`docs/RUN-02.md` §4.2) is load (read + strip + compile),
   not resolve, so a cache is the lever that is actually in the cost.

## What not to copy

- **Bun's `module` preference.** Bun resolves like a bundler because it has a
  bundler; a runtime that a project runs unbundled has to resolve like Node or
  it loads files Node would refuse.
- **Node's C++ surface wholesale.** Its `fs` binding is thousands of lines of
  permission work we already do differently (grants in the host). Take the JS
  surface, not the binding.
- **Deno's op names.** Its `op_net_*` shape is worth copying; the names and the
  tokio dependency are not — this host runs one isolate per job on one thread,
  and a thread + channel is the honest version of the same posting.
