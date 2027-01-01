'use strict';
// Loaded first into a Node that runs in an AppContainer (src/cli/confine/node.rs). Two
// things of Node assume a program that may look at everything:
//
//  - It finds the real path of a module by asking about each folder above it, from
//    the disk down, and ends when it may not ask. Here such a folder counts as what
//    it says it is: only folders that were opened can hold a link that matters.
//  - It makes named pipes for `child_process`, tries the next name when Windows
//    refuses one, and a container is refused every name: it would never return.
const fs = require('node:fs');
const path = require('node:path');
const url = require('node:url');
const Module = require('node:module');
const cp = require('node:child_process');

const known = new Map();
function real(file) {
  const had = known.get(file);
  if (had !== undefined) return had;
  const up = path.dirname(file);
  let is = file;
  if (up !== file) {
    is = path.join(real(up), path.basename(file));
    let to = null;
    try {
      if (fs.lstatSync(is).isSymbolicLink()) to = fs.readlinkSync(is);
    } catch {}
    if (to !== null) is = real(path.resolve(path.dirname(is), to));
  }
  known.set(file, is);
  return is;
}

Module.registerHooks({
  resolve(specifier, context, next) {
    const found = next(specifier, context);
    if (!found.url?.startsWith('file:')) return found;
    const u = new URL(found.url);
    const is = url.pathToFileURL(real(url.fileURLToPath(u)));
    is.search = u.search;
    is.hash = u.hash;
    return { ...found, url: is.href };
  },
});

// A program that asks for a real path itself meets the same refusal.
const shut = (e) => e?.code === 'EPERM' || e?.code === 'EACCES';
function askSync(own) {
  return (p, o) => {
    try {
      return own(p, o);
    } catch (e) {
      if (!shut(e)) throw e;
      const full = path.resolve(p instanceof URL ? url.fileURLToPath(p) : String(p));
      fs.statSync(full);
      return real(full);
    }
  };
}
const native = askSync(fs.realpathSync.native);
fs.realpathSync = Object.assign(askSync(fs.realpathSync), { native });
fs.promises.realpath = async (p, o) => fs.realpathSync(p, o);
const later = (p, o, done) => {
  const call = typeof o === 'function' ? o : done;
  fs.promises.realpath(p, typeof o === 'function' ? undefined : o).then((r) => call(null, r), call);
};
fs.realpath = Object.assign(later, { native: later });

function refuse(what) {
  const e = new Error(
    `denied: run ${what} (sandbox): Windows gives a program in an AppContainer no named pipes, and Node needs them for ` +
      "child_process with stdio 'pipe' or 'ipc'. stdio 'inherit', 'ignore' or an open file works"
  );
  e.code = 'ERR_AETOX_SANDBOX_PIPE';
  return e;
}
const piped = (stdio) => {
  const all = typeof stdio === 'string' ? [stdio] : Array.isArray(stdio) ? [0, 1, 2].map((i) => stdio[i]).concat(stdio.slice(3)) : [undefined];
  return all.some((s, i) => s === undefined || s === null ? i < 3 : s === 'pipe' || s === 'overlapped' || s === 'ipc');
};
const start = cp.ChildProcess.prototype.spawn;
cp.ChildProcess.prototype.spawn = function (options) {
  if (piped(options?.stdio)) throw refuse(options?.file);
  return start.call(this, options);
};
for (const name of ['spawnSync', 'execFileSync', 'execSync']) {
  const own = cp[name];
  cp[name] = function (file, ...rest) {
    const options = rest.findLast((a) => a && typeof a === 'object' && !Array.isArray(a));
    if (piped(options?.stdio)) throw refuse(file);
    return own.call(this, file, ...rest);
  };
}
Module.syncBuiltinESMExports();
