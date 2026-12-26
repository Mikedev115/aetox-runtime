  // ------------------------------------------- fs, the calls about names
  // Links, copies, times and modes, over the host's `fsOp` (`fsops.rs`), and the
  // options of the older calls that decide what happens to a file already there:
  // `wx`, COPYFILE_EXCL, a `recursive` nobody asked for. A call that leaves one
  // out does not fail, it writes over somebody's file.
  //
  // Every call is written once, as its sync form. The callback and the promise
  // forms run it a turn later, on the job's thread (see fs.js).
  (function () {
    var fs = G.__aetoxBuiltins.fs;
    var toPath = G.__aetoxToPath;
    var B = G.Buffer;
    var win = G.process.platform === 'win32';
    var pathMod = G.__aetoxBuiltins.path;
    var op = function (name, a, b, c) {
      return N.fsOp(name, a, b === undefined ? '' : String(b), c === undefined ? '' : String(c));
    };
    var ERR = {
      EEXIST: [-4075, 'file already exists'], ENOENT: [-4058, 'no such file or directory'],
      EPERM: [-4048, 'operation not permitted'], EISDIR: [-4068, 'illegal operation on a directory'],
    };
    function fail(code, call, p) {
      var e = new Error(code + ': ' + ERR[code][1] + ', ' + call + " '" + p + "'");
      e.code = code;
      e.errno = ERR[code][0];
      e.syscall = call;
      e.path = p;
      return e;
    }
    function named(code, text) {
      var e = new Error(text);
      e.code = code;
      return e;
    }
    var old = {};
    ['readFileSync', 'writeFileSync', 'appendFileSync', 'statSync', 'mkdirSync', 'readdirSync'].forEach(function (k) {
      old[k] = fs[k];
    });

    // ---- constants: the table node:constants has, under the names fs gives
    var all = G.__aetoxBuiltins.constants || {};
    for (var k in all) {
      if (/^(O_|S_I|UV_|COPYFILE_|[FRWX]_OK$)/.test(k) && fs.constants[k] === undefined) fs.constants[k] = all[k];
    }
    fs.constants.COPYFILE_EXCL = 1;
    fs.constants.COPYFILE_FICLONE = 2;
    fs.constants.COPYFILE_FICLONE_FORCE = 4;

    // ---- stat
    var TYPE = { dir: 0o040000, file: 0o100000, link: 0o120000 };
    var from = new WeakMap();
    function dress(s, p, follow, big) {
      if ((s.mode & 0o170000) === 0) s.mode |= TYPE[s.__t] || 0;
      Object.defineProperty(s, '__t', { value: s.__t, enumerable: false });
      if (big) return bigStat(JSON.parse(op(follow ? 'stat' : 'lstat', p, 'full')), s);
      from.set(s, [p, follow]);
      return s;
    }
    // These cost the opening of the file, so they are asked for when they are read.
    ['dev', 'ino', 'nlink', 'uid', 'gid'].forEach(function (k) {
      Object.defineProperty(fs.Stats.prototype, k, {
        configurable: true,
        get: function () {
          var w = from.get(this);
          if (!w) return k === 'nlink' ? 1 : 0;
          var o = JSON.parse(op(w[1] ? 'stat' : 'lstat', w[0], 'full'));
          ['dev', 'ino', 'nlink', 'uid', 'gid'].forEach(function (n) {
            this[n] = o[n];
          }, this);
          return o[k];
        },
        set: function (v) {
          Object.defineProperty(this, k, { value: v, enumerable: true, configurable: true, writable: true });
        },
      });
    });
    function bigStat(o, s) {
      var out = Object.create(Object.getPrototypeOf(s));
      var put = function (n, v) {
        Object.defineProperty(out, n, { value: v, enumerable: true, configurable: true, writable: true });
      };
      ['dev', 'mode', 'nlink', 'uid', 'gid', 'ino', 'size'].forEach(function (n) {
        put(n, BigInt(n === 'mode' ? s.mode : o[n]));
      });
      o.ctime = o.mtime;
      ['atime', 'mtime', 'ctime', 'birthtime'].forEach(function (n) {
        put(n + 'Ms', BigInt(Math.floor(o[n])));
        put(n + 'Ns', BigInt(Math.round(o[n] * 1000)) * 1000n);
        put(n, new Date(o[n]));
      });
      Object.defineProperty(out, '__t', { value: o.type });
      return out;
    }
    function missing(e, opts) {
      return opts && opts.throwIfNoEntry === false && (e.code === 'ENOENT' || e.code === 'ENOTDIR');
    }
    fs.statSync = function statSync(p, opts) {
      p = toPath(p);
      try {
        return dress(old.statSync(p), p, true, opts && opts.bigint);
      } catch (e) {
        if (missing(e, opts)) return undefined;
        throw e;
      }
    };
    fs.lstatSync = function lstatSync(p, opts) {
      p = toPath(p);
      try {
        var o = JSON.parse(op('lstat', p));
        var s = new fs.Stats();
        s.size = o.size;
        s.mode = o.mode;
        ['atime', 'mtime', 'ctime', 'birthtime'].forEach(function (n) {
          var t = n === 'ctime' ? o.mtime : o[n];
          s[n + 'Ms'] = t;
          s[n] = new Date(t);
        });
        s.__t = o.type;
        return dress(s, p, false, opts && opts.bigint);
      } catch (e) {
        if (missing(e, opts)) return undefined;
        throw e;
      }
    };
    var kindOf = function (p) {
      try {
        return JSON.parse(op('lstat', p)).type;
      } catch (e) {
        return '';
      }
    };

    // ---- reading and writing
    function whole(fd) {
      var parts = [];
      for (;;) {
        var b = B.alloc(65536);
        var n = fs.readSync(fd, b, 0, b.length, null);
        if (n === 0) return B.concat(parts);
        parts.push(b.subarray(0, n));
      }
    }
    fs.readFileSync = function readFileSync(p, opts) {
      if (typeof p !== 'number') return old.readFileSync(p, opts);
      var enc = typeof opts === 'string' ? opts : opts && opts.encoding;
      var b = whole(p);
      return enc ? b.toString(enc) : b;
    };
    function put(p, data, opts, flag, plain) {
      var o = typeof opts === 'string' ? { encoding: opts } : opts || {};
      var f = o.flag === undefined ? flag : o.flag;
      if (typeof p !== 'number' && f === flag && (win || o.mode === undefined)) return plain(p, data, opts);
      var bytes = G.__aetoxToBytes(data, o.encoding || 'utf8');
      var fd = typeof p === 'number' ? p : fs.openSync(p, f, o.mode === undefined ? 0o666 : modeOf(o.mode));
      try {
        for (var at = 0; at < bytes.length; ) at += fs.writeSync(fd, bytes, at, bytes.length - at, null);
      } finally {
        if (typeof p !== 'number') fs.closeSync(fd);
      }
    }
    fs.writeFileSync = function writeFileSync(p, data, opts) {
      put(p, data, opts, 'w', old.writeFileSync);
    };
    fs.appendFileSync = function appendFileSync(p, data, opts) {
      put(p, data, opts, 'a', old.appendFileSync);
    };
    fs.writevSync = function writevSync(fd, views, position) {
      var n = 0;
      views.forEach(function (v) {
        n += fs.writeSync(fd, v, 0, v.byteLength, typeof position === 'number' ? position + n : null);
      });
      return n;
    };
    fs.readvSync = function readvSync(fd, views, position) {
      var n = 0;
      for (var i = 0; i < views.length; i++) {
        var got = fs.readSync(fd, views[i], 0, views[i].byteLength, typeof position === 'number' ? position + n : null);
        n += got;
        if (got < views[i].byteLength) break;
      }
      return n;
    };
    fs.truncateSync = function truncateSync(p, len) {
      var fd = fs.openSync(p, 'r+');
      try {
        fs.ftruncateSync(fd, len || 0);
      } finally {
        fs.closeSync(fd);
      }
    };

    // ---- names
    function modeOf(m) {
      return typeof m === 'string' ? parseInt(m, 8) : Number(m);
    }
    function when(t) {
      if (t instanceof Date) return t.getTime();
      return Number(t) * 1000;
    }
    fs.realpathSync = function realpathSync(p, opts) {
      return encoded(op('realpath', toPath(p)), opts);
    };
    fs.realpathSync.native = fs.realpathSync;
    function encoded(s, opts) {
      var enc = typeof opts === 'string' ? opts : opts && opts.encoding;
      return enc === 'buffer' ? B.from(s) : s;
    }
    fs.readlinkSync = function readlinkSync(p, opts) {
      var to = op('readlink', toPath(p));
      return encoded(to, opts);
    };
    fs.symlinkSync = function symlinkSync(target, p, type) {
      op('symlink', toPath(target), toPath(p), type || '');
    };
    fs.linkSync = function linkSync(a, b) {
      op('link', toPath(a), toPath(b));
    };
    fs.chmodSync = function chmodSync(p, mode) {
      op('chmod', toPath(p), modeOf(mode));
    };
    fs.utimesSync = function utimesSync(p, atime, mtime) {
      op('utimes', toPath(p), when(atime), when(mtime));
    };
    fs.lutimesSync = fs.utimesSync;
    if (win) {
      // What node does there: a file has no such owner.
      fs.chownSync = fs.lchownSync = function () {};
    }
    fs.copyFileSync = function copyFileSync(a, b, mode) {
      op('copy', toPath(a), toPath(b), ((mode || 0) & 1) === 1);
    };
    fs.accessSync = function accessSync(p, mode) {
      p = toPath(p);
      if (!N.exists(p)) throw fail('ENOENT', 'access', p);
      if ((mode & 2) === 2 && (JSON.parse(N.stat(p)).mode & 0o222) === 0) throw fail('EPERM', 'access', p);
    };
    fs.mkdirSync = function mkdirSync(p, opts) {
      p = toPath(p);
      if (!opts || !opts.recursive) return old.mkdirSync(p, opts);
      var first;
      for (var at = pathMod.resolve(p); !N.exists(at); at = pathMod.dirname(at)) {
        first = at;
        if (pathMod.dirname(at) === at) break;
      }
      old.mkdirSync(p, opts);
      return first;
    };
    fs.mkdtempSync = function mkdtempSync(prefix, opts) {
      prefix = toPath(prefix);
      var abc = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
      for (var tries = 0; ; tries++) {
        var name = prefix;
        for (var i = 0; i < 6; i++) name += abc[Math.floor(Math.random() * abc.length)];
        try {
          old.mkdirSync(name);
          return encoded(name, opts);
        } catch (e) {
          if (e.code !== 'EEXIST' || tries > 50) throw e;
        }
      }
    };
    fs.unlinkSync = function unlinkSync(p) {
      p = toPath(p);
      if (kindOf(p) === 'dir') throw fail(win ? 'EPERM' : 'EISDIR', 'unlink', p);
      N.rm(p, false, false);
    };
    fs.rmdirSync = function rmdirSync(p, opts) {
      p = toPath(p);
      if (opts && opts.recursive) return void N.rm(p, true, false);
      op('rmdir', p);
    };
    fs.rmSync = function rmSync(p, opts) {
      p = toPath(p);
      var kind = kindOf(p);
      if (kind === '') {
        if (opts && opts.force && !N.exists(p)) return;
        throw fail('ENOENT', 'lstat', p);
      }
      if (kind === 'dir' && !(opts && opts.recursive)) {
        throw named('ERR_FS_EISDIR', 'Path is a directory: rm returned EISDIR (is a directory) ' + p);
      }
      N.rm(p, !!(opts && opts.recursive), false);
    };
    fs.readdirSync = function readdirSync(p, opts) {
      var o = typeof opts === 'string' ? { encoding: opts } : opts || {};
      p = toPath(p);
      var out;
      if (!o.recursive) {
        out = old.readdirSync(p, o);
      } else {
        out = [];
        var queue = [''];
        while (queue.length) {
          var rel = queue.shift();
          var dir = rel === '' ? p : pathMod.join(p, rel);
          old.readdirSync(dir, { withFileTypes: true }).forEach(function (d) {
            var at = rel === '' ? d.name : pathMod.join(rel, d.name);
            out.push(o.withFileTypes ? d : at);
            if (d.isDirectory()) queue.push(at);
          });
        }
      }
      return o.encoding === 'buffer' && !o.withFileTypes ? out.map(function (n) { return B.from(n); }) : out;
    };
    fs.cpSync = function cpSync(a, b, opts) {
      var o = opts || {};
      var walk = function (a, b) {
        if (o.filter && !o.filter(a, b)) return;
        var st = o.dereference ? fs.statSync(a) : fs.lstatSync(a);
        if (st.isDirectory()) {
          if (!o.recursive) throw named('ERR_FS_EISDIR', 'Recursive option not enabled, cannot copy a directory: ' + a);
          fs.mkdirSync(b, { recursive: true });
          old.readdirSync(a).forEach(function (n) {
            walk(pathMod.join(a, n), pathMod.join(b, n));
          });
          return;
        }
        if (kindOf(b) !== '') {
          if (o.force === false) {
            if (o.errorOnExist) throw named('ERR_FS_CP_EEXIST', 'Target already exists: cp returned EEXIST (' + b + ' already exists) ' + b);
            return;
          }
          if (st.isSymbolicLink()) fs.rmSync(b, { force: true });
        } else {
          fs.mkdirSync(pathMod.dirname(b), { recursive: true });
        }
        if (st.isSymbolicLink()) {
          var to = fs.readlinkSync(a);
          var dir = false;
          try {
            dir = fs.statSync(a).isDirectory();
          } catch (e) {
            /* it points at nothing, and so will the copy */
          }
          fs.symlinkSync(o.verbatimSymlinks ? to : pathMod.resolve(pathMod.dirname(a), to), b, win && dir ? 'junction' : dir ? 'dir' : 'file');
          return;
        }
        fs.copyFileSync(a, b, o.mode);
        if (o.preserveTimestamps) fs.utimesSync(b, st.atime, st.mtime);
      };
      a = pathMod.resolve(toPath(a));
      b = pathMod.resolve(toPath(b));
      var into = pathMod.relative(a, b);
      if (kindOf(a) === 'dir' && (into === '' || (into.slice(0, 2) !== '..' && !pathMod.isAbsolute(into)))) {
        throw named('ERR_FS_CP_EINVAL', 'Cannot copy ' + a + ' to a subdirectory of self ' + b);
      }
      walk(a, b);
    };
    if (win) {
      fs.statfsSync = function statfsSync(p, opts) {
        var n = JSON.parse(op('statfs', toPath(p)));
        var o = { type: 0, bsize: n[0], blocks: n[1], bfree: n[2], bavail: n[3], files: 0, ffree: 0 };
        if (opts && opts.bigint) for (var k in o) o[k] = BigInt(o[k]);
        return o;
      };
    }

    // ---- the callback and the promise of each
    var both = [
      'readFile', 'writeFile', 'appendFile', 'stat', 'lstat', 'access', 'mkdir', 'mkdtemp', 'readdir', 'rm', 'rmdir', 'unlink',
      'rename', 'copyFile', 'cp', 'realpath', 'readlink', 'symlink', 'link', 'chmod', 'utimes', 'lutimes', 'truncate',
    ];
    if (win) both.push('chown', 'lchown', 'statfs');
    var promises = fs.promises;
    both.forEach(function (name) {
      var sync = fs[name + 'Sync'];
      fs[name] = function () {
        var args = Array.prototype.slice.call(arguments);
        var cb = args.pop();
        defer(cb, sync, args);
      };
      Object.defineProperty(fs[name], 'name', { value: name });
      promises[name] = function () {
        var args = Array.prototype.slice.call(arguments);
        var opts = args[args.length - 1];
        var stop = opts && typeof opts === 'object' && opts.signal;
        if (args[0] instanceof fs.FileHandle) args[0] = args[0].fd;
        return Promise.resolve().then(function () {
          if (stop && stop.aborted) throw stop.reason;
          return sync.apply(null, args);
        });
      };
      Object.defineProperty(promises[name], 'name', { value: name });
    });
    fs.realpath.native = fs.realpath;
    ['readv', 'writev'].forEach(function (name) {
      var sync = fs[name + 'Sync'];
      fs[name] = function (fd, views, position, cb) {
        if (typeof position === 'function') {
          cb = position;
          position = null;
        }
        mustCb(cb, 'cb');
        queueMicrotask(function () {
          var n;
          try {
            n = sync(fd, views, position);
          } catch (e) {
            return cb(e);
          }
          cb(null, n, views);
        });
      };
    });
    promises.opendir = function (p, opts) {
      return Promise.resolve().then(function () {
        return fs.opendirSync(p, opts);
      });
    };
    promises.constants = fs.constants;
  })();

