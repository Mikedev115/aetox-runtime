  // HTTP/2. The frame layer and HPACK are the `h2` crate on one driver thread
  // per connection (rust/src/http2.rs); this layer is Node's shape over that
  // event queue: a session is keyed by the id the native side reports, a
  // stream by the local id this side chose, and every stream event carries
  // `localId\0payload` on the same queue the sockets use.
  var http2Built = null;
  function http2Module() {
    if (http2Built === null) built('http2', (http2Built = makeHttp2()));
    return http2Built;
  }

  function makeHttp2() {
    var t = netTable();
    var net = netModule();
    var Stream = streamModule().Stream;

    // ---- constants -----------------------------------------------------
    // The names Node exports, with Node's values: an h2 error code is a number
    // a peer sends, and a header name constant is the spelling on the wire.
    var constants = {
      NGHTTP2_NO_ERROR: 0,
      NGHTTP2_PROTOCOL_ERROR: 1,
      NGHTTP2_INTERNAL_ERROR: 2,
      NGHTTP2_FLOW_CONTROL_ERROR: 3,
      NGHTTP2_SETTINGS_TIMEOUT: 4,
      NGHTTP2_STREAM_CLOSED: 5,
      NGHTTP2_FRAME_SIZE_ERROR: 6,
      NGHTTP2_REFUSED_STREAM: 7,
      NGHTTP2_CANCEL: 8,
      NGHTTP2_COMPRESSION_ERROR: 9,
      NGHTTP2_CONNECT_ERROR: 10,
      NGHTTP2_ENHANCE_YOUR_CALM: 11,
      NGHTTP2_INADEQUATE_SECURITY: 12,
      NGHTTP2_HTTP_1_1_REQUIRED: 13,
      NGHTTP2_SESSION_SERVER: 0,
      NGHTTP2_SESSION_CLIENT: 1,
      NGHTTP2_FLAG_NONE: 0,
      NGHTTP2_FLAG_END_STREAM: 1,
      NGHTTP2_FLAG_END_HEADERS: 4,
      NGHTTP2_FLAG_ACK: 1,
      NGHTTP2_FLAG_PADDED: 8,
      NGHTTP2_FLAG_PRIORITY: 32,
      NGHTTP2_DEFAULT_WEIGHT: 16,
      NGHTTP2_MAX_WEIGHT: 256,
      NGHTTP2_MIN_WEIGHT: 1,
      NGHTTP2_MAX_WINDOW_SIZE: 2147483647,
      NGHTTP2_INITIAL_WINDOW_SIZE: 65535,
      NGHTTP2_INITIAL_CONNECTION_WINDOW_SIZE: 65535,
      NGHTTP2_DEFAULT_HEADER_TABLE_SIZE: 4096,
      HTTP2_HEADER_STATUS: ':status',
      HTTP2_HEADER_METHOD: ':method',
      HTTP2_HEADER_AUTHORITY: ':authority',
      HTTP2_HEADER_SCHEME: ':scheme',
      HTTP2_HEADER_PATH: ':path',
      HTTP2_HEADER_PROTOCOL: ':protocol',
      DEFAULT_SETTINGS_HEADER_TABLE_SIZE: 4096,
      DEFAULT_SETTINGS_ENABLE_PUSH: 1,
      DEFAULT_SETTINGS_MAX_CONCURRENT_STREAMS: 4294967295,
      DEFAULT_SETTINGS_INITIAL_WINDOW_SIZE: 65535,
      DEFAULT_SETTINGS_MAX_FRAME_SIZE: 16384,
      DEFAULT_SETTINGS_MAX_HEADER_LIST_SIZE: 65535,
      DEFAULT_SETTINGS_ENABLE_CONNECT_PROTOCOL: 0,
      MAX_MAX_FRAME_SIZE: 16777215,
      MIN_MAX_FRAME_SIZE: 16384,
      MAX_INITIAL_WINDOW_SIZE: 2147483647,
      NGHTTP2_SETTINGS_HEADER_TABLE_SIZE: 1,
      NGHTTP2_SETTINGS_ENABLE_PUSH: 2,
      NGHTTP2_SETTINGS_MAX_CONCURRENT_STREAMS: 3,
      NGHTTP2_SETTINGS_INITIAL_WINDOW_SIZE: 4,
      NGHTTP2_SETTINGS_MAX_FRAME_SIZE: 5,
      NGHTTP2_SETTINGS_MAX_HEADER_LIST_SIZE: 6,
      NGHTTP2_SETTINGS_ENABLE_CONNECT_PROTOCOL: 8,
    };
    var METHODS = ['GET', 'POST', 'PUT', 'DELETE', 'CONNECT', 'OPTIONS', 'TRACE', 'PATCH', 'HEAD'];
    for (var mi = 0; mi < METHODS.length; mi++) {
      constants['HTTP2_METHOD_' + METHODS[mi]] = METHODS[mi];
    }
    var HEADER_NAMES = [
      'ACCEPT', 'ACCEPT_CHARSET', 'ACCEPT_ENCODING', 'ACCEPT_LANGUAGE',
      'ACCEPT_RANGES', 'ACCESS_CONTROL_ALLOW_CREDENTIALS',
      'ACCESS_CONTROL_ALLOW_HEADERS', 'ACCESS_CONTROL_ALLOW_METHODS',
      'ACCESS_CONTROL_ALLOW_ORIGIN', 'ACCESS_CONTROL_EXPOSE_HEADERS',
      'ACCESS_CONTROL_MAX_AGE', 'ACCESS_CONTROL_REQUEST_HEADERS',
      'ACCESS_CONTROL_REQUEST_METHOD', 'AGE', 'ALLOW', 'AUTHORIZATION',
      'CACHE_CONTROL', 'CONNECTION', 'CONTENT_DISPOSITION', 'CONTENT_ENCODING',
      'CONTENT_LANGUAGE', 'CONTENT_LENGTH', 'CONTENT_LOCATION', 'CONTENT_RANGE',
      'CONTENT_TYPE', 'COOKIE', 'DATE', 'ETAG', 'EXPECT', 'EXPIRES', 'FORWARDED',
      'FROM', 'HOST', 'IF_MATCH', 'IF_MODIFIED_SINCE', 'IF_NONE_MATCH',
      'IF_RANGE', 'IF_UNMODIFIED_SINCE', 'LAST_MODIFIED', 'LINK', 'LOCATION',
      'MAX_FORWARDS', 'ORIGIN', 'PRAGMA', 'PROXY_AUTHENTICATE',
      'PROXY_AUTHORIZATION', 'RANGE', 'REFERER', 'REFRESH', 'RETRY_AFTER',
      'SERVER', 'SET_COOKIE', 'STRICT_TRANSPORT_SECURITY', 'TE', 'TRAILER',
      'TRANSFER_ENCODING', 'UPGRADE', 'UPGRADE_INSECURE_REQUESTS',
      'USER_AGENT', 'VARY', 'VIA', 'WARNING', 'WWW_AUTHENTICATE',
    ];
    for (var hi = 0; hi < HEADER_NAMES.length; hi++) {
      constants['HTTP2_HEADER_' + HEADER_NAMES[hi]] =
        HEADER_NAMES[hi].toLowerCase().replace(/_/g, '-');
    }
    // Node's marker for a header value that must never be indexed into the
    // HPACK table. `h2` decides that itself, so the symbol is exported for a
    // caller that sets it and carries no behaviour here.
    var sensitiveHeaders = typeof Symbol === 'function' ? Symbol('nodejs.http2.sensitiveHeaders') : '__sensitiveHeaders';

    function getDefaultSettings() {
      return {
        headerTableSize: 4096,
        enablePush: true,
        initialWindowSize: 65535,
        maxFrameSize: 16384,
        maxConcurrentStreams: 4294967295,
        maxHeaderListSize: 65535,
        enableConnectProtocol: false,
      };
    }

    // ---- header helpers ------------------------------------------------
    // Node's object in, `[["name","value"], ...]` out: the order is kept and a
    // repeated header keeps every value it was given.
    function toHeaderPairs(headers) {
      var out = [];
      if (!headers || typeof headers !== 'object') return out;
      var keys = Object.keys(headers);
      for (var i = 0; i < keys.length; i++) {
        var k = keys[i];
        var v = headers[k];
        if (v === undefined || v === null) continue;
        if (Array.isArray(v)) {
          for (var j = 0; j < v.length; j++) out.push([k, String(v[j])]);
        } else {
          out.push([k, String(v)]);
        }
      }
      return out;
    }

    // `:status` is a number in Node's headers object, every other value a
    // string; a repeated header keeps every value it was given.
    function fromHeaderPairs(pairs) {
      var o = {};
      for (var i = 0; i < pairs.length; i++) {
        var k = pairs[i][0];
        var v = k === ':status' ? Number(pairs[i][1]) : pairs[i][1];
        if (o[k] === undefined) o[k] = v;
        else if (Array.isArray(o[k])) o[k].push(v);
        else o[k] = [o[k], v];
      }
      return o;
    }

    function hasPseudo(pairs, name) {
      for (var i = 0; i < pairs.length; i++) if (pairs[i][0] === name) return true;
      return false;
    }

    // "localId\0rest" — the id first, then whatever the event carries.
    function splitLocal(data) {
      var i = data.indexOf('\0');
      if (i < 0) return [parseInt(data, 10) || 0, ''];
      return [parseInt(data.slice(0, i), 10) || 0, data.slice(i + 1)];
    }

    function h2Error(code, msg) {
      var e = new Error(msg);
      e.code = code;
      return e;
    }

    // ---- streams -------------------------------------------------------
    // One h2 stream. `_local` is the id this side chose (the client picks it
    // so `request()` can answer synchronously; the driver picks it for a
    // server stream and reports it on the first event), `_id` is the wire id.
    function Http2Stream(session, local, real) {
      EE.call(this);
      this.session = session;
      this._local = local;
      this._id = real || 0;
      this.rstCode = undefined;
      this.aborted = false;
      this.closed = false;
      this.destroyed = false;
      this.pending = true;
      this.readable = true;
      this.writable = true;
      this.headersSent = false;
      this.sentTrailers = false;
      this._sentEnd = false;
      this._decoder = null;
      this._paused = false;
      this._held = [];
      this._headers = null;
    }
    Object.setPrototypeOf(Http2Stream.prototype, EE.prototype);
    Http2Stream.prototype.constructor = Http2Stream;
    Object.defineProperty(Http2Stream.prototype, 'id', {
      configurable: true,
      get: function () {
        return this._id;
      },
    });

    Http2Stream.prototype.setEncoding = function (enc) {
      this._decoder = new StringDecoder(String(enc || 'utf8'));
      return this;
    };
    Http2Stream.prototype.pause = function () {
      this._paused = true;
      return this;
    };
    Http2Stream.prototype.resume = function () {
      if (!this._paused) return this;
      this._paused = false;
      while (this._held.length) this._deliver(this._held.shift());
      return this;
    };
    Http2Stream.prototype.isPaused = function () {
      return this._paused;
    };
    Http2Stream.prototype.setTimeout = function (ms, cb) {
      if (typeof cb === 'function') this.once('timeout', cb);
      return this;
    };
    Http2Stream.prototype._deliver = function (u8) {
      if (!u8.length) return;
      if (this._decoder) {
        var s = this._decoder.write(netBuf(u8));
        if (s) this.emit('data', s);
      } else {
        this.emit('data', netBuf(u8));
      }
    };

    Http2Stream.prototype.write = function (chunk, enc, cb) {
      if (this._sentEnd || this.destroyed) {
        if (typeof cb === 'function') queueMicrotask(cb);
        return false;
      }
      var u8 = toBytesOf(chunk, enc);
      N.h2Write(this.session._id, this._local, b2s(u8));
      if (typeof cb === 'function') queueMicrotask(cb);
      return true;
    };

    Http2Stream.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (chunk !== null && chunk !== undefined) this.write(chunk, enc);
      if (!this._sentEnd && !this.destroyed) {
        this._sentEnd = true;
        this.writable = false;
        N.h2End(this.session._id, this._local);
      }
      var self = this;
      queueMicrotask(function () {
        self.emit('finish');
        if (typeof cb === 'function') cb();
      });
      return this;
    };

    // An additional HEADERS block. `h2` spells it `send_trailers`, so the
    // stream's send half closes with it — which is what a trailer block is.
    Http2Stream.prototype.additionalHeaders = function (headers) {
      if (!this.headersSent) {
        throw h2Error('ERR_HTTP2_HEADERS_SENT', 'Additional headers require the response to be initiated.');
      }
      var pairs = toHeaderPairs(headers);
      this.sentTrailers = true;
      N.h2Trailers(this.session._id, this._local, JSON.stringify(pairs));
      return this;
    };

    Http2Stream.prototype.close = function (code, cb) {
      if (typeof code === 'function') {
        cb = code;
        code = undefined;
      }
      if (cb) this.once('close', cb);
      if (this.closed) return;
      this.rstCode = code === undefined ? constants.NGHTTP2_NO_ERROR : code;
      if (!this._sentEnd) {
        this._sentEnd = true;
        N.h2Reset(this.session._id, this._local, this.rstCode);
      }
      return this;
    };
    Http2Stream.prototype.destroy = Http2Stream.prototype.close;

    Http2Stream.prototype._onData = function (latin1) {
      if (this.closed) return;
      this.pending = false;
      var u8 = s2b(latin1);
      if (this._paused || this.listenerCount('data') === 0) this._held.push(u8);
      else this._deliver(u8);
    };
    Http2Stream.prototype._onTrailers = function (headers) {
      this.emit('trailers', headers, this._flagsOf(headers));
    };
    Http2Stream.prototype._flagsOf = function () {
      return 1; // NGHTTP2_FLAG_END_STREAM on the block that carried it
    };
    Http2Stream.prototype._onEnd = function () {
      if (this._ended) return;
      this._ended = true;
      this.readable = false;
      while (this._held.length) this._deliver(this._held.shift());
      this.emit('end');
    };
    Http2Stream.prototype._onClose = function () {
      if (this.closed) return;
      this.closed = true;
      this.readable = false;
      this.writable = false;
      delete this.session._streams[this._local];
      if (this.rstCode === undefined) this.rstCode = constants.NGHTTP2_NO_ERROR;
      this.emit('close', this.rstCode);
      this.session._maybeFinish();
    };
    Http2Stream.prototype._onError = function (e) {
      this.emit('error', e);
    };

    function ServerHttp2Stream(session, local, real) {
      Http2Stream.call(this, session, local, real);
      this.pushAllowed = false;
    }
    Object.setPrototypeOf(ServerHttp2Stream.prototype, Http2Stream.prototype);
    ServerHttp2Stream.prototype.constructor = ServerHttp2Stream;

    ServerHttp2Stream.prototype.respond = function (headers, options) {
      if (this.headersSent) {
        throw h2Error('ERR_HTTP2_HEADERS_SENT', 'Response has already been initiated.');
      }
      var pairs = toHeaderPairs(headers);
      if (!hasPseudo(pairs, ':status')) pairs.unshift([':status', '200']);
      var end = !!(options && options.endStream);
      this.headersSent = true;
      if (end) {
        this._sentEnd = true;
        this.writable = false;
      }
      N.h2Respond(this.session._id, this._local, JSON.stringify(pairs), end);
      return this;
    };

    function ClientHttp2Stream(session, local) {
      Http2Stream.call(this, session, local, 0);
    }
    Object.setPrototypeOf(ClientHttp2Stream.prototype, Http2Stream.prototype);
    ClientHttp2Stream.prototype.constructor = ClientHttp2Stream;

    ClientHttp2Stream.prototype._onResponse = function (headers) {
      this.pending = false;
      this._headers = headers;
      this.emit('response', headers, this._flagsOf(headers));
      this.emit('headers', headers, this._flagsOf(headers));
    };

    // ---- sessions ------------------------------------------------------
    function Http2Session(id, server, secure) {
      EE.call(this);
      this._id = id;
      this._server = server || null;
      this._secure = !!secure;
      this._authority = '';
      this.type = server ? constants.NGHTTP2_SESSION_SERVER : constants.NGHTTP2_SESSION_CLIENT;
      this.connecting = !server;
      this.closed = false;
      this.destroyed = false;
      this.encrypted = this._secure;
      this.alpnProtocol = this._secure ? 'h2' : false;
      this.localSettings = getDefaultSettings();
      this.remoteSettings = getDefaultSettings();
      this.state = {
        effectiveLocalWindowSize: 65535,
        effectiveRecvDataLength: 0,
        nextStreamID: 1,
        lastProcStreamID: 0,
        deflateDynamicTableSize: 4096,
        inflateDynamicTableSize: 4096,
      };
      this._streams = Object.create(null);
      this._nextLocal = 1;
      this._closeEmitted = false;
      this._closing = false;
    }
    Object.setPrototypeOf(Http2Session.prototype, EE.prototype);
    Http2Session.prototype.constructor = Http2Session;

    Http2Session.prototype.ref = function () {
      return this;
    };
    Http2Session.prototype.unref = function () {
      return this;
    };
    Http2Session.prototype.setTimeout = function (ms, cb) {
      if (typeof cb === 'function') this.once('timeout', cb);
      return this;
    };

    Http2Session.prototype.close = function (cb) {
      if (cb) this.once('close', cb);
      if (this._closeEmitted || this._closing) return;
      this._closing = true;
      this.closed = true;
      N.h2SessionClose(this._id);
    };

    Http2Session.prototype.destroy = function (err) {
      var self = this;
      if (this._closeEmitted) return;
      this.destroyed = true;
      this.closed = true;
      this._closing = true;
      N.h2SessionClose(this._id);
      if (err) {
        queueMicrotask(function () {
          self.emit('error', err);
        });
      }
    };

    // The stream map is empty and the caller asked to close: the driver has
    // nothing left to wait for, so say so now rather than after a timeout.
    Http2Session.prototype._maybeFinish = function () {
      if (!this._closing) return;
      for (var k in this._streams) return;
      N.h2SessionClose(this._id);
    };

    Http2Session.prototype._onClose = function () {
      if (this._closeEmitted) return;
      this._closeEmitted = true;
      this.closed = true;
      this.destroyed = true;
      this.connecting = false;
      delete t.h2[this._id];
      this.emit('close');
    };

    Http2Session.prototype._ne = function (kind, data) {
      if (kind === 'h2-connect') {
        this.connecting = false;
        this.emit('connect', this);
        return;
      }
      if (kind === 'h2-close') {
        this._onClose();
        return;
      }
      if (kind === 'h2-error') {
        this.emit('error', new Error(data));
        return;
      }
      if (kind === 'h2-stream') {
        var p = splitLocal(data);
        var rest = p[1];
        var bar = rest.indexOf('\0');
        var real = parseInt(bar < 0 ? rest : rest.slice(0, bar), 10) || 0;
        var headers = bar < 0 ? {} : fromHeaderPairs(JSON.parse(rest.slice(bar + 1)));
        var stream = new ServerHttp2Stream(this, p[0], real);
        this._streams[p[0]] = stream;
        // Both on the server, as Node emits them: 'stream' always, and
        // 'request' with the compat objects when anything is listening for
        // it — a handler registered for both is answering twice, and Node
        // throws ERR_HTTP2_HEADERS_SENT on the second one too.
        if (this._server) this._server.emit('stream', stream, headers);
        if (this._server && this._server.listenerCount('request') > 0) {
          this._server.emit('request', new Http2ServerRequest(stream, headers), new Http2ServerResponse(stream));
        }
        return;
      }
      var q = splitLocal(data);
      var s = this._streams[q[0]];
      if (!s) return;
      if (kind === 'h2-stream-open') s._id = parseInt(q[1], 10) || 0;
      else if (kind === 'h2-response') s._onResponse(fromHeaderPairs(JSON.parse(q[1])));
      else if (kind === 'h2-trailers') s._onTrailers(fromHeaderPairs(JSON.parse(q[1])));
      else if (kind === 'h2-data') s._onData(q[1]);
      else if (kind === 'h2-end') s._onEnd();
      else if (kind === 'h2-stream-close') s._onClose();
      else if (kind === 'h2-stream-error') s._onError(new Error(q[1]));
    };

    function ClientHttp2Session(id, secure) {
      Http2Session.call(this, id, null, secure);
    }
    Object.setPrototypeOf(ClientHttp2Session.prototype, Http2Session.prototype);
    ClientHttp2Session.prototype.constructor = ClientHttp2Session;

    ClientHttp2Session.prototype.request = function (headers, options) {
      options = options || {};
      var pairs = toHeaderPairs(headers);
      if (!hasPseudo(pairs, ':method')) pairs.unshift([':method', 'GET']);
      if (!hasPseudo(pairs, ':path')) pairs.unshift([':path', '/']);
      if (!hasPseudo(pairs, ':scheme')) pairs.unshift([':scheme', this._secure ? 'https' : 'http']);
      if (!hasPseudo(pairs, ':authority') && this._authority) {
        pairs.unshift([':authority', this._authority]);
      }
      var local = this._nextLocal++;
      var stream = new ClientHttp2Stream(this, local);
      this._streams[local] = stream;
      var end = !!options.endStream;
      if (end) {
        stream._sentEnd = true;
        stream.writable = false;
      }
      N.h2Request(this._id, local, JSON.stringify(pairs), end);
      return stream;
    };

    function ServerHttp2Session(id, server, secure) {
      Http2Session.call(this, id, server, secure);
    }
    Object.setPrototypeOf(ServerHttp2Session.prototype, Http2Session.prototype);
    ServerHttp2Session.prototype.constructor = ServerHttp2Session;

    function connect(authority, options, listener) {
      if (typeof options === 'function') {
        listener = options;
        options = {};
      }
      options = options || {};
      var U = G.__aetoxBuiltins.url.URL;
      var u = new U(String(authority));
      var secure = u.protocol === 'https:';
      var host = u.hostname || '127.0.0.1';
      var port = Number(u.port) || (secure ? 443 : 80);
      var opts = {
        ca: caText(options.ca || ''),
        rejectUnauthorized: options.rejectUnauthorized === undefined ? true : !!options.rejectUnauthorized,
        servername: options.servername || '',
        secure: secure,
      };
      var id = N.h2Connect(host, port, JSON.stringify(opts));
      var session = new ClientHttp2Session(id, secure);
      session._authority = u.host;
      t.h2[id] = session;
      if (typeof listener === 'function') session.once('connect', listener);
      return session;
    }

    // ---- servers -------------------------------------------------------
    function Server(opts, handler) {
      if (!(this instanceof Server)) return new Server(opts, handler);
      if (typeof opts === 'function') {
        handler = opts;
        opts = {};
      }
      EE.call(this);
      this._opts = opts || {};
      this._id = 0;
      this._secure = false;
      this._host = null;
      this._port = 0;
      this.listening = false;
      this._closeEmitted = false;
      if (typeof handler === 'function') this.on('stream', handler);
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
        cb = typeof b === 'function' ? b : null;
      } else if (typeof a === 'number' || typeof a === 'string') {
        port = Number(a) || 0;
        if (typeof b === 'function') cb = b;
        else {
          host = b || null;
          if (typeof c === 'function') cb = c;
        }
      }
      host = host || '127.0.0.1';
      this._host = host;
      this._port = port;
      if (cb) this.once('listening', cb);
      var opts = {
        cert: caText(this._opts.cert || ''),
        key: caText(this._opts.key || ''),
        allowHTTP1: !!this._opts.allowHTTP1,
        secure: this._secure,
      };
      this._id = N.h2Listen(host, port, JSON.stringify(opts));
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
      if (cb) this.once('close', cb);
      if (this._id) N.netClose(this._id);
      return this;
    };

    Server.prototype.ref = function () {
      return this;
    };
    Server.prototype.unref = function () {
      return this;
    };
    Server.prototype.setTimeout = function () {
      return this;
    };

    Server.prototype._ne = function (kind, data) {
      var self = this;
      if (kind === 'listen') {
        this._port = parseInt(data, 10) || 0;
        this.listening = true;
        this.emit('listening');
        return;
      }
      if (kind === 'h2-session') {
        var p = splitLocal(data);
        var session = new ServerHttp2Session(p[0], this, this._secure);
        t.h2[p[0]] = session;
        this.emit('session', session);
        return;
      }
      if (kind === 'connection') {
        // `allowHTTP1`: the handshake agreed on HTTP/1.1, so the request is
        // answered by the parser the http server already has, on this socket.
        var bar = data.indexOf('|');
        var sid = parseInt(bar < 0 ? data : data.slice(0, bar), 10) || 0;
        var peer = bar < 0 ? null : splitAddr(data.slice(bar + 1));
        var sock = new net.Socket();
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
        var http = httpModule();
        new http._Conn(
          {
            emit: function (ev, a1, a2) {
              self.emit(ev, a1, a2);
            },
            listenerCount: function (ev) {
              return self.listenerCount(ev);
            },
          },
          sock
        );
        return;
      }
      if (kind === 'tls-error') {
        this.emit('tlsClientError', new Error(data));
        return;
      }
      if (kind === 'error') {
        this.emit('error', new Error(data));
        return;
      }
      if (kind === 'close') {
        this.listening = false;
        delete t.servers[this._id];
        if (!this._closeEmitted) {
          this._closeEmitted = true;
          this.emit('close');
        }
      }
    };

    function createSecureServer(opts, handler) {
      var s = new Server(opts, handler);
      s._secure = true;
      return s;
    }
    function createServer(opts, handler) {
      return new Server(opts, handler);
    }

    // ---- the HTTP/1-style surface over a stream -------------------------
    // Node offers these so a handler written for `http` works unchanged; the
    // bytes still travel as an HTTP/2 stream underneath.
    function Http2ServerRequest(stream, headers) {
      EE.call(this);
      var self = this;
      this.stream = stream;
      this.headers = headers;
      this.rawHeaders = [];
      for (var k in headers) {
        if (!Object.prototype.hasOwnProperty.call(headers, k)) continue;
        this.rawHeaders.push(k, headers[k]);
      }
      this.method = headers[':method'];
      this.url = headers[':path'] || '';
      this.authority = headers[':authority'];
      this.scheme = headers[':scheme'];
      this.httpVersion = '2.0';
      this.httpVersionMajor = 2;
      this.httpVersionMinor = 0;
      this.complete = false;
      this.aborted = false;
      this.socket = null;
      stream.on('data', function (c) {
        self.emit('data', c);
      });
      stream.on('end', function () {
        self.complete = true;
        self.emit('end');
      });
      stream.on('error', function (e) {
        self.emit('error', e);
      });
    }
    Object.setPrototypeOf(Http2ServerRequest.prototype, EE.prototype);
    Http2ServerRequest.prototype.constructor = Http2ServerRequest;
    Http2ServerRequest.prototype.setTimeout = function () {
      return this;
    };

    function Http2ServerResponse(stream) {
      EE.call(this);
      this.stream = stream;
      this.statusCode = 200;
      this.statusMessage = undefined;
      this.headersSent = false;
      this.finished = false;
      this.writableEnded = false;
      this.sendDate = true;
      this._headers = Object.create(null);
    }
    Object.setPrototypeOf(Http2ServerResponse.prototype, EE.prototype);
    Http2ServerResponse.prototype.constructor = Http2ServerResponse;

    Http2ServerResponse.prototype.setHeader = function (k, v) {
      this._headers[String(k).toLowerCase()] = v;
      return this;
    };
    Http2ServerResponse.prototype.getHeader = function (k) {
      return this._headers[String(k).toLowerCase()];
    };
    Http2ServerResponse.prototype.hasHeader = function (k) {
      return this._headers[String(k).toLowerCase()] !== undefined;
    };
    Http2ServerResponse.prototype.removeHeader = function (k) {
      delete this._headers[String(k).toLowerCase()];
    };
    Http2ServerResponse.prototype.writeHead = function (status, msg, headers) {
      if (typeof status === 'object' && status !== null) {
        headers = status;
      } else {
        this.statusCode = Number(status) || this.statusCode;
        if (typeof msg === 'string') this.statusMessage = msg;
        else headers = msg;
      }
      if (headers) {
        for (var k in headers) {
          if (Object.prototype.hasOwnProperty.call(headers, k)) this.setHeader(k, headers[k]);
        }
      }
      return this;
    };
    Http2ServerResponse.prototype._sendHead = function () {
      if (this.headersSent) return;
      this.headersSent = true;
      var h = { ':status': this.statusCode };
      for (var k in this._headers) h[k] = this._headers[k];
      this.stream.respond(h);
    };
    Http2ServerResponse.prototype.flushHeaders = function () {
      this._sendHead();
      return this;
    };
    Http2ServerResponse.prototype.write = function (chunk, enc, cb) {
      this._sendHead();
      return this.stream.write(chunk, enc, cb);
    };
    Http2ServerResponse.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      this._sendHead();
      this.finished = true;
      this.writableEnded = true;
      this.stream.end(chunk, enc, cb);
      return this;
    };
    Http2ServerResponse.prototype.setTimeout = function () {
      return this;
    };
    Http2ServerResponse.prototype.addTrailers = function (headers) {
      this.stream.additionalHeaders(headers);
      return this;
    };

    return {
      connect: connect,
      createServer: createServer,
      createSecureServer: createSecureServer,
      Http2Session: Http2Session,
      ServerHttp2Session: ServerHttp2Session,
      ClientHttp2Session: ClientHttp2Session,
      Http2Stream: Http2Stream,
      ServerHttp2Stream: ServerHttp2Stream,
      ClientHttp2Stream: ClientHttp2Stream,
      Http2Server: Server,
      Http2SecureServer: Server,
      Http2ServerRequest: Http2ServerRequest,
      Http2ServerResponse: Http2ServerResponse,
      constants: constants,
      sensitiveHeaders: sensitiveHeaders,
      getDefaultSettings: getDefaultSettings,
      getPackedSettings: function (settings) {
        return JSON.stringify(settings || {});
      },
      getUnpackedSettings: function (buf) {
        try {
          return JSON.parse(String(buf));
        } catch (e) {
          return {};
        }
      },
    };
  }

