  // -------------------------------------------------------------- sockets
  // net, http, https, tls and dns. Every one is built on first use, like
  // `stream`: the floor corpus imports none of them, and the per-file budget in
  // docs/RUN-02.md §5 counts the prelude of every job.
  //
  // The boundary is the same one Bun draws. A socket thread owns the socket and
  // does the blocking read/write; it never calls into V8. It pushes an event
  // ({id, kind, data}) onto a queue the host drains inside its own event loop,
  // and calls `globalThis.__aetoxNetEvent(id, kind, latin1Data)` there. `data`
  // is one byte per character, the convention `latin1()` in the prelude and
  // `raw_bytes()` in native.rs already use for fs.
  var netTables = null;
  function netTable() {
    if (netTables === null) {
      netTables = {
        sockets: Object.create(null),
        servers: Object.create(null),
        lookups: Object.create(null),
        children: Object.create(null),
        watches: Object.create(null),
        udp: Object.create(null),
        // HTTP/2 sessions: the driver thread pushes `h2-*` events for these
        // ids, and the session object is what receives them.
        h2: Object.create(null),
      };
    }
    return netTables;
  }
  // The one function the host calls. Installed here, not in makeNet(), because
  // `dns.lookup` rides the same queue and must not depend on `net` being built.
  G.__aetoxNetEvent = G.__aetoxTicked(function (id, kind, data) {
    var t = netTable();
    // A filesystem watch rides this queue for the same reason a socket does:
    // it is the one thing that wakes the event loop from another thread. The
    // event is `change\0src/App.svelte` — the name first, then the file.
    if (kind === 'watch') {
      var w = t.watches[id];
      if (w) w._ev(data);
      return;
    }
    if (kind === 'lookup') {
      var cb = t.lookups[id];
      if (cb) {
        delete t.lookups[id];
        cb(data);
      }
      return;
    }
    var owner = t.sockets[id] || t.servers[id] || t.children[id] || t.udp[id] || t.h2[id];
    if (owner && owner._ne) owner._ne(kind, data);
  });

  function s2b(s) {
    var u = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) u[i] = s.charCodeAt(i) & 0xff;
    return u;
  }
  // Bytes to a one-character-per-byte string, in blocks. A character at a time
  // through `+=` builds a rope of one-character pieces, and flattening that is
  // where a 20 MB gzip input or a minified chunk on its way to esbuild spends
  // its time; `fromCharCode` over 8 kB at a time is the same bytes with one
  // copy each.
  function b2s(u8) {
    var n = u8.length;
    if (n <= 8192) {
      var s = '';
      for (var i = 0; i < n; i++) s += String.fromCharCode(u8[i]);
      return s;
    }
    var parts = [];
    for (var j = 0; j < n; j += 8192) {
      parts.push(String.fromCharCode.apply(null, u8.subarray(j, j + 8192)));
    }
    return parts.join('');
  }
  function netBuf(u8) {
    return G.__aetoxSetBuf ? G.__aetoxSetBuf(u8) : u8;
  }
  function toBytesOf(v, enc) {
    if (v === null || v === undefined) return new Uint8Array(0);
    if (typeof v === 'string') return G.__aetoxToBytes(v, enc || 'utf8');
    if (v instanceof ArrayBuffer) return new Uint8Array(v);
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    return G.__aetoxToBytes(String(v));
  }
  // "127.0.0.1:5555" -> {host, port}; an IPv6 peer arrives as "[::1]:5555".
  function splitAddr(s) {
    var i = s.lastIndexOf(':');
    if (i < 0) return {host: s, port: 0};
    var h = s.slice(0, i);
    if (h.charAt(0) === '[') h = h.slice(1, -1);
    return {host: h, port: parseInt(s.slice(i + 1), 10) || 0};
  }

  var netBuilt = null;
  function netModule() {
    if (netBuilt === null) built('net', (netBuilt = makeNet()));
    return netBuilt;
  }

  function makeNet() {
    var t = netTable();
    var Stream = streamModule().Stream;

    function isIPv4(s) {
      var p = String(s).split('.');
      if (p.length !== 4) return false;
      for (var i = 0; i < 4; i++) {
        if (!/^(0|[1-9][0-9]{0,2})$/.test(p[i])) return false;
        if (parseInt(p[i], 10) > 255) return false;
      }
      return true;
    }
    function isIPv6(s) {
      s = String(s);
      if (s.indexOf(':') < 0) return false;
      if (s.indexOf('::') !== s.lastIndexOf('::')) return false;
      var parts = s.split(':');
      var groups = 0;
      var tail4 = 0;
      for (var i = 0; i < parts.length; i++) {
        if (parts[i] === '') continue;
        if (parts[i].indexOf('.') >= 0) {
          if (i !== parts.length - 1 || !isIPv4(parts[i])) return false;
          tail4 = 1;
          continue;
        }
        if (!/^[0-9a-fA-F]{1,4}$/.test(parts[i])) return false;
        groups++;
      }
      if (tail4) groups += 2;
      if (s.indexOf('::') >= 0) return groups <= 7;
      return groups === 8;
    }
    function isIP(s) {
      if (isIPv4(s)) return 4;
      if (isIPv6(s)) return 6;
      return 0;
    }

    // ---- Socket --------------------------------------------------------
    // EventEmitter with the pieces Node's own socket has. It is not a Duplex:
    // there is no internal buffer to push into, because the read side lives on
    // the socket thread and arrives as 'data' events from the host loop.
    function Socket(opts) {
      if (!(this instanceof Socket)) return new Socket(opts);
      EE.call(this);
      opts = opts || {};
      this._id = 0;
      this.connecting = false;
      this.allowHalfOpen = !!opts.allowHalfOpen;
      this.destroyed = false;
      this.pending = false;
      this.readable = true;
      this.writable = true;
      this.bytesRead = 0;
      this.bytesWritten = 0;
      this.remoteAddress = undefined;
      this.remoteFamily = undefined;
      this.remotePort = undefined;
      this.localAddress = undefined;
      this.localPort = undefined;
      this._encoding = null;
      this._decoder = null;
      this._held = [];
      this._paused = false;
      this._timeout = 0;
      this._timer = null;
      this._endCalled = false;
      this._closeEmitted = false;
      this._hadError = false;
      this.server = null;
      this._serverSide = false;
      this.bufferSize = 0;
      // The two state objects node's stream carries. `ws` reads them directly
      // on close (`this._readableState.endEmitted`), and without them an HMR
      // socket that closes takes the dev server down with a TypeError instead
      // of a disconnect.
      this._readableState = { endEmitted: false, flowing: false };
      this._writableState = { finished: false, errorEmitted: false, ended: false, corked: 0 };
    }
    Socket.prototype.read = function () {
      if (this._held.length) return this._deliverable(this._held.shift());
      return null;
    };
    Socket.prototype._deliverable = function (u8) {
      return netBuf(u8);
    };
    Object.setPrototypeOf(Socket.prototype, Stream.prototype);
    Socket.prototype.constructor = Socket;

    Socket.prototype.setNoDelay = function () {
      return this;
    };
    Socket.prototype.setKeepAlive = function () {
      return this;
    };
    Socket.prototype.ref = function () {
      return this;
    };
    Socket.prototype.unref = function () {
      return this;
    };

    Socket.prototype.setTimeout = function (ms, cb) {
      this._timeout = Number(ms) || 0;
      if (typeof cb === 'function') this.once('timeout', cb);
      this._rearm();
      return this;
    };
    Socket.prototype._rearm = function () {
      var self = this;
      this._clearTimer();
      if (this._timeout > 0 && !this.destroyed) {
        this._timer = G.setTimeout(function () {
          self._timer = null;
          if (self._timeout > 0 && !self.destroyed) self.emit('timeout');
        }, this._timeout);
      }
    };
    Socket.prototype._clearTimer = function () {
      if (this._timer !== null) {
        G.clearTimeout(this._timer);
        this._timer = null;
      }
    };

    Socket.prototype.setEncoding = function (enc) {
      this._encoding = String(enc || 'utf8');
      this._decoder = new StringDecoder(this._encoding);
      return this;
    };
    Socket.prototype.pause = function () {
      this._paused = true;
      return this;
    };
    Socket.prototype.resume = function () {
      if (!this._paused) return this;
      this._paused = false;
      while (this._held.length) this._deliver(this._held.shift());
      return this;
    };
    Socket.prototype.isPaused = function () {
      return this._paused;
    };
    // Node's `socket.unshift`: hand bytes back to the head of the stream, to be
    // read by whoever attaches next. `ws` does exactly this with the bytes that
    // followed an upgrade request's header block (`head`), and then attaches
    // its own 'data' listener on the same turn — so the bytes are delivered on
    // the next turn, when that listener is there to take them.
    Socket.prototype.unshift = function (chunk) {
      var u8 = toBytesOf(chunk);
      if (!u8.length) return true;
      var self = this;
      queueMicrotask(function () {
        if (self.destroyed) return;
        if (self._paused) self._held.unshift(u8);
        else self._deliver(u8);
      });
      return true;
    };

    // Adding a 'data' listener resumes a socket that was holding bytes because
    // nothing was listening — node's stream does this itself, and the hand-over
    // to an upgraded protocol depends on it: `ws` attaches its listener one turn
    // after the upgrade, and the bytes that arrived in between are still there.
    // Writes are never batched here, so `cork`/`uncork` are the two no-ops that
    // mean "I am about to write several things": `ws` bundles a handshake and
    // the frames after it that way.
    Socket.prototype.cork = function () {};
    Socket.prototype.uncork = function () {};
    Socket.prototype.setNoDelay = function () {
      return this;
    };
    Socket.prototype.setKeepAlive = function () {
      return this;
    };
    Socket.prototype._flushHeld = function () {
      if (this._paused) return;
      while (this._held.length) this._deliver(this._held.shift());
    };
    var sockOn = Socket.prototype.on;
    Socket.prototype.on = function (ev, fn) {
      var r = sockOn.call(this, ev, fn);
      if (ev === 'data') {
        var self = this;
        queueMicrotask(function () {
          if (!self.destroyed) self._flushHeld();
        });
      }
      return r;
    };

    Socket.prototype._deliver = function (u8) {
      if (this._decoder) {
        var s = this._decoder.write(netBuf(u8));
        if (s) this.emit('data', s);
      } else {
        this.emit('data', netBuf(u8));
      }
    };

    Socket.prototype.connect = function (a, b, c) {
      var port, host, cb = null;
      if (a && typeof a === 'object') {
        if (typeof b === 'function') cb = b;
        port = a.port;
        host = a.host || a.hostname;
        if (a.path) {
          throw new Error('AetoxUnsupported: net.connect({path}) needs unix domain sockets');
        }
      } else {
        port = a;
        if (typeof b === 'function') cb = b;
        else {
          host = b;
          if (typeof c === 'function') cb = c;
        }
      }
      if (cb) this.once('connect', cb);
      host = host || '127.0.0.1';
      this.connecting = true;
      this._id = N.netConnect(String(host), Number(port) || 0);
      t.sockets[this._id] = this;
      return this;
    };

    // Node keeps writes made before 'connect' and flushes them then. Here the
    // native side already does that: the write channel is unbounded and the
    // writer thread starts only once the connect returns, so ordering holds.
    Socket.prototype.write = function (chunk, enc, cb) {
      // No backpressure accounting: `write()` always answers true. The queue
      // between here and the socket thread is unbounded, so a caller that
      // waits for 'drain' before writing again would wait forever.
      if (this.destroyed || this._endCalled) {
        if (typeof cb === 'function') queueMicrotask(cb);
        return false;
      }
      var payload;
      if (typeof chunk === 'string') {
        var e = enc === null || enc === undefined ? 'utf8' : String(enc).toLowerCase();
        if (e === 'utf8' || e === 'utf-8') payload = chunk;
        else payload = toBytesOf(chunk, enc);
      } else if (chunk instanceof ArrayBuffer || ArrayBuffer.isView(chunk)) {
        payload = chunk;
      } else {
        payload = toBytesOf(chunk, enc);
      }
      var n;
      if (this._id) n = N.netWrite(this._id, payload);
      else n = toBytesOf(payload, enc).length;
      this.bytesWritten += n;
      this._rearm();
      if (typeof cb === 'function') queueMicrotask(cb);
      return true;
    };

    Socket.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (chunk !== null && chunk !== undefined) this.write(chunk, enc);
      if (!this._endCalled) {
        this._endCalled = true;
        this.writable = false;
        if (this._id) N.netEnd(this._id);
        var self = this;
        queueMicrotask(function () {
          if (self._closeEmitted) return;
          self.emit('finish');
          if (typeof cb === 'function') cb();
        });
      } else if (typeof cb === 'function') {
        queueMicrotask(cb);
      }
      return this;
    };

    Socket.prototype.destroy = function (err) {
      if (this.destroyed) return this;
      this.destroyed = true;
      this.connecting = false;
      this.writable = false;
      this._clearTimer();
      if (this._id) N.netDestroy(this._id);
      var self = this;
      if (err) {
        this._hadError = true;
        queueMicrotask(function () {
          self.emit('error', err);
        });
      }
      if (!this._id) {
        queueMicrotask(function () {
          if (self._closeEmitted) return;
          self._closeEmitted = true;
          self.readable = false;
          self.emit('close', !!self._hadError);
        });
      }
      return this;
    };

    Socket.prototype.address = function () {
      return {
        address: this.localAddress || '127.0.0.1',
        family: this.localAddress && this.localAddress.indexOf(':') >= 0 ? 'IPv6' : 'IPv4',
        port: this.localPort || 0,
      };
    };
    Socket.prototype.pipe = function (dest) {
      var self = this;
      this.on('data', function (c) {
        dest.write(c);
      });
      this.on('end', function () {
        if (dest.end) dest.end();
      });
      this.on('error', function (e) {
        if (dest.destroy) dest.destroy(e);
        else if (dest.emit) dest.emit('error', e);
      });
      return dest;
    };

    Socket.prototype._ne = function (kind, data) {
      if (kind === 'open') {
        this.connecting = false;
        var hp = splitAddr(data);
        this.remoteAddress = hp.host;
        this.remoteFamily = hp.host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
        this.remotePort = hp.port;
        if (!this._serverSide) this.emit('connect');
        this.emit('ready');
        return;
      }
      if (kind === 'data') {
        if (this.destroyed) return;
        var u8 = typeof data === 'string'
          ? s2b(data)
          : (data instanceof Uint8Array ? data : new Uint8Array(data));
        this.bytesRead += u8.length;
        this._rearm();
        // A socket with no 'data' listener holds its bytes instead of dropping
        // them (node's socket is paused until something listens), which is what
        // makes the hand-over to `ws` lossless: it attaches its listener on the
        // turn after the upgrade.
        if (this._paused || this.listenerCount('data') === 0) this._held.push(u8);
        else this._deliver(u8);
        return;
      }
      if (kind === 'end') {
        if (this.destroyed) return;
        this.readable = false;
        this._readableState.endEmitted = true;
        while (this._held.length) this._deliver(this._held.shift());
        this.emit('end');
        // The other side has ended; so does this one, once what it has written is out.
        if (!this.allowHalfOpen) this.end();
        return;
      }
      if (kind === 'close') {
        if (this._closeEmitted) return;
        this._closeEmitted = true;
        this.destroyed = true;
        this.connecting = false;
        this.readable = false;
        this.writable = false;
        this._clearTimer();
        delete t.sockets[this._id];
        this.emit('close', !!this._hadError);
        if (this.server && this.server._closeIfOver) this.server._closeIfOver();
        return;
      }
      if (kind === 'error') {
        if (this.destroyed) return;
        this._hadError = true;
        var err = new Error(data);
        err.code = 'ECONNRESET';
        if (data.indexOf('connect ') === 0) err.code = 'ECONNREFUSED';
        this.emit('error', err);
        return;
      }
    };

    // ---- Server --------------------------------------------------------
    // A listening host defaults to 127.0.0.1 and not to every interface: the
    // job's grant names a host, so binding anything else would open a port the
    // caller never asked for. `listen(port, '0.0.0.0')` still works when the
    // grant allows it.
    function Server(opts, cb) {
      if (!(this instanceof Server)) return new Server(opts, cb);
      if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      EE.call(this);
      this._opts = opts || {};
      this.allowHalfOpen = !!this._opts.allowHalfOpen;
      this._id = 0;
      this._host = null;
      this._port = 0;
      this.listening = false;
      this.maxConnections = undefined;
      this.connections = 0;
      this._closeEmitted = false;
      // Set by tls.Server (and https.createServer) before listen: the native
      // listener then handshakes each connection before 'connection' fires.
      this._tls = null;
      if (typeof cb === 'function') this.on('connection', cb);
    }
    Object.setPrototypeOf(Server.prototype, EE.prototype);
    Server.prototype.constructor = Server;

    Server.prototype.listen = function (a, b, c) {
      var port = 0;
      var host = null;
      var cb = null;
      if (a && typeof a === 'object') {
        port = Number(a.port) || 0;
        host = a.host || a.hostname || null;
        if (a.path) {
          throw new Error('AetoxUnsupported: net.Server.listen({path}) needs unix domain sockets');
        }
        cb = typeof b === 'function' ? b : null;
      } else if (typeof a === 'number' || typeof a === 'string') {
        port = Number(a) || 0;
        if (typeof b === 'function') cb = b;
        else {
          host = b || null;
          if (typeof c === 'function') cb = c;
        }
      } else {
        throw new Error('AetoxUnsupported: net.Server.listen(path) needs unix domain sockets');
      }
      host = host || '127.0.0.1';
      this._host = host;
      this._port = port;
      if (cb) this.once('listening', cb);
      this._closeEmitted = false;
      this._id = this._tls
        ? N.netListenTls(host, port, caText(this._tls.cert || ''), caText(this._tls.key || ''))
        : N.netListen(host, port);
      t.servers[this._id] = this;
      return this;
    };

    Server.prototype.address = function () {
      if (!this.listening) return null;
      return {
        address: this._host,
        family: this._host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4',
        port: this._port,
      };
    };

    Server.prototype.close = function (cb) {
      var self = this;
      if (cb) this.once('close', cb);
      if (!this.listening) {
        queueMicrotask(function () {
          if (!self._closeEmitted) {
            self._closeEmitted = true;
            self.emit('close');
          }
        });
        return this;
      }
      this.listening = false;
      if (this._id) N.netClose(this._id);
      // With nobody connected it is closed now: the loop has no reason to wait for
      // the host to say so.
      G.process.nextTick(function () {
        self._closeIfOver();
      });
      return this;
    };

    // Closed is when it takes no more and the last one connected has gone.
    Server.prototype._closeIfOver = function () {
      if (this._closeEmitted || this.listening) return;
      for (var id in t.sockets) if (t.sockets[id].server === this) return;
      delete t.servers[this._id];
      this._closeEmitted = true;
      this.emit('close');
    };

    Server.prototype.ref = function () {
      return this;
    };
    Server.prototype.unref = function () {
      return this;
    };

    Server.prototype._ne = function (kind, data) {
      if (kind === 'tls-error') {
        // Node's name for a client that failed the handshake. The server keeps
        // accepting; without this the error would have nowhere to go.
        this.emit('tlsClientError', new Error(data));
        return;
      }
      if (kind === 'listen') {
        this._port = parseInt(data, 10) || 0;
        this.listening = true;
        this.emit('listening');
        return;
      }
      if (kind === 'connection') {
        // "id|peer", so the new socket already knows its peer when the
        // 'connection' listener runs — as it does in Node.
        var bar = data.indexOf('|');
        var sid = parseInt(bar < 0 ? data : data.slice(0, bar), 10) || 0;
        var peer = bar < 0 ? '' : splitAddr(data.slice(bar + 1));
        var sock = new Socket();
        sock.allowHalfOpen = !!this.allowHalfOpen;
        sock._id = sid;
        sock._serverSide = true;
        sock.connecting = false;
        sock.server = this;
        if (peer && peer.host) {
          sock.remoteAddress = peer.host;
          sock.remoteFamily = peer.host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
          sock.remotePort = peer.port;
        }
        t.sockets[sid] = sock;
        this.connections += 1;
        this.emit('connection', sock);
        return;
      }
      if (kind === 'error') {
        var e = new Error(data);
        var at = /^listen (.*?) (\S+):(\d+): /.exec(data);
        if (at) {
          var known = { 'address in use': ['EADDRINUSE', -4091, 'address already in use'], 'address not available': ['EADDRNOTAVAIL', -4090, 'address not available'], 'permission denied': ['EACCES', -4092, 'permission denied'] }[at[1]];
          if (known) {
            e = new Error('listen ' + known[0] + ': ' + known[2] + ' ' + at[2] + ':' + at[3]);
            e.code = known[0];
            e.errno = known[1];
          }
          e.syscall = 'listen';
          e.address = at[2];
          e.port = Number(at[3]);
        }
        this.emit('error', e);
        return;
      }
      if (kind === 'close') {
        this.listening = false;
        this._closeIfOver();
        return;
      }
    };

    function connect() {
      var s = new Socket();
      return Socket.prototype.connect.apply(s, arguments);
    }

    function createServer(opts, cb) {
      return new Server(opts, cb);
    }

    function BlockList() {
      this._rules = [];
    }
    BlockList.prototype.addAddress = function () {
      return this;
    };
    BlockList.prototype.addRange = function () {
      return this;
    };
    BlockList.prototype.addSubnet = function () {
      return this;
    };
    BlockList.prototype.check = function () {
      return false;
    };

    return {
      Socket: Socket,
      Server: Server,
      Stream: Stream,
      connect: connect,
      createConnection: connect,
      createServer: createServer,
      isIP: isIP,
      isIPv4: isIPv4,
      isIPv6: isIPv6,
      BlockList: BlockList,
      _tables: t,
    };
  }

