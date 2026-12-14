# `js/node/` — the node-compat prelude, one file per module

This was one file, `../nodecompat.js` (7,757 lines). It is now these fragments.
They are **slices of one script, not modules**: each is a byte range of the old
file cut between top-level statements, and in the order `../../nodecompat.rs`
lists them they concatenate to exactly the old bytes (same SHA-256), which is
what the tests that compare against Node were proved on.

So:

- `00-scope.js` opens the single IIFE (`var G`, `var N`, `jobPlatform`);
  `registrations-final.js` closes it with `})();`.
- Every fragment shares that one scope: a `function` or `var` declared in any of
  them is visible to all of them, and nothing here has `require` or exports.
- The fragments are cut at statement boundaries: every one of them parses on its
  own inside `(function(){ ... })()`, so none starts or ends inside a statement.
  Keep that true when you add one. (`00-scope.js` and `registrations-final.js`
  are the two halves of the IIFE itself: they parse together, not alone.)
- **Load order lives in `rust/src/nodecompat.rs`.** A new module is a new file
  plus its `include_str!` line there, at the point in the order its code needs;
  renaming a file means renaming that line too. The four registration fragments
  (`registrations-*.js`) keep their position and their internal order because
  `Object.defineProperty` order is what `Object.keys(__aetoxBuiltins)` returns.
- **Nothing at load may build a lazy module.** The prelude runs inside the
  startup snapshot's creator, so a load-time call to `netModule()`,
  `streamModule()` and the rest — or a read of a getter-backed
  `__aetoxBuiltins.<name>` — freezes that module into the blob, and every job
  restores it whether or not it uses it. A name patched onto such a module from
  another file goes through `onBuild('<name>', function (mod) { ... })`
  (`00-scope.js`), which runs on each object the factory makes — a worker's
  own `worker_threads` included. The factory calls `built('<name>', ...)` after
  it sets its memo. The prelude is also handed to V8 with every character above
  U+00FF escaped (`nodecompat::latin1_js`), so a `—` in a comment costs nothing.
- Nothing loads these at runtime: they are `include_str!`-ed into `PRELUDE` and
  compiled once, so editing one needs a rebuild (`verify/build-windows.ps1`) —
  and the startup blob is rebuilt from the same text by that script.

Where a symbol lives, roughly: `fs.js`/`fs-watch.js` files, `net.js`/`dgram.js`
sockets, `http.js`/`http2.js`/`tls.js`/`https.js`/`dns.js` the network modules,
`stream.js` Node streams (one statement: `makeStream()` wraps the web-stream
bridge), `web-streams*.js` the WHATWG
ones, `worker_threads.js`/`cluster.js`/`child_process.js` processes,
`registrations-*.js` the `__aetoxBuiltins` table.
