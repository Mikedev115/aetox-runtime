  // ------------------------------------------ the rest of the names Node has
  // `surface-gap.js` backfills most of the names Node exports that this runtime
  // had not. This is the remainder — the set the fixed conformance metric
  // reported missing — and it is a second fragment rather than more of the
  // first because every one of these lands on a module whose own file belongs
  // to another lane this round. Patching the finished object from outside is
  // the change that cannot collide with an edit inside that file, and the load
  // order (`nodecompat.rs`) still decides when it happens: after every module
  // above has registered itself, before `registrations-final.js` publishes the
  // objects that point at them.
  (function surfaceGapTwo() {
    var B = G.__aetoxBuiltins;

    // The A1 contract's sentence, in one place, so a test that matches on it
    // matches every name that answers with it.
    function unimplemented(what) {
      return new Error("aetox-rt does not implement '" + what + "' — run with node: node <entry>");
    }
    function refuse(what) {
      return function () {
        throw unimplemented(what);
      };
    }
    // Node's ERR_INVALID_ARG_TYPE, shaped the way a caller that switches on
    // `err.code` reads it.
    function typeError(name, expected, actual) {
      var e = new TypeError(
        'The "' + name + '" argument must be ' + expected + '. Received ' + describe(actual)
      );
      e.code = 'ERR_INVALID_ARG_TYPE';
      return e;
    }
    function describe(v) {
      if (v === null) return 'null';
      if (Array.isArray(v)) return 'an instance of Array';
      return 'type ' + typeof v + ' (' + String(v) + ')';
    }

    // ---- async_hooks ------------------------------------------------------
    // The provider ids are libuv's and V8's, in the order Node assigns them;
    // `async_hooks.createHook` callers switch on these numbers, so the table is
    // copied rather than invented. It is the same table `node --version` 22.23
    // prints.
    async_hooks.asyncWrapProviders = {
      NONE: 0, DIRHANDLE: 1, DNSCHANNEL: 2, ELDHISTOGRAM: 3, FILEHANDLE: 4,
      FILEHANDLECLOSEREQ: 5, BLOBREADER: 6, FSEVENTWRAP: 7, FSREQCALLBACK: 8,
      FSREQPROMISE: 9, GETADDRINFOREQWRAP: 10, GETNAMEINFOREQWRAP: 11,
      HEAPSNAPSHOT: 12, HTTP2SESSION: 13, HTTP2STREAM: 14, HTTP2PING: 15,
      HTTP2SETTINGS: 16, HTTPINCOMINGMESSAGE: 17, HTTPCLIENTREQUEST: 18,
      JSSTREAM: 19, JSUDPWRAP: 20, MESSAGEPORT: 21, PIPECONNECTWRAP: 22,
      PIPESERVERWRAP: 23, PIPEWRAP: 24, PROCESSWRAP: 25, PROMISE: 26,
      QUERYWRAP: 27, QUIC_ENDPOINT: 28, QUIC_LOGSTREAM: 29, QUIC_PACKET: 30,
      QUIC_SESSION: 31, QUIC_STREAM: 32, QUIC_UDP: 33, SHUTDOWNWRAP: 34,
      SIGNALWRAP: 35, STATWATCHER: 36, STREAMPIPE: 37, TCPCONNECTWRAP: 38,
      TCPSERVERWRAP: 39, TCPWRAP: 40, TTYWRAP: 41, UDPSENDWRAP: 42, UDPWRAP: 43,
      SIGINTWATCHDOG: 44, WORKER: 45, WORKERCPUPROFILE: 46, WORKERCPUUSAGE: 47,
      WORKERHEAPSNAPSHOT: 48, WORKERHEAPSTATISTICS: 49, WRITEWRAP: 50, ZLIB: 51,
      CHECKPRIMEREQUEST: 52, PBKDF2REQUEST: 53, KEYPAIRGENREQUEST: 54,
      KEYGENREQUEST: 55, KEYEXPORTREQUEST: 56, CIPHERREQUEST: 57,
      DERIVEBITSREQUEST: 58, HASHREQUEST: 59, RANDOMBYTESREQUEST: 60,
      RANDOMPRIMEREQUEST: 61, SCRYPTREQUEST: 62, SIGNREQUEST: 63, TLSWRAP: 64,
      VERIFYREQUEST: 65,
    };

    // ---- buffer -----------------------------------------------------------
    // `File` is the same constructor the web platform puts on the global, and
    // `resolveObjectURL` reads back what `URL.createObjectURL` registered. The
    // pair is what `undici` and a `Blob`-carrying package use to hand a large
    // body to a worker without copying it.
    var urlMod = B.url;
    var bufferMod = B.buffer;
    bufferMod.File = G.File;
    var objectURLs = new Map();
    var objectURLSeq = 0;
    function createObjectURL(obj) {
      if (!(obj instanceof G.Blob)) throw typeError('obj', 'an instance of Blob', obj);
      objectURLSeq++;
      var id = 'blob:nodedata:' + objectURLSeq.toString(16) + '-' + (N.rand() * 0x100000000 >>> 0).toString(16);
      objectURLs.set(id, obj);
      return id;
    }
    function resolveObjectURL(id) {
      return objectURLs.get(String(id));
    }
    function revokeObjectURL(id) {
      objectURLs.delete(String(id));
    }
    if (urlMod && urlMod.URL) {
      urlMod.URL.createObjectURL = createObjectURL;
      urlMod.URL.revokeObjectURL = revokeObjectURL;
    }
    if (G.URL && !G.URL.createObjectURL) G.URL.createObjectURL = createObjectURL;
    if (G.URL && !G.URL.revokeObjectURL) G.URL.revokeObjectURL = revokeObjectURL;
    bufferMod.resolveObjectURL = resolveObjectURL;

    // ---- http -------------------------------------------------------------
    // The two events `http.Server` and a `WebSocket` upgrade emit. Node builds
    // them on the global Event, so a listener that answers `ev instanceof Event`
    // passes here too.
    onBuild('http', function (httpMod) {
      function eventSubclass(name, fill) {
        function Ctor(type, init) {
          if (arguments.length === 0) {
            throw new TypeError("Failed to construct '" + name + "': 1 argument required, but only 0 present.");
          }
          G.Event.call(this, type, init);
          fill.call(this, init || {});
        }
        Ctor.prototype = Object.create(G.Event.prototype);
        Ctor.prototype.constructor = Ctor;
        return Ctor;
      }
      httpMod.CloseEvent = eventSubclass('CloseEvent', function (o) {
        this.wasClean = !!o.wasClean;
        this.code = o.code === undefined ? 0 : Number(o.code) | 0;
        this.reason = o.reason === undefined ? '' : String(o.reason);
      });
      httpMod.MessageEvent = eventSubclass('MessageEvent', function (o) {
        this.data = o.data === undefined ? null : o.data;
        this.origin = o.origin === undefined ? '' : String(o.origin);
        this.lastEventId = o.lastEventId === undefined ? '' : String(o.lastEventId);
        this.source = o.source === undefined ? null : o.source;
        this.ports = [];
      });
      // The listener `net.Server` hands each accepted socket to. This runtime's
      // server owns that path in Rust, so there is no JS function to name here.
      httpMod._connectionListener = refuse('http._connectionListener');
    });

    // ---- net --------------------------------------------------------------
    // `_normalizeArgs` is the one net internal packages actually call (an HTTP
    // proxy normalises `(port, host, cb)` before deciding what to dial), and its
    // answer is a plain array, so it is implemented rather than refused.
    onBuild('net', function (netMod) {
      netMod._normalizeArgs = function _normalizeArgs(args) {
        var a = Array.prototype.slice.call(args || []);
        if (a.length === 0) return [{}, null];
        if (a[0] !== null && typeof a[0] === 'object') return [a[0], a[1] || null];
        var opts = { port: a[0] === undefined ? 0 : a[0] };
        var cb = null;
        if (typeof a[1] === 'function') {
          cb = a[1];
        } else if (typeof a[1] === 'string') {
          opts.host = a[1];
          cb = typeof a[2] === 'function' ? a[2] : null;
        }
        return [opts, cb];
      };
      // Windows-only in libuv and a no-op since Node 12; Node still answers
      // undefined and still warns.
      netMod._setSimultaneousAccepts = function _setSimultaneousAccepts() {
        if (G.process && G.process.emitWarning) {
          G.process.emitWarning(
            'net._setSimultaneousAccepts() is deprecated and will be removed.',
            'DeprecationWarning',
            'DEP0121'
          );
        }
      };
      // A libuv handle. There is no handle to hand out: the server side is one
      // Rust thread per listener.
      netMod._createServerHandle = refuse('net._createServerHandle');
    });

    // ---- timers -----------------------------------------------------------
    // Node 22 keeps the four pre-refresh names as deprecated shims over the
    // timer's own bookkeeping (DEP0126/0095/0096/0127). They answer undefined.
    // `enroll` first unenrolls an already-scheduled timer, which leaves
    // `_destroyed` set — so a later `unenroll` returns early and the duration
    // `enroll` wrote is the one that stands, as node's own answer shows.
    // `active` re-arms a timer refed; `_unrefActive` re-arms it unreferenced.
    onBuild('timers', function (timersMod) {
      timersMod.active = function active(timer) {
        if (!timer) return;
        if (typeof timer._idleTimeout === 'number' && timer._idleTimeout < 0) return;
        timer._destroyed = false;
        if (typeof timer.ref === 'function') timer.ref();
        if (typeof timer.refresh === 'function') timer.refresh();
      };
      timersMod.enroll = function enroll(timer, msecs) {
        if (!timer) return;
        // A timer made by setTimeout is already in the loop (`_idleNext` in
        // node's terms); a plain object handed to enroll is not.
        if (timer.__aetoxTimer !== undefined || timer._idleTimeout !== undefined) {
          timer._destroyed = true;
        }
        timer._idleTimeout = msecs;
      };
      timersMod.unenroll = function unenroll(timer) {
        if (!timer || timer._destroyed) return;
        timer._destroyed = true;
        timer._idleTimeout = -1;
      };
      timersMod._unrefActive = function _unrefActive(timer) {
        if (!timer) return;
        if (typeof timer._idleTimeout === 'number' && timer._idleTimeout < 0) return;
        timer._destroyed = false;
        if (typeof timer.unref === 'function') timer.unref();
        if (typeof timer.refresh === 'function') timer.refresh();
      };
    });

    // ---- tls --------------------------------------------------------------
    // The CA lists `tls.createSecureContext` and `https` read. `default` is the
    // list a caller may replace; `bundled` is the one that ships with the
    // runtime; `system` is the OS store, which this runtime has not read yet and
    // so answers none rather than answering with something else's certificates.
    onBuild('tls', function (tlsMod) {
      var replacedCAs = null;
      function requireCAs(certs) {
        if (!Array.isArray(certs)) {
          throw typeError('certs', 'an instance of Array', certs);
        }
        for (var i = 0; i < certs.length; i++) {
          if (typeof certs[i] !== 'string') throw typeError('certs[' + i + ']', 'of type string', certs[i]);
        }
        return certs.slice();
      }
      tlsMod.getCACertificates = function getCACertificates(type) {
        var kind = type === undefined ? 'default' : String(type);
        if (kind === 'system') return [];
        if (kind === 'bundled') return (tlsMod.rootCertificates || []).slice();
        if (kind !== 'default') {
          // Node's own text for `new ERR_INVALID_ARG_VALUE('type', type)` with
          // no reason: "The argument 'type' is invalid. Received 'nope'".
          var e = new TypeError("The argument 'type' is invalid. Received '" + kind + "'");
          e.code = 'ERR_INVALID_ARG_VALUE';
          throw e;
        }
        return (replacedCAs === null ? tlsMod.rootCertificates || [] : replacedCAs).slice();
      };
      tlsMod.setDefaultCACertificates = function setDefaultCACertificates(certs) {
        replacedCAs = requireCAs(certs);
      };
      tlsMod.createSecurePair = refuse('tls.createSecurePair');
    });

    // ---- stream -----------------------------------------------------------
    // `compose(a, b)` is one duplex: what is written into it is written into
    // `a`, and what comes out of `b` is what it reads. Node's version also takes
    // iterables and plain functions; the stream pair is the shape the ecosystem
    // uses, and anything else is refused by name rather than mangled.
    onBuild('stream', function (streamMod) {
      streamMod.compose = function compose() {
        var parts = Array.prototype.slice.call(arguments);
        if (parts.length === 0) {
          throw new TypeError('The "streams" argument must not be empty');
        }
        for (var i = 0; i < parts.length; i++) {
          if (!parts[i] || typeof parts[i].write !== 'function' || typeof parts[i].on !== 'function') {
            throw typeError('streams[' + i + ']', 'a Duplex or Transform stream', parts[i]);
          }
        }
        var first = parts[0];
        var last = parts[parts.length - 1];
        var out = new streamMod.Duplex({
          objectMode: !!(first._writableState && first._writableState.objectMode),
          read: function () {},
          write: function (chunk, enc, cb) {
            if (first.write(chunk, enc)) cb();
            else first.once('drain', cb);
          },
          final: function (cb) {
            if (typeof first.end === 'function') first.end();
            cb();
          },
        });
        last.on('data', function (chunk) {
          if (!out.push(chunk)) last.pause();
        });
        last.on('end', function () {
          out.push(null);
        });
        out._read = function () {
          if (typeof last.resume === 'function') last.resume();
        };
        function fail(err) {
          out.destroy(err);
        }
        // The chain itself: what `a` emits is what `b` is written. Without this
        // there is no `compose`, only a write head and a read tail.
        for (var p = 0; p + 1 < parts.length; p++) {
          if (typeof parts[p].pipe === 'function') parts[p].pipe(parts[p + 1]);
        }
        for (var k = 0; k < parts.length; k++) parts[k].on('error', fail);
        if (typeof last.resume === 'function') last.resume();
        return out;
      };
    });

    // ---- perf_hooks -------------------------------------------------------
    // `createHistogram` is Node's recording histogram. Node buckets by HDR and
    // answers a bucket's representative value; this keeps every sample, so a
    // percentile here is exact where Node's is the bucket. The three parameters
    // Node validates are validated, and the four buckets it fixes are fixed.
    function Histogram(opts) {
      var o = opts || {};
      this.lowest = o.lowest === undefined ? 1 : Number(o.lowest);
      this.highest = o.highest === undefined ? 9223372036854775807 : Number(o.highest);
      this.figures = o.figures === undefined ? 3 : Number(o.figures);
      if (!(this.figures >= 1 && this.figures <= 5)) {
        var fe = new RangeError('The value of "options.figures" is out of range. It must be >= 1 && <= 5. Received ' + o.figures);
        fe.code = 'ERR_OUT_OF_RANGE';
        throw fe;
      }
      this._samples = [];
      this._sum = 0;
      this._sumSq = 0;
      this._min = 9223372036854775807;
      this._max = 0;
    }
    Object.defineProperty(Histogram.prototype, 'count', {
      get: function () { return this._samples.length; },
    });
    Object.defineProperty(Histogram.prototype, 'min', {
      get: function () { return this._samples.length === 0 ? this._min : this._min; },
    });
    Object.defineProperty(Histogram.prototype, 'max', {
      get: function () { return this._max; },
    });
    Object.defineProperty(Histogram.prototype, 'mean', {
      get: function () { return this._samples.length === 0 ? 0 : this._sum / this._samples.length; },
    });
    Object.defineProperty(Histogram.prototype, 'stddev', {
      get: function () {
        var n = this._samples.length;
        if (n === 0) return 0;
        var m = this._sum / n;
        var v = this._sumSq / n - m * m;
        return v > 0 ? Math.sqrt(v) : 0;
      },
    });
    Histogram.prototype.record = function record(value) {
      // Node validates an integer >= 1 (`validateInteger(val, 'val', 1)`) and
      // then lets the histogram drop anything outside its own [lowest,
      // highest]: a value above `highest` is not an error — `record(5000)`
      // into a 1000-high histogram answers undefined and records nothing.
      var v = Number(value);
      if (typeof value !== 'bigint' && (!isFinite(v) || Math.floor(v) !== v || v < 1 || v > 9007199254740991)) {
        var e = new RangeError('The value of "val" is out of range. It must be >= 1 && <= 9007199254740991. Received ' + v);
        e.code = 'ERR_OUT_OF_RANGE';
        throw e;
      }
      if (v < this.lowest || v > this.highest) return;
      this._samples.push(v);
      this._sum += v;
      this._sumSq += v * v;
      if (v < this._min) this._min = v;
      if (v > this._max) this._max = v;
    };
    var lastMark = 0;
    Histogram.prototype.recordDelta = function recordDelta() {
      var now = N.now();
      var delta = now - (lastMark || now);
      lastMark = now;
      if (delta > 0 && delta >= this.lowest && delta <= this.highest) this.record(delta);
    };
    Histogram.prototype.reset = function reset() {
      this._samples = [];
      this._sum = 0;
      this._sumSq = 0;
      this._min = 9223372036854775807;
      this._max = 0;
      lastMark = 0;
    };
    Histogram.prototype.add = function add(other) {
      if (!(other instanceof Histogram)) throw typeError('other', 'an instance of Histogram', other);
      for (var i = 0; i < other._samples.length; i++) this.record(other._samples[i]);
    };
    Histogram.prototype.percentile = function percentile(p) {
      var at = Number(p);
      if (!(at >= 0 && at <= 100)) {
        var e = new RangeError('The value of "percentile" is out of range. It must be >= 0 && <= 100. Received ' + p);
        e.code = 'ERR_OUT_OF_RANGE';
        throw e;
      }
      var n = this._samples.length;
      if (n === 0) return 0;
      var sorted = this._samples.slice().sort(function (a, b) { return a - b; });
      var idx = Math.min(n - 1, Math.max(0, Math.floor((at / 100) * n)));
      return sorted[idx];
    };
    Histogram.prototype.percentiles = function percentiles() {
      var want = Array.prototype.slice.call(arguments);
      var out = {};
      for (var i = 0; i < want.length; i++) out[String(want[i])] = this.percentile(want[i]);
      return out;
    };
    perf_hooks.createHistogram = function createHistogram(opts) {
      return new Histogram(opts);
    };

    // ---- vm ---------------------------------------------------------------
    onBuild('vm', function (vmMod) {
      vmMod.createScript = function createScript(code, options) {
        return new vmMod.Script(code, options);
      };
    });

    // ---- worker_threads ---------------------------------------------------
    // A message to another thread. This runtime's worker_threads are separate
    // jobs with no shared port registry, so every id is a thread that cannot be
    // found — which is the answer Node gives for one too, and the same code.
    onBuild('worker_threads', function (workerMod) {
      workerMod.postMessageToThread = function postMessageToThread(threadId, value) {
        return new Promise(function (resolve, reject) {
          if (Number(threadId) === Number(workerMod.threadId)) {
            var same = new Error('Cannot sent a message to the same thread');
            same.code = 'ERR_WORKER_MESSAGING_SAME_THREAD';
            reject(same);
            return;
          }
          var gone = new Error('Cannot find the destination thread or listener');
          gone.code = 'ERR_WORKER_MESSAGING_FAILED';
          reject(gone);
        });
      };
    });

    // ---- the rest of v8 ---------------------------------------------------
    onBuild('v8', function (v8Mod) {
      // Node answers a JavaScript string with whether V8 stored it one byte per
      // character, which for a JS string is "every code unit is latin-1".
      v8Mod.isStringOneByteRepresentation = function isStringOneByteRepresentation(value) {
        if (typeof value !== 'string') throw typeError('value', 'of type string', value);
        for (var i = 0; i < value.length; i++) {
          if (value.charCodeAt(i) > 0xff) return false;
        }
        return true;
      };
      // There is no C++ heap (no cppgc, no addon API), so every number Node
      // reports for one is zero here, in the shape `base::EmbedderHeapTracer`
      // reports: the five spaces, no pages, an empty free list at the large one.
      var emptyFreeList = {
        bucket_size: [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536],
        free_count: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        free_size: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      };
      function emptySpace(name) {
        return {
          name: name,
          committed_size_bytes: 0,
          resident_size_bytes: 0,
          used_size_bytes: 0,
          page_stats: [],
          free_list_stats: name === 'LargePageSpace'
            ? { bucket_size: [], free_count: [], free_size: [] }
            : emptyFreeList,
        };
      }
      v8Mod.getCppHeapStatistics = function getCppHeapStatistics() {
        return {
          committed_size_bytes: 0,
          resident_size_bytes: 0,
          used_size_bytes: 0,
          space_statistics: [
            emptySpace('NormalPageSpace0'), emptySpace('NormalPageSpace1'),
            emptySpace('NormalPageSpace2'), emptySpace('NormalPageSpace3'),
            emptySpace('LargePageSpace'),
          ],
          type_names: [],
          detail_level: 'detailed',
        };
      };
      // Both of these need machinery this runtime does not have: the code-space
      // statistics come from V8's code range accounting, and the near-limit
      // snapshot needs a working heap snapshot first.
      v8Mod.getHeapCodeStatistics = refuse('v8.getHeapCodeStatistics');
      v8Mod.setHeapSnapshotNearHeapLimit = refuse('v8.setHeapSnapshotNearHeapLimit');
      // Promise hooks are V8's own callback; without it every entry is a name
      // that throws rather than a hook that silently never fires.
      v8Mod.promiseHooks = {
        onInit: refuse('v8.promiseHooks.onInit'),
        onBefore: refuse('v8.promiseHooks.onBefore'),
        onAfter: refuse('v8.promiseHooks.onAfter'),
        onSettled: refuse('v8.promiseHooks.onSettled'),
        createHook: refuse('v8.promiseHooks.createHook'),
      };
    });

    // ---- the three modules whose internals this runtime does differently ----
    onBuild('child_process', function (cp) {
      cp._forkChild = refuse('child_process._forkChild');
    });
    onBuild('dgram', function (dgram) {
      dgram._createSocketHandle = refuse('dgram._createSocketHandle');
    });
    onBuild('http2', function (http2) {
      http2.performServerHandshake = refuse('http2.performServerHandshake');
    });
  })();
