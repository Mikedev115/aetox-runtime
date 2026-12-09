// Aetox runtime — the `node:` modules a package graph asks for before it asks
// for anything else: events, stream, util, os, async_hooks and module.
//
// Appended to the prelude by `host.rs` (one script, same context), so these run
// after `__aetoxBuiltins` exists and land in the same object the ESM stubs and
// `require()` read. Everything here is plain JavaScript on the surface the
// prelude already installed; the only new native calls are `osInfo()` and
// `makeRequire()`, both in rust/src/native.rs.
(function () {
  'use strict';
  var G = globalThis;
  var N = G.__aetox;

  // The platform is one machine fact, read on first use by the prelude and
  // shared here: a startup snapshot loads both files once for the whole
  // process, so neither of them may ask the bridge for anything at load time.
  var jobPlatform =
    typeof G.__aetoxPlatform === 'function'
      ? G.__aetoxPlatform
      : function () {
          return N.platform();
        };

