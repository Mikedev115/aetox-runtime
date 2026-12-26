  // ------------------------------------------------------------ fs, async
  // Deno's ext/node/polyfills/fs.ts and Bun's src/js/node/fs.ts both keep one
  // implementation and put the other form on top of it: Deno writes the
  // callback form over its ops and builds promises with `new Promise`;
  // Bun keeps the promise form and routes callbacks through it. This is
  // Deno's shape with the sync natives under it — correct behaviour, but the
  // call blocks the job's thread for its duration, which real async ops would
  // not. That is the difference to close when the host grows an IO thread.
  // The fs object lives in the prelude's scope; this script reaches it the
  // same way the ESM stubs do, through the guarded builtin, and the path rule
  // through the one copy the prelude published.
  var fs = G.__aetoxBuiltins.fs;
  var toPath = G.__aetoxToPath;

  function defer(cb, fn, args) {
    if (typeof cb !== 'function') {
      throw new TypeError('The "cb" argument must be of type function. Received ' + typeof cb);
    }
    queueMicrotask(function () {
      var out;
      try {
        out = fn.apply(null, args);
      } catch (e) {
        cb(e);
        return;
      }
      cb(null, out);
    });
  }

  function promisifyCb(fn) {
    return function () {
      var self = this;
      var args = Array.prototype.slice.call(arguments);
      return new Promise(function (resolve, reject) {
        args.push(function (err, v) {
          if (err) reject(err);
          else resolve(v);
        });
        fn.apply(self, args);
      });
    };
  }

  fs.copyFileSync = function (src, dest) {
    fs.writeFileSync(dest, fs.readFileSync(src));
  };
  fs.accessSync = function (p) {
    if (!N.exists(toPath(p))) {
      var e = new Error("ENOENT: no such file or directory, access '" + toPath(p) + "'");
      e.code = 'ENOENT';
      throw e;
    }
  };
  fs.readlinkSync = function (p) {
    // No lstat-style link target is exposed by the host; a package that reads
    // one gets its own path, which is what a non-link returns.
    return toPath(p);
  };

  fs.readFile = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      return fs.readFileSync(p, opts);
    }, []);
  };
  fs.writeFile = function (p, data, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.writeFileSync(p, data, opts);
    }, []);
  };
  fs.appendFile = function (p, data, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.appendFileSync(p, data, opts);
    }, []);
  };
  fs.readdir = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      return fs.readdirSync(p, opts);
    }, []);
  };
  fs.stat = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
    }
    defer(cb, function () {
      return fs.statSync(p);
    }, []);
  };
  fs.lstat = fs.stat;
  fs.mkdir = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.mkdirSync(p, opts);
    }, []);
  };
  fs.rm = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.rmSync(p, opts);
    }, []);
  };
  fs.unlink = function (p, cb) {
    defer(cb, function () {
      fs.unlinkSync(p);
    }, []);
  };
  fs.rename = function (a, b, cb) {
    defer(cb, function () {
      fs.renameSync(a, b);
    }, []);
  };
  fs.copyFile = function (a, b, cb) {
    defer(cb, function () {
      fs.copyFileSync(a, b);
    }, []);
  };
  fs.access = function (p, cb) {
    defer(cb, function () {
      fs.accessSync(p);
    }, []);
  };
  fs.realpath = function (p, cb) {
    defer(cb, function () {
      return fs.realpathSync(p);
    }, []);
  };
  fs.exists = function (p, cb) {
    if (typeof cb !== 'function') throw new TypeError('The "cb" argument must be of type function');
    queueMicrotask(function () {
      cb(fs.existsSync(p));
    });
  };


  // ------------------------------------------------- file descriptors, async
  // `open`, `read`, `write`, `close` and `fstat` are the calls Node runs on
  // libuv's pool, and the reason it has a pool: a 5 MB read is 80 blocking
  // syscalls, and running them on the job's thread is a job that does nothing
  // else for the length of the file. The host gives each one a thread of its
  // own (`native.rs` fsOpenAsync and the four beside it) and posts the answer
  // on the io queue, which `__aetoxIoEvent` drains in the event loop — the same
  // boundary `net.js` draws for a socket, for the same reason.
  //
  // An fd is the capability the rest of the family works from: the grant is
  // checked once, at open, on the real path, and a later read cannot reach
  // outside the file that grant admitted.
  var ioT = null;
  function ioTable() {
    if (ioT === null) ioT = Object.create(null);
    return ioT;
  }
  // errno values, as Node reports them. A caller that branches on `err.errno`
  // rather than on the code (a few do) gets the same number it gets from node.
  var ERRNO = {
    EPERM: -4048, ENOENT: -4058, EIO: -4094, EBADF: -4083, EEXIST: -4075,
    ENOTDIR: -4059, EISDIR: -4068, EINVAL: -4071, ENOSPC: -4055,
    EACCES: -4092, EMFILE: -4066,
  };
  // code\0syscall\0path\0message — the four fields the host queues for an fs
  // error. One string, because that is what the queue carries.
  function ioError(data) {
    var f = String(data).split('\u0000');
    var e = new Error(f[3] || f[0] || 'fs error');
    e.code = f[0];
    if (ERRNO[f[0]] !== undefined) e.errno = ERRNO[f[0]];
    if (f[1]) e.syscall = f[1];
    if (f[2]) e.path = f[2];
    return e;
  }
  // The one function the host calls for a finished file operation.
  G.__aetoxIoEvent = function (id, kind, data) {
    var t = ioTable();
    var e = t[id];
    if (!e) return;
    delete t[id];
    if (kind === 'error') {
      e.cb(ioError(data));
      return;
    }
    e.cb(null, kind, data);
  };
  // Every operation still in flight, as the host's "nothing settling" report
  // prints it: what it is, when it started, and how long ago. A job that waits
  // forever says which file it is waiting for, not just that it is waiting.
  G.__aetoxIoPending = function () {
    var t = ioTable();
    var now = Date.now();
    var out = [];
    for (var k in t) {
      var e = t[k];
      out.push('      ' + (e.label || '(unlabelled)') + ' (' + (now - e.t) + ' ms)');
    }
    return out.join('\n');
  };
  function ioStart(native, args, cb, label) {
    var id = native.apply(null, args);
    ioTable()[id] = { cb: cb, label: label || '', t: Date.now() };
    return id;
  }
  function ioBytes(s) {
    var u = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) u[i] = s.charCodeAt(i) & 0xff;
    return u;
  }
  function ioBuf(u8) {
    return G.__aetoxSetBuf ? G.__aetoxSetBuf(u8) : u8;
  }
  function ioLatin1(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i += 8192) {
      s += String.fromCharCode.apply(null, u8.subarray(i, i + 8192));
    }
    return s;
  }
  function mustCb(cb, what) {
    if (typeof cb !== 'function') {
      throw new TypeError('The "' + what + '" argument must be of type function. Received ' + typeof cb);
    }
  }
  // A stat built here rather than in the prelude: that script has its own
  // scope. `fs.Stats.prototype` is the prelude's, so `isFile()` and
  // `instanceof fs.Stats` answer exactly as they do for `fs.statSync`.
  function ioStat(o) {
    var s = {
      size: o.size,
      mode: o.mode,
      mtimeMs: o.mtime,
      atimeMs: o.mtime,
      ctimeMs: o.mtime,
      birthtimeMs: o.mtime,
      mtime: new Date(o.mtime),
      atime: new Date(o.mtime),
      ctime: new Date(o.mtime),
      birthtime: new Date(o.mtime),
      __t: o.type,
    };
    Object.setPrototypeOf(s, fs.Stats ? fs.Stats.prototype : Object.prototype);
    return s;
  }
  function viewOf(buffer, offset, length) {
    if (buffer instanceof ArrayBuffer) return new Uint8Array(buffer, offset || 0, length);
    return new Uint8Array(buffer.buffer, buffer.byteOffset + (offset || 0), length);
  }

  // ---- the sync half ------------------------------------------------------
  fs.openSync = function (p, flags, mode) {
    return N.fsOpenSync(toPath(p), G.__aetoxOpenFlag(flags), mode | 0);
  };
  fs.readSync = function (fd, buffer, offset, length, position) {
    var off = offset || 0;
    var len = length === undefined ? buffer.byteLength - off : length;
    var pos = position === null || position === undefined ? -1 : position;
    // The sync native answers an ArrayBuffer; the async one answers a latin1
    // string on the queue, and `ioBytes` is only for the second.
    var bytes = new Uint8Array(N.fsReadSync(fd, len, pos));
    var view = viewOf(buffer, off, len);
    view.set(bytes.subarray(0, Math.min(bytes.length, len)));
    return Math.min(bytes.length, len);
  };
  fs.writeSync = function (fd, data, a, b, c) {
    if (typeof data === 'string') {
      var pos = typeof a === 'number' ? a : -1;
      var enc = typeof a === 'string' ? a : typeof b === 'string' ? b : 'utf8';
      return N.fsWriteSync(fd, ioLatin1(G.__aetoxToBytes(data, enc)), pos);
    }
    var offset = typeof a === 'number' ? a : 0;
    var length = typeof b === 'number' ? b : data.byteLength - offset;
    var position = typeof c === 'number' ? c : -1;
    var view = viewOf(data, offset, length);
    return N.fsWriteSync(fd, ioLatin1(view.subarray(0, length)), position);
  };
  fs.closeSync = function (fd) {
    N.fsCloseSync(fd);
  };
  fs.fstatSync = function (fd) {
    return ioStat(JSON.parse(N.fsFstatSync(fd)));
  };

  // ---- the callback half --------------------------------------------------
  fs.open = function (p, flags, mode, cb) {
    if (typeof flags === 'function') {
      cb = flags;
      flags = 'r';
      mode = 0o666;
    } else if (typeof mode === 'function') {
      cb = mode;
      mode = 0o666;
    }
    mustCb(cb, 'cb');
    var openPath = toPath(p);
    ioStart(N.fsOpenAsync, [openPath, G.__aetoxOpenFlag(flags), mode | 0], function (err, kind, data) {
      if (err) return cb(err);
      cb(null, parseInt(data, 10));
    }, 'fs.open ' + openPath);
  };
  fs.read = function (fd, buffer, offset, length, position, cb) {
    if (typeof offset === 'function') {
      cb = offset;
      offset = 0;
      length = buffer.byteLength;
      position = null;
    } else if (typeof length === 'function') {
      cb = length;
      length = buffer.byteLength - (offset || 0);
      position = null;
    } else if (typeof position === 'function') {
      cb = position;
      position = null;
    }
    mustCb(cb, 'cb');
    var off = offset || 0;
    var len = length === undefined || length === null ? buffer.byteLength - off : length;
    var pos = position === null || position === undefined ? -1 : position;
    ioStart(N.fsReadAsync, [fd, len, pos], function (err, kind, data) {
      if (err) return cb(err);
      var bytes = ioBytes(data);
      var n = Math.min(bytes.length, len);
      viewOf(buffer, off, len).set(bytes.subarray(0, n));
      cb(null, n, buffer);
    }, 'fs.read fd ' + fd + ' ' + len + ' B');
  };
  fs.write = function (fd, data, a, b, c, d) {
    var cb = null;
    var position = -1;
    var bytes = null;
    var text = null;
    if (typeof data === 'string') {
      var enc = 'utf8';
      text = data;
      if (typeof a === 'function') cb = a;
      else if (typeof a === 'number' || a === null) {
        position = a === null ? -1 : a;
        if (typeof b === 'function') cb = b;
        else {
          enc = b || 'utf8';
          cb = c;
        }
      } else {
        enc = a || 'utf8';
        cb = b;
      }
      bytes = G.__aetoxToBytes(data, enc);
    } else {
      var offset = 0;
      var length = data.byteLength;
      if (typeof a === 'function') cb = a;
      else if (typeof a === 'number') {
        offset = a;
        if (typeof b === 'function') {
          cb = b;
          length = data.byteLength - offset;
        } else if (typeof b === 'number') {
          length = b;
          if (typeof c === 'function') cb = c;
          else {
            position = c === null || c === undefined ? -1 : c;
            cb = d;
          }
        }
      } else {
        cb = a;
      }
      bytes = viewOf(data, offset, length).subarray(0, length);
    }
    mustCb(cb, 'cb');
    ioStart(N.fsWriteAsync, [fd, ioLatin1(bytes), position], function (err, kind, data2) {
      if (err) return cb(err);
      cb(null, parseInt(data2, 10) || 0, text === null ? undefined : text);
    }, 'fs.write fd ' + fd + ' ' + bytes.length + ' B');
  };
  fs.close = function (fd, cb) {
    mustCb(cb, 'cb');
    ioStart(N.fsCloseAsync, [fd], function (err) {
      cb(err || null);
    }, 'fs.close fd ' + fd);
  };
  fs.fstat = function (fd, opts, cb) {
    if (typeof opts === 'function') cb = opts;
    mustCb(cb, 'cb');
    ioStart(N.fsFstatAsync, [fd], function (err, kind, data) {
      if (err) return cb(err);
      cb(null, ioStat(JSON.parse(data)));
    }, 'fs.fstat fd ' + fd);
  };

  // ---- file handles -------------------------------------------------------
  // What `fs.promises.open` resolves to. Node's FileHandle is the promise
  // face of the same fd, so every method here is the callback call above
  // wrapped, not a second implementation of reading a file.
  function joinBytes(parts, total) {
    var out = new Uint8Array(total);
    var at = 0;
    for (var i = 0; i < parts.length; i++) {
      out.set(parts[i], at);
      at += parts[i].length;
    }
    return ioBuf(out);
  }

  function FileHandle(fd, path, flags) {
    this.fd = fd;
    this.path = path;
    this.flags = flags;
  }
  FileHandle.prototype.read = function (buffer, offset, length, position) {
    var self = this;
    var off = offset || 0;
    var len = length === undefined || length === null ? buffer.byteLength - off : length;
    return new Promise(function (resolve, reject) {
      fs.read(self.fd, buffer, off, len, position, function (err, n, buf) {
        if (err) reject(err);
        else resolve({ bytesRead: n, buffer: buf });
      });
    });
  };
  FileHandle.prototype.write = function (data, a, b, c) {
    var self = this;
    var args = [self.fd, data];
    for (var i = 1; i < arguments.length; i++) args.push(arguments[i]);
    return new Promise(function (resolve, reject) {
      args.push(function (err, n, sent) {
        if (err) {
          reject(err);
          return;
        }
        var res = { bytesWritten: n, buffer: typeof data === 'string' ? undefined : sent || data };
        if (typeof data === 'string') res.buffer = data;
        resolve(res);
      });
      fs.write.apply(fs, args);
    });
  };
  FileHandle.prototype.readFile = function (opts) {
    var self = this;
    var enc = typeof opts === 'string' ? opts : opts && opts.encoding;
    return new Promise(function (resolve, reject) {
      var parts = [];
      var total = 0;
      function step() {
        var buf = ioBuf(new Uint8Array(65536));
        fs.read(self.fd, buf, 0, buf.length, null, function (err, n) {
          if (err) {
            reject(err);
            return;
          }
          if (n === 0) {
            var all = joinBytes(parts, total);
            resolve(enc ? all.toString(enc) : all);
            return;
          }
          parts.push(new Uint8Array(buf.subarray(0, n)));
          total += n;
          step();
        });
      }
      step();
    });
  };
  FileHandle.prototype.writeFile = function (data, opts) {
    var self = this;
    var enc = typeof opts === 'string' ? opts : opts && opts.encoding;
    var buf = typeof data === 'string' ? G.__aetoxToBytes(data, enc || 'utf8') : data;
    return this.write(buf, 0, buf.byteLength, null).then(function () {});
  };
  FileHandle.prototype.appendFile = function (data, opts) {
    var self = this;
    var enc = typeof opts === 'string' ? opts : opts && opts.encoding;
    var buf = typeof data === 'string' ? G.__aetoxToBytes(data, enc || 'utf8') : data;
    return new Promise(function (resolve, reject) {
      fs.write(self.fd, buf, 0, buf.byteLength, null, function (err) {
        if (err) reject(err);
        else resolve();
      });
    });
  };
  FileHandle.prototype.stat = function () {
    var self = this;
    return new Promise(function (resolve, reject) {
      fs.fstat(self.fd, function (err, st) {
        if (err) reject(err);
        else resolve(st);
      });
    });
  };
  FileHandle.prototype.sync = function () {
    // The host has no fsync on an fd; a job that asks gets a resolved promise
    // rather than a throw, because the data is written through by the call
    // that wrote it.
    return Promise.resolve();
  };
  FileHandle.prototype.datasync = FileHandle.prototype.sync;
  FileHandle.prototype.close = function () {
    var self = this;
    if (this.fd === null) return Promise.resolve();
    var fd = this.fd;
    this.fd = null;
    return new Promise(function (resolve, reject) {
      fs.close(fd, function (err) {
        if (err) reject(err);
        else resolve();
      });
    });
  };
  FileHandle.prototype.createReadStream = function (opts) {
    var o = {};
    for (var k in opts || {}) o[k] = opts[k];
    o.fd = this.fd;
    o.autoClose = o.autoClose === undefined ? false : o.autoClose;
    var C = readStreamClass();
    return new C(this.path, o);
  };
  FileHandle.prototype.createWriteStream = function (opts) {
    var o = {};
    for (var k in opts || {}) o[k] = opts[k];
    o.fd = this.fd;
    o.autoClose = o.autoClose === undefined ? false : o.autoClose;
    var C = writeStreamClass();
    return new C(this.path, o);
  };
  if (typeof Symbol.asyncDispose === 'symbol') {
    FileHandle.prototype[Symbol.asyncDispose] = function () {
      return this.close();
    };
  }
  fs.FileHandle = FileHandle;

  // ---- fs.promises --------------------------------------------------------
  // `fs-watch.js` loads after this fragment and *assigns* `fs.promises`, so a
  // value set here would be replaced one file later. The names this fragment
  // owns — `open` and the handle it resolves to — have to end up on that same
  // object, because the ESM stub for `node:fs/promises` hands out the object
  // and not a copy. A setter is the seam: the assignment lands here, the object
  // is completed, and the property becomes the plain value the rest of the
  // prelude expects.
  function fillPromises(p) {
    p.open = function (path, flags, mode) {
      return new Promise(function (resolve, reject) {
        fs.open(path, flags, mode, function (err, fd) {
          if (err) {
            reject(err);
            return;
          }
          resolve(new FileHandle(fd, toPath(path), flags || 'r'));
        });
      });
    };
    if (p.constants === undefined) p.constants = fs.constants;
  }
  var promisesRef = null;
  Object.defineProperty(fs, 'promises', {
    configurable: true,
    enumerable: true,
    get: function () {
      return promisesRef;
    },
    set: function (v) {
      promisesRef = v;
      if (v && typeof v === 'object') {
        try {
          fillPromises(v);
        } catch (e) {
          /* a partial promises object is still better than none */
        }
      }
      Object.defineProperty(fs, 'promises', {
        value: v,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    },
  });

  // The open of a stream. `fs.open` throws for a flag that is no flag; a stream
  // says so as it says every other failed open, through its 'error' event.
  function openForStream(stream, cb) {
    try {
      fs.open(stream.path, stream.flags, stream.mode, cb);
    } catch (e) {
      queueMicrotask(function () {
        cb(e);
      });
    }
  }

  // ---- createReadStream / createWriteStream -------------------------------
  // Node's two streams, built on the classes `stream.js` already has: a
  // ReadStream is a Readable whose `_read` asks the fd for the next chunk, and
  // a WriteStream is a Writable whose `_write` hands the chunk to the fd. No
  // new stream core — the pipe, the backpressure and the pipeline that connect
  // them are the ones every other stream in this runtime uses.
  //
  // Built on first use, like `stream` itself: the floor corpus imports `fs`
  // without ever streaming a file, and this is two constructors and their
  // method tables.
  var rsClass = null;
  function readStreamClass() {
    if (rsClass !== null) return rsClass;
    var Readable = streamModule().Readable;

    function ReadStream(p, opts) {
      opts = opts || {};
      var self = this;
      Readable.call(this, {
        highWaterMark: opts.highWaterMark || 64 * 1024,
        encoding: opts.encoding || null,
        read: function () {
          self.__readMore();
        },
        destroy: function (err, cb) {
          self.__shut(err, true);
          if (typeof cb === 'function') cb(err || null);
        },
      });
      this.path = p === undefined || p === null ? undefined : toPath(p);
      this.fd = opts.fd === undefined || opts.fd === null ? null : opts.fd;
      this.flags = opts.flags || 'r';
      this.mode = opts.mode === undefined ? 0o666 : opts.mode;
      this.start = opts.start === undefined ? 0 : opts.start;
      this.end = opts.end === undefined ? Infinity : opts.end;
      this.pos = this.start;
      this.bytesRead = 0;
      this.autoClose = opts.autoClose !== false;
      this.pending = false;
      this._reading = false;
      this._done = false;
      this._closed = false;
      this._opening = false;
      if (opts.encoding) this.setEncoding(opts.encoding);
      if (this.fd === null) this.__openStream();
    }
    Object.setPrototypeOf(ReadStream.prototype, Readable.prototype);
    ReadStream.prototype.constructor = ReadStream;

    ReadStream.prototype.__openStream = function () {
      var self = this;
      if (this.fd !== null || this._closed) return;
      this._opening = true;
      openForStream(this, function (err, fd) {
        self._opening = false;
        if (self._closed) {
          // Destroyed while the open was in flight: the fd it produced has
          // nobody to read it, so it closes here rather than leaking.
          if (!err) fs.close(fd, function () {});
          return;
        }
        if (err) {
          self.destroy(err);
          return;
        }
        self.fd = fd;
        if (self.pending) {
          self.pending = false;
          self.__readMore();
        }
        self.emit('open', fd);
        self.emit('ready');
      });
    };

    ReadStream.prototype.__readMore = function () {
      var self = this;
      if (this._reading || this._done || this._readableState.destroyed) return;
      if (this.fd === null) {
        this.pending = true;
        return;
      }
      var want = this._readableState.highWaterMark;
      if (this.end !== Infinity && this.end !== null) {
        var left = this.end - this.pos + 1;
        if (left < want) want = left;
      }
      if (want <= 0) {
        this.__finishNow();
        return;
      }
      this._reading = true;
      var buf = ioBuf(new Uint8Array(want));
      fs.read(this.fd, buf, 0, want, this.pos, function (err, n) {
        self._reading = false;
        if (err) {
          self.destroy(err);
          return;
        }
        if (n === 0) {
          self.__finishNow();
          return;
        }
        self.pos += n;
        self.bytesRead += n;
        self.push(n === buf.length ? buf : buf.subarray(0, n));
      });
    };

    ReadStream.prototype.__finishNow = function () {
      if (this._done) return;
      this._done = true;
      this.push(null);
      if (this.autoClose) this.__shut(null, false);
    };

    ReadStream.prototype.__shut = function (err, fromDestroy) {
      var self = this;
      if (this._closed) return;
      this._closed = true;
      var fd = this.fd;
      this.fd = null;
      function after() {
        if (!fromDestroy) queueMicrotask(function () {
          self.emit('close');
        });
      }
      if (fd !== null && fd !== undefined) {
        fs.close(fd, function () {
          after();
        });
      } else {
        after();
      }
    };
    ReadStream.prototype.close = function (cb) {
      var self = this;
      this.__shut(null, false);
      if (typeof cb === 'function') this.once('close', cb);
      return this;
    };
    ReadStream.prototype.open = function () {
      this.__openStream();
      return this;
    };

    rsClass = ReadStream;
    return rsClass;
  }

  var wsClass = null;
  function writeStreamClass() {
    if (wsClass !== null) return wsClass;
    var Writable = streamModule().Writable;

    function WriteStream(p, opts) {
      opts = opts || {};
      var self = this;
      Writable.call(this, {
        highWaterMark: opts.highWaterMark || 16 * 1024,
        write: function (chunk, enc, cb) {
          self.__writeChunk(chunk, cb);
        },
        final: function (cb) {
          self.__finishWrite(cb);
        },
        destroy: function (err, cb) {
          self.__shutStream(err);
          if (typeof cb === 'function') cb(err || null);
        },
      });
      this.path = p === undefined || p === null ? undefined : toPath(p);
      this.fd = opts.fd === undefined || opts.fd === null ? null : opts.fd;
      this.flags = opts.flags === undefined ? 'w' : opts.flags;
      this.mode = opts.mode === undefined ? 0o666 : opts.mode;
      this.start = opts.start === undefined ? undefined : opts.start;
      this.pos = this.start;
      this.bytesWritten = 0;
      this.autoClose = opts.autoClose !== false;
      this._queued = [];
      this._ended = null;
      this._closed = false;
      if (this.fd === null) this.__openStream();
    }
    Object.setPrototypeOf(WriteStream.prototype, Writable.prototype);
    WriteStream.prototype.constructor = WriteStream;

    WriteStream.prototype.__openStream = function () {
      var self = this;
      if (this.fd !== null || this._closed) return;
      openForStream(this, function (err, fd) {
        if (self._closed) {
          if (!err) fs.close(fd, function () {});
          return;
        }
        if (err) {
          self.destroy(err);
          return;
        }
        self.fd = fd;
        self.emit('open', fd);
        self.emit('ready');
        var q = self._queued;
        self._queued = [];
        for (var i = 0; i < q.length; i++) self.__writeChunk(q[i].chunk, q[i].cb);
        if (self._ended) self.__finishWrite(self._ended);
      });
    };

    // The Writable half calls one write at a time and waits for its callback,
    // so the chunks reach the fd in the order they were written; a chunk that
    // arrives before the open finished waits in `_queued`.
    WriteStream.prototype.__writeChunk = function (chunk, cb) {
      var self = this;
      if (this.fd === null) {
        if (this._closed) {
          cb(new Error('EBADF: bad file descriptor, write'));
          return;
        }
        this._queued.push({ chunk: chunk, cb: cb });
        return;
      }
      var pos = this.pos === undefined ? null : this.pos;
      fs.write(this.fd, chunk, 0, chunk.length, pos, function (err, n) {
        if (err) {
          cb(err);
          return;
        }
        self.bytesWritten += n;
        if (self.pos !== undefined) self.pos += n;
        cb();
      });
    };

    // A stream ended with nothing written still has to open its file: that is
    // what creates or empties it, and where `wx` finds out it is taken.
    WriteStream.prototype.__finishWrite = function (cb) {
      if (this.fd === null && !this._closed) {
        this._ended = cb;
        return;
      }
      this.__shutStream(null);
      cb();
    };

    WriteStream.prototype.__shutStream = function (err) {
      var self = this;
      if (this._closed) return;
      this._closed = true;
      var fd = this.fd;
      this.fd = null;
      if (fd !== null && fd !== undefined && this.autoClose) {
        fs.close(fd, function () {});
      }
    };
    WriteStream.prototype.close = function (cb) {
      this.__shutStream(null);
      if (typeof cb === 'function') queueMicrotask(cb);
      return this;
    };
    WriteStream.prototype.open = function () {
      this.__openStream();
      return this;
    };

    wsClass = WriteStream;
    return wsClass;
  }

  fs.createReadStream = function (p, opts) {
    var C = readStreamClass();
    return new C(p, opts);
  };
  fs.createWriteStream = function (p, opts) {
    var C = writeStreamClass();
    return new C(p, opts);
  };
