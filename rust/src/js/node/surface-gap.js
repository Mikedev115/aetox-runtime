  // ------------------------------------------------------- the names Node has
  // Every name below is backed by something this runtime already does: a
  // directory listing, a stream class it already builds, a socket helper, the
  // file descriptor table. The ones Node itself answers without doing anything
  // on Windows — `fchown`, `os.setPriority`, `fs.SlowBuffer` — do nothing here
  // for the same reason, and that is the behaviour a caller gets from Node on
  // the same machine.
  //
  // This loads after `subpaths.js` so the builtin views exist, and before
  // `registrations-final.js`, which only assigns objects these already reach:
  // the modules are local `var`s of the fragments above, so mutating them here
  // is what a later reader of `require('node:fs')` sees.
  (function surfaceGap() {
    var B = G.__aetoxBuiltins;
    // `url`, `path` and `Buffer` are locals of the prelude's own scope, not of
    // this IIFE: the handles the prelude published are what a fragment reaches.
    var urlMod = G.__nodeUrl;
    var pathMod = G.__nodePath;

    // ---- fs ---------------------------------------------------------------
    // The access() mask. Node exports it both ways; `fs.constants.F_OK` and
    // `fs.F_OK` have to be the same number.
    fs.F_OK = 0;
    fs.R_OK = 4;
    fs.W_OK = 2;
    fs.X_OK = 1;

    // Seconds since the epoch, which is what utimes/futimes take: a Date gives
    // its seconds, a number is already one. Node throws the same TypeError.
    fs._toUnixTimestamp = function (t) {
      if (t instanceof Date) return t.getTime() / 1000;
      if (typeof t === 'number') return t;
      throw new TypeError(
        'The "time" argument must be an instance of Date or an integer. Received ' + typeof t
      );
    };

    // Node 22 still carries the name and its value is undefined (removed without
    // being deleted), so `'SlowBuffer' in fs` answers true there and here.
    fs.SlowBuffer = undefined;

    // The four stream classes, published rather than only reachable through
    // createReadStream/createWriteStream. `FileReadStream` is the pre-2.0
    // spelling Node kept as the same class.
    // Accessors, as Node's own fs defines them (`lazyLoadStreams`): the classes
    // are built from `stream` on first read, so publishing them does not build
    // the stream module inside the startup snapshot. A caller may replace one,
    // which Node allows too.
    function lazyClass(name, make) {
      var cls = null;
      Object.defineProperty(fs, name, {
        configurable: true,
        enumerable: true,
        get: function () {
          return cls === null ? (cls = make()) : cls;
        },
        set: function (v) {
          cls = v;
        },
      });
    }
    lazyClass('ReadStream', readStreamClass);
    lazyClass('WriteStream', writeStreamClass);
    lazyClass('FileReadStream', readStreamClass);
    lazyClass('FileWriteStream', writeStreamClass);

    // A directory handle: Node's Dir is a cursor over a listing that can be
    // consumed synchronously, with a callback, or with an iterator. The
    // listing itself comes from the same `readdirTypes` the Dirents do.
    function Dir(path, entries) {
      this.path = path;
      this._entries = entries;
      this._at = 0;
      this._closed = false;
    }
    Dir.prototype._take = function () {
      if (this._closed) {
        var e = new Error('Directory handle was closed');
        e.code = 'ERR_DIR_CLOSED';
        throw e;
      }
      if (this._at >= this._entries.length) return null;
      var pair = this._entries[this._at++];
      var d = new fs.Dirent();
      d.name = pair[0];
      d.parentPath = this.path;
      d.path = this.path;
      d.__t = pair[1];
      return d;
    };
    Dir.prototype.readSync = function () {
      return this._take();
    };
    Dir.prototype.read = function (cb) {
      var self = this;
      defer(cb, function () {
        return self._take();
      }, []);
    };
    Dir.prototype.closeSync = function () {
      this._closed = true;
      this._entries = [];
    };
    Dir.prototype.close = function (cb) {
      var self = this;
      defer(cb, function () {
        self.closeSync();
      }, []);
    };
    Dir.prototype.entries = function () {
      var self = this;
      var it = {
        next: function () {
          var d = self._closed ? null : self._take();
          return { value: d === null ? undefined : d, done: d === null };
        },
      };
      it[Symbol.iterator] = function () {
        return it;
      };
      return it;
    };
    Dir.prototype[Symbol.iterator] = function () {
      return this.entries();
    };
    Dir.prototype[Symbol.asyncIterator] = function () {
      var self = this;
      var it = {
        next: function () {
          var d = self._closed ? null : self._take();
          return Promise.resolve({ value: d === null ? undefined : d, done: d === null });
        },
      };
      it[Symbol.asyncIterator] = function () {
        return it;
      };
      return it;
    };
    fs.Dir = Dir;
    fs.opendirSync = function (p) {
      var dir = toPath(p);
      var flat = JSON.parse(N.readdirTypes(dir));
      var entries = [];
      for (var i = 0; i < flat.length; i += 2) entries.push([flat[i], flat[i + 1]]);
      return new Dir(dir, entries);
    };
    fs.opendir = function (p, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = undefined;
      }
      defer(cb, function () {
        return fs.opendirSync(p, opts);
      }, []);
    };

    // `*`, `?`, `[...]` and `**`, which is the subset `fs.glob` and
    // `path.matchesGlob` are used with. `**` crosses directories, `*` does not.
    function globToRegExp(pattern) {
      var out = '';
      for (var i = 0; i < pattern.length; i++) {
        var c = pattern[i];
        if (c === '*') {
          if (pattern[i + 1] === '*') {
            i++;
            if (pattern[i + 1] === '/') i++;
            out += '(?:[^/]*/)*';
          } else {
            out += '[^/]*';
          }
        } else if (c === '?') {
          out += '[^/]';
        } else if (c === '[') {
          var close = pattern.indexOf(']', i + 1);
          if (close === -1) {
            out += '\\[';
          } else {
            out += '[' + pattern.slice(i + 1, close).replace(/^!/, '^') + ']';
            i = close;
          }
        } else if ('\\^$.|()[]{}+'.indexOf(c) >= 0) {
          out += '\\' + c;
        } else {
          out += c;
        }
      }
      return new RegExp('^' + out + '$');
    }
    function slash(p) {
      return String(p).replace(/\\/g, '/');
    }
    function globWalk(root, rel, re, out, limit) {
      if (out.length >= limit) return;
      var flat;
      try {
        flat = JSON.parse(N.readdirTypes(root));
      } catch (e) {
        return; // a directory that vanished mid-walk is a miss, not a failure
      }
      for (var i = 0; i < flat.length; i += 2) {
        var name = flat[i];
        var kind = flat[i + 1];
        var childRel = rel === '' ? name : rel + '/' + name;
        if (kind === 'dir' || kind === 'link') {
          // A `**` segment can stop at this directory even when it matches.
          if (re.test(childRel)) out.push(childRel);
          globWalk(root + '/' + name, childRel, re, out, limit);
        }
        if (re.test(childRel)) out.push(childRel);
      }
    }
    function globSync(pattern, opts) {
      var pat = slash(toPath(pattern));
      var base = '';
      var at = pat.indexOf('*');
      var q = pat.indexOf('?');
      if (q >= 0 && (at < 0 || q < at)) at = q;
      if (at > 0) {
        base = pat.slice(0, pat.lastIndexOf('/', at));
      }
      var root = base === '' ? toPath(opts && opts.cwd ? opts.cwd : '.') : toPath(base);
      var rel = base === '' ? '' : '';
      var re = globToRegExp(base === '' ? pat : pat.slice(base.length + 1));
      var found = [];
      globWalk(root, rel, re, found, (opts && opts.limit) || 100000);
      var uniq = [];
      var seen = {};
      for (var i = 0; i < found.length; i++) {
        if (!seen[found[i]]) {
          seen[found[i]] = 1;
          uniq.push(found[i]);
        }
      }
      uniq.sort();
      if (base !== '') {
        var prefix = slash(base).replace(/\/$/, '');
        for (var k = 0; k < uniq.length; k++) uniq[k] = prefix + '/' + uniq[k];
      }
      return uniq;
    }
    fs.globSync = globSync;
    // The async form is an async iterator, and `fs.glob` is the callback shape
    // Node gives it: `fs.glob(pattern, opts, cb)` hands the same iterator to the
    // callback. A for-await over `fs.glob(...)` is not Node's API and does not
    // work there either.
    function globAsync(pattern, opts) {
      var all = null;
      var at = 0;
      return {
        next: function () {
          if (all === null) all = globSync(pattern, opts);
          if (at >= all.length) return Promise.resolve({ value: undefined, done: true });
          return Promise.resolve({ value: all[at++], done: false });
        },
        [Symbol.asyncIterator]: function () {
          return this;
        },
      };
    }
    fs.glob = function (pattern, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = undefined;
      }
      defer(cb, function () {
        return globAsync(pattern, opts);
      }, []);
    };
    if (fs.promises) {
      fs.promises.glob = globAsync;
    }

    // The bytes of a file as a Blob: what `Response` bodies and undici bodies
    // are made of, and Node reads the file eagerly for it too.
    fs.openAsBlob = function (p, opts) {
      return new Promise(function (resolve, reject) {
        var bytes;
        try {
          bytes = fs.readFileSync(p);
        } catch (e) {
          reject(e);
          return;
        }
        var type = opts && opts.type ? String(opts.type) : '';
        resolve(new G.Blob([bytes], { type: type }));
      });
    };

    // `readlink` is the async form of the sync call the fragment above had.
    fs.readlink = function (p, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = undefined;
      }
      defer(cb, function () {
        return fs.readlinkSync(p);
      }, []);
    };

    // Descriptor operations Node has and this fragment's file table did not
    // expose: sync, truncate, chmod. `fchown` is the same no-op on Windows that
    // Node's is (uv_os_fchown is unsupported there and the call answers done).
    fs.fdatasyncSync = function (fd) {
      N.fsFdatasyncSync(fd);
    };
    fs.fsyncSync = function (fd) {
      N.fsFdatasyncSync(fd, true);
    };
    fs.fdatasync = function (fd, cb) {
      defer(cb, function () {
        N.fsFdatasyncSync(fd);
      }, []);
    };
    fs.fsync = function (fd, cb) {
      defer(cb, function () {
        N.fsFdatasyncSync(fd, true);
      }, []);
    };
    fs.ftruncateSync = function (fd, len) {
      N.fsFtruncateSync(fd, len | 0);
    };
    fs.ftruncate = function (fd, len, cb) {
      if (typeof len === 'function') {
        cb = len;
        len = 0;
      }
      defer(cb, function () {
        N.fsFtruncateSync(fd, len | 0);
      }, []);
    };
    fs.fchmodSync = function (fd, mode) {
      N.fsFchmodSync(fd, mode | 0);
    };
    fs.fchmod = function (fd, mode, cb) {
      defer(cb, function () {
        N.fsFchmodSync(fd, mode | 0);
      }, []);
    };
    fs.fchownSync = function () {};
    fs.fchown = function (fd, uid, gid, cb) {
      if (typeof gid === 'function') {
        cb = gid;
        gid = -1;
      }
      defer(cb, function () {}, []);
    };

    // ---- url --------------------------------------------------------------
    urlMod.fileURLToPathBuffer = function (u) {
      return G.Buffer.from(urlMod.fileURLToPath(u));
    };
    // RFC 3986 reference resolution, which is what `url.resolve` was. Written
    // out because `URLShim` drops a relative URL's query (`../c?d=1` came back
    // as `/c`), and a resolver that loses the query answers a URL the caller
    // never asked for.
    var URL_PARTS = /^([a-z][a-z0-9+.-]*:)?(\/\/)?([^/?#]*)?([^?#]*)(\?[^#]*)?(#.*)?$/i;
    function urlResolve(rel, base) {
      var r = URL_PARTS.exec(String(rel)) || [];
      if (r[1]) return String(rel);
      var b = URL_PARTS.exec(String(base)) || [];
      var scheme = b[1] || '';
      var auth = r[2] ? r[3] || '' : b[2] ? b[3] || '' : '';
      var basePath = b[4] || '/';
      var path;
      if (r[2]) {
        path = r[4] || '/';
      } else if (r[4]) {
        if (r[4].charAt(0) === '/') {
          path = r[4];
        } else {
          path = basePath.slice(0, basePath.lastIndexOf('/') + 1) + r[4];
        }
      } else {
        path = basePath;
      }
      var out = [];
      var segs = (path || '/').split('/');
      for (var i = 0; i < segs.length; i++) {
        var s = segs[i];
        if (s === '.') continue;
        if (s === '..') {
          if (out.length > 1) out.pop();
          continue;
        }
        out.push(s);
      }
      var norm = out.join('/');
      if (norm === '') norm = '/';
      if (path.charAt(0) === '/' && norm.charAt(0) !== '/') norm = '/' + norm;
      var query = r[5] !== undefined ? r[5] : r[4] ? '' : b[5] || '';
      var hash = r[6] !== undefined ? r[6] : r[4] || r[5] !== undefined ? '' : b[6] || '';
      return scheme + (b[2] || r[2] ? '//' + auth : '') + norm + query + hash;
    }
    urlMod.resolve = function (from, to) {
      return urlResolve(to, from);
    };
    urlMod.resolveObject = function (from, to) {
      var href = urlResolve(to, from);
      var m = URL_PARTS.exec(href) || [];
      var hostPart = m[2] ? m[3] || '' : '';
      var at = hostPart.indexOf('@');
      var authPart = at >= 0 ? hostPart.slice(0, at) : null;
      var host = at >= 0 ? hostPart.slice(at + 1) : hostPart;
      var colon = host.lastIndexOf(':');
      var hostname = colon > 0 ? host.slice(0, colon) : host;
      var port = colon > 0 ? host.slice(colon + 1) : '';
      var search = m[5] || '';
      return {
        href: href,
        protocol: m[1] || '',
        host: host,
        hostname: hostname,
        port: port,
        pathname: m[4] || '',
        search: search,
        query: search ? search.slice(1) : null,
        hash: m[6] || '',
        slashes: !!m[2],
        auth: authPart,
      };
    };

    // ---- path -------------------------------------------------------------
    // `_makeLong` is the `\\?\` prefix Windows needs past MAX_PATH; on any other
    // platform it is the identity. `matchesGlob` is the same matcher `fs.glob`
    // walks with.
    pathMod._makeLong = function (p) {
      var s = String(p);
      if (N.platform() !== 'win32') return s;
      if (s.indexOf('\\\\?\\') === 0) return s;
      var abs = pathMod.resolve(s);
      return abs.indexOf('\\\\') === 0 ? '\\\\?\\UNC\\' + abs.slice(2) : '\\\\?\\' + abs;
    };
    pathMod.matchesGlob = function (p, pattern) {
      return globToRegExp(slash(pattern)).test(slash(p));
    };

    // ---- cluster ----------------------------------------------------------
    // The two scheduling policies are constants and the policy is the one this
    // runtime runs: every worker is a separate job, so there is no round-robin
    // handle distribution to switch to.
    onBuild('cluster', function (clusterMod) {
      clusterMod.SCHED_NONE = 1;
      clusterMod.SCHED_RR = 2;
      clusterMod.schedulingPolicy = 1;
    });

    // ---- http -------------------------------------------------------------
    // Node publishes the same WebSocket class it puts on the global — the one
    // the global held at load, not whatever a job later assigned there.
    var webSocket = G.WebSocket;
    if (webSocket) {
      onBuild('http', function (httpMod) {
        httpMod.WebSocket = webSocket;
      });
    }

    // ---- tls --------------------------------------------------------------
    onBuild('tls', function (tlsMod) {
      tlsMod.DEFAULT_ECDH_CURVE = 'auto';
      // The suites this runtime negotiates, by their TLS 1.3 names.
      tlsMod.DEFAULT_CIPHERS = 'TLS_AES_256_GCM_SHA384:TLS_CHACHA20_POLY1305_SHA256:TLS_AES_128_GCM_SHA256';
      // Node's own: an array (or Buffer) of protocol names becomes the
      // length-prefixed ALPN buffer, written onto the options object it is given.
      tlsMod.convertALPNProtocols = function (protocols, out) {
        if (Array.isArray(protocols)) {
          var total = 0;
          var bufs = protocols.map(function (p) {
            var b = G.Buffer.from(String(p));
            total += b.length + 1;
            return b;
          });
          var all = G.Buffer.allocUnsafe(total);
          var at = 0;
          for (var i = 0; i < bufs.length; i++) {
            all[at++] = bufs[i].length;
            all.set(bufs[i], at);
            at += bufs[i].length;
          }
          out.ALPNProtocols = all;
        } else if (protocols instanceof Uint8Array) {
          out.ALPNProtocols = protocols;
        }
      };
    });

    // ---- net --------------------------------------------------------------
    onBuild('net', function (netMod) {
      function SocketAddress(opts) {
        if (!(this instanceof SocketAddress)) return new SocketAddress(opts);
        var o = opts || {};
        var addr = o.address === undefined ? '127.0.0.1' : String(o.address);
        var fam = o.family === undefined ? (addr.indexOf(':') >= 0 ? 'ipv6' : 'ipv4') : o.family;
        if (fam !== 'ipv4' && fam !== 'ipv6') {
          throw new TypeError('Invalid IP address: ' + addr + ' (family ' + fam + ')');
        }
        this.address = addr;
        this.family = fam;
        this.port = o.port === undefined ? 0 : Number(o.port) | 0;
        if (this.port < 0 || this.port > 65535) {
          throw new RangeError('Port should be >= 0 and < 65536. Received ' + this.port);
        }
      }
      SocketAddress.prototype.toJSON = function () {
        // Node's order and its extra field: `flowlabel` is 0 unless the address
        // carries one, and a caller that reads it expects the key to be there.
        return { address: this.address, port: this.port, family: this.family, flowlabel: 0 };
      };
      SocketAddress.parse = function (s) {
        var str = String(s);
        var at = str.lastIndexOf(':');
        if (at < 0) throw new TypeError('Invalid socket address: ' + str);
        return new SocketAddress({ address: str.slice(0, at).replace(/^\[|\]$/g, ''), port: Number(str.slice(at + 1)) });
      };
      netMod.SocketAddress = SocketAddress;
      var autoSelect = true;
      var autoSelectTimeout = 250;
      netMod.getDefaultAutoSelectFamily = function () {
        return autoSelect;
      };
      netMod.setDefaultAutoSelectFamily = function (v) {
        autoSelect = !!v;
      };
      netMod.getDefaultAutoSelectFamilyAttemptTimeout = function () {
        return autoSelectTimeout;
      };
      netMod.setDefaultAutoSelectFamilyAttemptTimeout = function (v) {
        var n = Number(v);
        if (!(n >= 10 && n <= 100000)) {
          throw new RangeError('The value of "attemptTimeout" is out of range. It must be >= 10 && <= 100000. Received ' + v);
        }
        autoSelectTimeout = n;
      };
    });

    // ---- perf_hooks -------------------------------------------------------
    // The class of the object `performance` already is, so
    // `performance instanceof Performance` answers true like Node's.
    function Performance() {}
    // `performance` is a plain object here, so the class is built around it:
    // one prototype carrying its methods, and the object moved onto it. Without
    // the second step `performance instanceof Performance` answers false and a
    // package that checks it takes the fallback path.
    // Copied by descriptor, never by reading the values: `timeOrigin` is a
    // getter that calls `N.now()`, and during `--make-snapshot` the prelude is
    // evaluated with no job installed — reading it there aborts the process.
    var perfProto = Object.create(Object.getPrototypeOf(perf_hooks.performance) || Object.prototype);
    var perfNames = Object.getOwnPropertyNames(perf_hooks.performance);
    for (var pi = 0; pi < perfNames.length; pi++) {
      Object.defineProperty(
        perfProto,
        perfNames[pi],
        Object.getOwnPropertyDescriptor(perf_hooks.performance, perfNames[pi])
      );
    }
    perfProto.constructor = Performance;
    Performance.prototype = perfProto;
    Object.setPrototypeOf(perf_hooks.performance, perfProto);
    perf_hooks.Performance = Performance;
    function PerformanceResourceTiming() {}
    perf_hooks.PerformanceResourceTiming = PerformanceResourceTiming;

    // ---- worker_threads ---------------------------------------------------
    // No patch here: these names live in worker_threads.js, because this file
    // runs inside the snapshot, where a worker's info does not exist yet.

    // ---- os ---------------------------------------------------------------
    // What Node answers on Windows: the priority class is not exposed, so
    // getting is 0 and setting validates its range and then does nothing.
    os.getPriority = function (pid) {
      if (pid !== undefined && pid !== 0) {
        var e = new Error('uv_os_getpriority returned an error');
        e.code = 'EINVAL';
        throw e;
      }
      return 0;
    };
    os.setPriority = function (pid, prio) {
      var value = prio === undefined ? pid : prio;
      if (typeof value !== 'number' || value < -20 || value > 19) {
        throw new RangeError('The value of "priority" is out of range. It must be >= -20 && <= 19. Received ' + value);
      }
    };

    // ---- readline ---------------------------------------------------------
    // `readline.promises` is the same object `node:readline/promises` is. Read
    // through a getter, not here: that view is built from
    // `__aetoxBuiltins.readline`, which `registrations-final.js` assigns after
    // this fragment — calling it now would build it from undefined.
    Object.defineProperty(readline, 'promises', {
      configurable: true,
      enumerable: true,
      get: function () {
        return G.__aetoxBuiltins['readline/promises'];
      },
    });
  })();
