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

  // Names patched onto a lazily built module from outside its own file
  // (`surface-gap*.js`). A patch is registered here at load and runs on the
  // object the factory has just made, so registering one does not build the
  // module: a factory called at load would build it inside the startup
  // snapshot, and every job would then restore it whether or not it was used.
  // A factory sets its memo before it calls `built`, so a patch that reaches
  // the same module again finds it instead of building a second one.
  var buildHooks = Object.create(null);
  function onBuild(name, fn) {
    (buildHooks[name] || (buildHooks[name] = [])).push(fn);
  }
  function built(name, mod) {
    var fns = buildHooks[name];
    if (fns) for (var i = 0; i < fns.length; i++) fns[i](mod);
    return mod;
  }

