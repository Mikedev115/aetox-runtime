  // ------------------------------------------------- child_process / zlib
  // child_process starts real processes behind the `run` grant. zlib still
  // links no compressor, so its entry points throw one named error and the
  // module stays importable — the same contract `tls` kept before rustls.
  // A package graph that imports either must not stop at "cannot resolve
  // node:child_process", which says nothing about what is actually missing.
  var CHILD_UNSUPPORTED =
    'AetoxUnsupported: fork() needs an IPC channel and a second runtime process; spawn and exec start a program and are available behind the run grant';
  var ZLIB_UNSUPPORTED =
    'AetoxUnsupported: zlib needs a compression codec, which this runtime does not link';

  var cpBuilt = null;
  function childProcessModule() {
    if (cpBuilt === null) built('child_process', (cpBuilt = makeChildProcess()));
    return cpBuilt;
  }
  function makeChildProcess() {
    var tables = netTable();
    var stream = streamModule();

    function ChildProcess() {
      if (!(this instanceof ChildProcess)) return new ChildProcess();
      EE.call(this);
      this.pid = undefined;
      this.exitCode = null;
      this.signalCode = null;
      this.killed = false;
      this.spawnfile = '';
      this.spawnargs = [];
      this.stdin = null;
      this.stdout = null;
      this.stderr = null;
      this._id = 0;
      this._closed = false;
      this._out = null;
      this._err = null;
      this._dropped = 0;
    }
    Object.setPrototypeOf(ChildProcess.prototype, EE.prototype);
    ChildProcess.prototype.constructor = ChildProcess;

    ChildProcess.prototype._ne = function (kind, data) {
      if (kind === 'spawn') {
        this.pid = parseInt(data, 10) || undefined;
        this.emit('spawn');
        return;
      }
      if (kind === 'stdout' || kind === 'stderr') {
        var s = kind === 'stdout' ? this._out : this._err;
        if (!s) return;
        // Nobody is reading: Node applies backpressure through a pause
        // channel this runtime does not have yet, so the ceiling is a drop
        // count the caller is told about on 'close' instead of an unbounded
        // heap. 4 MB is far past any real child's output between reads.
        //
        // The ceiling is what is still *buffered*, not a running total. A total
        // never comes down, so a child read faithfully from start to finish
        // still passed 4 MB of output in time and had every chunk after that
        // dropped for nobody — the esbuild service's reply to the 127th
        // transform, silently, which is a `vite build` waiting on a promise
        // until its timeout with the child sitting idle and nothing in flight.
        if (s.readableLength > 4 << 20) {
          this._dropped += data.length;
          return;
        }
        s.push(netBuf(s2b(data)));
        return;
      }
      if (kind === 'exit') {
        var code = parseInt(data, 10);
        this.exitCode = isNaN(code) ? null : code;
        this.emit('exit', this.exitCode, null);
        return;
      }
      if (kind === 'close') {
        if (this._closed) return;
        this._closed = true;
        delete tables.children[this._id];
        // 'close' is the last word: it waits for what was said on both pipes to be
        // read, and what nobody reads is let run out.
        var self = this;
        var open = 1;
        var shut = function () {
          if (--open === 0) self.emit('close', self.exitCode, null);
        };
        [this._out, this._err].forEach(function (s) {
          if (!s) return;
          s.push(null);
          if (s.closed) return;
          open++;
          s.once('close', shut);
          G.process.nextTick(function () {
            if (s.readable) s.resume();
          });
        });
        if (this._dropped) {
          this.emit(
            'warning',
            new Error('child_process dropped ' + this._dropped + ' bytes of output: no reader')
          );
        }
        shut();
        return;
      }
      if (kind === 'error') {
        var err = new Error(data);
        if (data.indexOf('denied:') === 0) err.code = 'ERR_ACCESS_DENIED';
        else if (data.indexOf('ENOENT') >= 0) err.code = 'ENOENT';
        this.emit('error', err);
        this.emit('close', null, null);
        return;
      }
    };

    ChildProcess.prototype.kill = function () {
      this.killed = true;
      if (this._id) N.killProcess(this._id);
      return true;
    };
    // `unref()` is what lets a program that started a helper exit without
    // waiting for it — esbuild's JS does exactly this on its service child
    // (`child.unref(); child.stdout.unref()`), and a `vite build` that never
    // exits has already written its bundle and is being held open by a pipe.
    ChildProcess.prototype.ref = function () {
      if (this._id) N.childRef(this._id, true);
      return this;
    };
    ChildProcess.prototype.unref = function () {
      if (this._id) N.childRef(this._id, false);
      return this;
    };
    ChildProcess.prototype.send = function () {
      throw new Error(CHILD_UNSUPPORTED);
    };
    ChildProcess.prototype.disconnect = function () {};

    function normalize(command, args, opts) {
      if (typeof args === 'function') {
        opts = args;
        args = [];
      } else if (!Array.isArray(args)) {
        opts = args;
        args = [];
      }
      var list = [];
      if (args) {
        for (var i = 0; i < args.length; i++) list.push(String(args[i]));
      }
      return {command: String(command), args: list, opts: opts || {}};
    }

    function envPairs(env) {
      if (!env) return null;
      var out = [];
      for (var k in env) {
        if (env[k] === undefined || env[k] === null) continue;
        out.push([String(k), String(env[k])]);
      }
      return out;
    }

    function optsJson(o) {
      return JSON.stringify({cwd: o.cwd || null, env: envPairs(o.env)});
    }

    function shellOf(command) {
      // Node runs exec() through the platform shell. On Windows that is
      // cmd.exe, so `cmd` is the name its run grant has to carry.
      if (process.platform === 'win32') return ['cmd.exe', '/d', '/s', '/c', command];
      return ['/bin/sh', '-c', command];
    }

    // What Node says of a command line that the system finds too long.
    function tooLong(syscall, errno) {
      var code = errno === -7 ? 'E2BIG' : 'ENAMETOOLONG';
      var err = new Error(syscall + ' ' + code);
      err.errno = errno;
      err.code = code;
      err.syscall = syscall;
      return err;
    }

    function spawn(command, args, opts) {
      var n = normalize(command, args, opts);
      var o = n.opts;
      var cp = new ChildProcess();
      cp._pending = 0; // kept: `_ne` measures `readableLength` instead
      cp.spawnfile = n.command;
      cp.spawnargs = [n.command].concat(n.args);
      var quiet = o.stdio === 'ignore' || o.stdio === null;
      cp._out = new stream.Readable({highWaterMark: 1 << 20, read: function () {}});
      cp._err = new stream.Readable({highWaterMark: 1 << 20, read: function () {}});
      if (!quiet) {
        cp.stdout = cp._out;
        cp.stderr = cp._err;
        cp.stdin = new stream.Writable({
          write: function (chunk, enc, cb) {
            if (cp._id) N.netWrite(cp._id, toBytesOf(chunk, enc));
            cb();
          },
          final: function (cb) {
            // Closing stdin is the child's EOF; without this a child that
            // reads to the end waits forever and the job hits its timeout.
            if (cp._id) N.netEnd(cp._id);
            cb();
          },
        });      } else {
        // Still drained: a piped child with nobody reading would block on a
        // full pipe, which looks like a hang rather than an ignored stream.
        cp._out.resume();
        cp._err.resume();
      }
      var id = N.spawnProcess(n.command, JSON.stringify(n.args), optsJson(o));
      if (id < 0) throw tooLong('spawn', id);
      cp._id = id;
      tables.children[cp._id] = cp;
      return cp;
    }

    function decoded(buf, enc) {
      return enc === null || enc === undefined ? buf : buf.toString(enc || 'utf8');
    }

    function spawnSync(command, args, opts) {
      var n = normalize(command, args, opts);
      var o = n.opts;
      var res = JSON.parse(N.spawnProcessSync(n.command, JSON.stringify(n.args), optsJson(o)));
      var out = {pid: 0, status: null, signal: null, stdout: null, stderr: null, output: []};
      if (res.denied) {
        var denied = new Error(res.denied);
        denied.code = 'ERR_ACCESS_DENIED';
        out.error = denied;
        return out;
      }
      if (res.error) {
        var failed = res.errno ? tooLong('spawnSync ' + n.command, res.errno) : new Error(res.error);
        failed.code = res.code;
        if (res.errno) {
          failed.path = n.command;
          failed.spawnargs = n.args;
        }
        out.error = failed;
        return out;
      }
      out.status = res.status === null ? null : res.status;
      out.stdout = decoded(netBuf(s2b(res.stdout)), o.encoding);
      out.stderr = decoded(netBuf(s2b(res.stderr)), o.encoding);
      out.output = [null, out.stdout, out.stderr];
      return out;
    }

    // exec/execFile: collect both pipes, then one callback. Node's default
    // encoding here is utf8, so stdout arrives as a string unless the caller
    // asked for a Buffer.
    function collect(cp, o, cb) {
      var out = [];
      var err = [];
      var size = 0;
      var limit = typeof o.maxBuffer === 'number' ? o.maxBuffer : 1024 * 1024;
      var done = false;
      function finish(code, spawnErr) {
        if (done) return;
        done = true;
        var so = Buffer.concat(out);
        var se = Buffer.concat(err);
        var enc = o.encoding === undefined ? 'utf8' : o.encoding;
        var text = decoded(so, enc);
        var etext = decoded(se, enc);
        if (spawnErr) {
          if (typeof cb === 'function') cb(spawnErr, text, etext);
          return;
        }
        if (code !== 0) {
          var e = new Error('Command failed: ' + cp.spawnargs.join(' ') + '\n' + se.toString());
          e.code = code;
          e.killed = false;
          e.signal = null;
          e.cmd = cp.spawnargs.join(' ');
          if (typeof cb === 'function') cb(e, text, etext);
          return;
        }
        if (typeof cb === 'function') cb(null, text, etext);
      }
      cp.on('error', function (e) {
        if (!done) {
          done = true;
          if (typeof cb === 'function') cb(e, '', '');
        }
      });
      if (cp.stdout) {
        cp.stdout.on('data', function (c) {
          size += c.length;
          if (size > limit) {
            cp.kill();
            return;
          }
          out.push(c);
        });
      }
      if (cp.stderr) {
        cp.stderr.on('data', function (c) {
          size += c.length;
          if (size > limit) {
            cp.kill();
            return;
          }
          err.push(c);
        });
      }
      cp.on('close', function (code) {
        finish(code);
      });
    }

    function exec(command, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      var sh = shellOf(String(command));
      var cp = spawn(sh[0], sh.slice(1), opts || {});
      collect(cp, opts || {}, cb);
      return cp;
    }

    function execFile(file, args, opts, cb) {
      if (typeof args === 'function') {
        cb = args;
        args = [];
        opts = {};
      } else if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      var cp = spawn(file, args || [], opts || {});
      collect(cp, opts || {}, cb);
      return cp;
    }

    function finishSync(res, o, label) {
      if (res.error) throw res.error;
      var enc = o.encoding === undefined ? null : o.encoding;
      var out = decoded(res.stdout, enc);
      if (res.status !== 0) {
        var e = new Error('Command failed: ' + label + '\n' + res.stderr.toString());
        e.status = res.status;
        e.signal = null;
        e.stdout = out;
        e.stderr = decoded(res.stderr, enc);
        throw e;
      }
      return out;
    }

    function execSync(command, opts) {
      opts = opts || {};
      var sh = shellOf(String(command));
      return finishSync(spawnSync(sh[0], sh.slice(1), opts), opts, String(command));
    }

    function execFileSync(file, args, opts) {
      if (!Array.isArray(args)) {
        opts = args;
        args = [];
      }
      opts = opts || {};
      return finishSync(spawnSync(file, args || [], opts), opts, String(file));
    }

    function fork() {
      throw unsupportedError('node:child_process#fork', 'unimplemented:node:child_process#fork');
    }

    return {
      spawn: spawn,
      spawnSync: spawnSync,
      exec: exec,
      execSync: execSync,
      execFile: execFile,
      execFileSync: execFileSync,
      fork: fork,
      ChildProcess: ChildProcess,
    };
  }

