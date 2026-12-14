  // ------------------------------------------------------------- http
  var STATUS_CODES = {
    100: 'Continue', 101: 'Switching Protocols', 102: 'Processing',
    200: 'OK', 201: 'Created', 202: 'Accepted', 203: 'Non-Authoritative Information',
    204: 'No Content', 205: 'Reset Content', 206: 'Partial Content',
    300: 'Multiple Choices', 301: 'Moved Permanently', 302: 'Found', 303: 'See Other',
    304: 'Not Modified', 307: 'Temporary Redirect', 308: 'Permanent Redirect',
    400: 'Bad Request', 401: 'Unauthorized', 402: 'Payment Required', 403: 'Forbidden',
    404: 'Not Found', 405: 'Method Not Allowed', 406: 'Not Acceptable',
    407: 'Proxy Authentication Required', 408: 'Request Timeout', 409: 'Conflict',
    410: 'Gone', 411: 'Length Required', 412: 'Precondition Failed',
    413: 'Payload Too Large', 414: 'URI Too Long', 415: 'Unsupported Media Type',
    416: 'Range Not Satisfiable', 417: 'Expectation Failed', 418: "I'm a Teapot",
    422: 'Unprocessable Entity', 425: 'Too Early', 426: 'Upgrade Required',
    428: 'Precondition Required', 429: 'Too Many Requests',
    431: 'Request Header Fields Too Large', 451: 'Unavailable For Legal Reasons',
    500: 'Internal Server Error', 501: 'Not Implemented', 502: 'Bad Gateway',
    503: 'Service Unavailable', 504: 'Gateway Timeout', 505: 'HTTP Version Not Supported',
    511: 'Network Authentication Required',
  };
  var METHODS = ['ACL', 'BIND', 'CHECKOUT', 'CONNECT', 'COPY', 'DELETE', 'GET', 'HEAD',
    'LINK', 'LOCK', 'M-SEARCH', 'MERGE', 'MKACTIVITY', 'MKCALENDAR', 'MKCOL', 'MOVE',
    'NOTIFY', 'OPTIONS', 'PATCH', 'POST', 'PROPFIND', 'PROPPATCH', 'PURGE', 'PUT',
    'REBIND', 'REPORT', 'SEARCH', 'SOURCE', 'SUBSCRIBE', 'TRACE', 'UNBIND', 'UNLINK',
    'UNLOCK', 'UNSUBSCRIBE'];

  function cat2(a, b) {
    var out = new Uint8Array(a.length + b.length);
    out.set(a, 0);
    out.set(b, a.length);
    return out;
  }
  // Index of CRLFCRLF, or -1.
  function headEnd(u8) {
    for (var i = 0; i + 3 < u8.length; i++) {
      if (u8[i] === 13 && u8[i + 1] === 10 && u8[i + 2] === 13 && u8[i + 3] === 10) return i;
    }
    return -1;
  }
  // A header value is spliced into the status line block, so a CR or LF in it
  // would end that block early and let the value write the rest of the
  // response. Node refuses the same bytes (ERR_INVALID_CHAR); refusing them
  // here keeps a value from a request or a file out of the framing.
  var HEADER_TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
  function checkHeader(name, value) {
    if (!HEADER_TOKEN.test(name)) {
      throw new TypeError('ERR_INVALID_HTTP_TOKEN: Header name must be a valid HTTP token ["' + name + '"]');
    }
    var list = Array.isArray(value) ? value : [value];
    for (var i = 0; i < list.length; i++) {
      var v = list[i];
      if (v !== undefined && v !== null && /[\r\n\0]/.test(String(v))) {
        throw new TypeError('ERR_INVALID_CHAR: Invalid character in header content ["' + name + '"]');
      }
    }
  }
  function headLines(text) {
    var lines = text.split('\r\n');
    var out = {headers: {}, rawHeaders: [], lines: lines};
    for (var i = 1; i < lines.length; i++) {
      var line = lines[i];
      if (!line) continue;
      var c = line.indexOf(':');
      if (c < 0) continue;
      var k = line.slice(0, c).trim().toLowerCase();
      var v = line.slice(c + 1).replace(/^[ \t]+/, '').replace(/[ \t]+$/, '');
      out.rawHeaders.push(line.slice(0, c).trim(), v);
      if (out.headers[k] === undefined) out.headers[k] = v;
      else if (k === 'set-cookie') out.headers[k] = [].concat(out.headers[k], v);
      else out.headers[k] = out.headers[k] + ', ' + v;
    }
    return out;
  }

  // De-frames `Transfer-Encoding: chunked`. One instance per message; `push`
  // returns the bytes decoded so far and the bytes it did not consume, so a
  // chunk split across two TCP reads needs no second code path.
  function Chunked() {
    this.state = 'size';
    this.left = 0;
    this.done = false;
  }
  Chunked.prototype.push = function (b) {
    var out = [];
    var err = null;
    for (;;) {
      if (this.state === 'size') {
        var nl = -1;
        for (var i = 0; i + 1 < b.length; i++) {
          if (b[i] === 13 && b[i + 1] === 10) {
            nl = i;
            break;
          }
        }
        if (nl < 0) break;
        var line = b2s(b.subarray(0, nl)).split(';')[0].trim();
        b = b.subarray(nl + 2);
        var size = parseInt(line, 16);
        if (!isFinite(size) || size < 0 || (line !== '' && !/^[0-9a-fA-F]+$/.test(line))) {
          this.done = true;
          err = 'invalid chunk size';
          break;
        }
        if (size === 0) {
          this.state = 'trailer';
          continue;
        }
        this.left = size;
        this.state = 'data';
        continue;
      }
      if (this.state === 'data') {
        if (!b.length) break;
        var take = Math.min(this.left, b.length);
        out.push(b.subarray(0, take));
        b = b.subarray(take);
        this.left -= take;
        if (this.left === 0) this.state = 'crlf';
        continue;
      }
      if (this.state === 'crlf') {
        if (b.length < 2) break;
        b = b.subarray(2);
        this.state = 'size';
        continue;
      }
      if (this.state === 'trailer') {
        if (b.length >= 2 && b[0] === 13 && b[1] === 10) {
          b = b.subarray(2);
          this.done = true;
          this.state = 'done';
          break;
        }
        var e = headEnd(b);
        if (e < 0) break;
        b = b.subarray(e + 4);
        this.done = true;
        this.state = 'done';
        break;
      }
      break;
    }
    var total = 0;
    for (var k = 0; k < out.length; k++) total += out[k].length;
    var joined = new Uint8Array(total);
    var at = 0;
    for (var m = 0; m < out.length; m++) {
      joined.set(out[m], at);
      at += out[m].length;
    }
    return {out: joined, rest: b, error: err};
  };

  var httpBuilt = null;
  function httpModule() {
    if (httpBuilt === null) built('http', (httpBuilt = makeHttp()));
    return httpBuilt;
  }

  function makeHttp() {
    var net = netModule();
    var stream = streamModule();
    var Readable = stream.Readable;
    var Writable = stream.Writable;

    function IncomingMessage(socket) {
      Readable.call(this, {highWaterMark: 0});
      this.socket = socket || null;
      this.connection = this.socket;
      this.httpVersion = '1.1';
      this.httpVersionMajor = 1;
      this.httpVersionMinor = 1;
      this.method = null;
      this.url = '';
      this.headers = {};
      this.rawHeaders = [];
      this.trailers = {};
      this.complete = false;
      this.aborted = false;
      this.statusCode = null;
      this.statusMessage = null;
    }
    Object.setPrototypeOf(IncomingMessage.prototype, Readable.prototype);
    IncomingMessage.prototype.constructor = IncomingMessage;
    IncomingMessage.prototype._read = function () {};

    function ServerResponse(req) {
      Writable.call(this, {highWaterMark: 1 << 20});
      this.req = req || null;
      this.socket = req ? req.socket : null;
      this.connection = this.socket;
      this.statusCode = 200;
      this.statusMessage = undefined;
      this.sendDate = true;
      this.headersSent = false;
      this.finished = false;
      this.writableEnded = false;
      this.chunkedEncoding = false;
      this._headers = Object.create(null);
      this._keepAlive = false;
      this._headSent = false;
      this._conn = null;
      var self = this;
      this._final = function (done) {
        self._finishResponse();
        done();
      };
    }
    Object.setPrototypeOf(ServerResponse.prototype, Writable.prototype);
    ServerResponse.prototype.constructor = ServerResponse;

    ServerResponse.prototype.setHeader = function (k, v) {
      checkHeader(String(k), v);
      if (this.headersSent) {
        throw new Error('ERR_HTTP_HEADERS_SENT: cannot set headers after they are sent to the client');
      }
      this._headers[String(k).toLowerCase()] = [String(k), v];
      return this;
    };
    ServerResponse.prototype.getHeader = function (k) {
      var e = this._headers[String(k).toLowerCase()];
      return e ? e[1] : undefined;
    };
    ServerResponse.prototype.hasHeader = function (k) {
      return this._headers[String(k).toLowerCase()] !== undefined;
    };
    ServerResponse.prototype.removeHeader = function (k) {
      delete this._headers[String(k).toLowerCase()];
    };
    ServerResponse.prototype.getHeaders = function () {
      var o = {};
      for (var k in this._headers) o[k] = this._headers[k][1];
      return o;
    };
    ServerResponse.prototype.getHeaderNames = function () {
      return Object.keys(this._headers);
    };
    ServerResponse.prototype.appendHeader = function (k, v) {
      var e = this._headers[String(k).toLowerCase()];
      if (!e) return this.setHeader(k, v);
      e[1] = [].concat(e[1], v);
      return this;
    };
    ServerResponse.prototype.writeHead = function (status, msg, headers) {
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

    ServerResponse.prototype._write = function (chunk, enc, cb) {
      try {
        this._emitBody(toBytesOf(chunk, enc));
        cb();
      } catch (e) {
        cb(e);
      }
    };

    ServerResponse.prototype._sockWrite = function (x) {
      var s = this.socket;
      if (!s || s.destroyed || s.writable === false) return;
      s.write(x);
    };

    ServerResponse.prototype._sendHead = function () {
      if (this._headSent) return;
      this._headSent = true;
      this.headersSent = true;
      var code = this.statusCode || 200;
      var reason = this.statusMessage !== undefined ? String(this.statusMessage) : STATUS_CODES[code] || 'Unknown';
      var out = 'HTTP/1.1 ' + code + ' ' + reason + '\r\n';
      var seen = Object.create(null);
      for (var k in this._headers) {
        seen[k] = true;
        var pair = this._headers[k];
        var list = Array.isArray(pair[1]) ? pair[1] : [pair[1]];
        for (var i = 0; i < list.length; i++) {
          out += pair[0] + ': ' + String(list[i]) + '\r\n';
        }
      }
      if (!seen.date && this.sendDate) out += 'Date: ' + new Date().toUTCString() + '\r\n';
      if (!seen.connection) out += 'Connection: ' + (this._keepAlive ? 'keep-alive' : 'close') + '\r\n';
      if (this.chunkedEncoding && !seen['transfer-encoding']) {
        out += 'Transfer-Encoding: chunked\r\n';
      }
      out += '\r\n';
      this._sockWrite(out);
    };

    // The first write decides the framing, exactly as Node's does: an explicit
    // Content-Length is honoured, anything else becomes chunked so a handler
    // that streams does not have to buffer its whole body first.
    ServerResponse.prototype._emitBody = function (u8) {
      if (!this._headSent) {
        if (this.getHeader('content-length') === undefined) this.chunkedEncoding = true;
        this._sendHead();
      }
      if (!u8.length) return;
      if (this.chunkedEncoding) {
        this._sockWrite(u8.length.toString(16) + '\r\n');
        this._sockWrite(u8);
        this._sockWrite('\r\n');
      } else {
        this._sockWrite(u8);
      }
    };

    // `res.end(body)` on a response that has not written anything yet knows
    // its whole body, so it answers with Content-Length — the framing Node
    // picks for the common one-shot handler. Only a streaming `write()` first
    // has to fall back to chunked.
    ServerResponse.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (
        chunk !== null &&
        chunk !== undefined &&
        !this._headSent &&
        this.getHeader('content-length') === undefined &&
        !this.chunkedEncoding
      ) {
        this.setHeader('Content-Length', toBytesOf(chunk, enc).length);
      }
      return Writable.prototype.end.call(this, chunk, enc, cb);
    };

    ServerResponse.prototype._finishResponse = function () {
      if (!this._headSent) {
        if (this.getHeader('content-length') === undefined) this.setHeader('content-length', 0);
        this._sendHead();
      }
      if (this.chunkedEncoding) this._sockWrite('0\r\n\r\n');
      this.finished = true;
      this.writableEnded = true;
      if (this._conn) this._conn._responseDone(this);
    };

    ServerResponse.prototype.flushHeaders = function () {
      this._sendHead();
      return this;
    };

    // ---- one connection, one request at a time -------------------------
    // Node parses a pipelined second request while the first is still being
    // answered; this waits for the response to finish. Queued bytes are kept,
    // so a client that pipelines still gets every request answered, in order.
    function Conn(server, sock) {
      var self = this;
      this.server = server;
      this.sock = sock;
      this.buf = new Uint8Array(0);
      this.state = 'head';
      this.req = null;
      this.res = null;
      this.chunked = null;
      this.left = 0;
      this._pumping = false;
      this._again = false;
      this._onData = function (c) {
        self._feed(toBytesOf(c));
      };
      sock.on('data', this._onData);
      sock.on('end', function () {
        self.state = 'closed';
      });
      sock.on('close', function () {
        self.state = 'closed';
      });
      sock.on('error', function () {
        self.state = 'closed';
      });
    }

    Conn.prototype._feed = function (u8) {
      this.buf = this.buf.length ? cat2(this.buf, u8) : u8;
      this._pump();
    };

    Conn.prototype._pump = function () {
      if (this._pumping) {
        this._again = true;
        return;
      }
      this._pumping = true;
      try {
        do {
          this._again = false;
          this._inner();
        } while (this._again && this.state !== 'closed');
      } finally {
        this._pumping = false;
      }
    };

    Conn.prototype._inner = function () {
      while (this.state !== 'closed') {
        if (this.state === 'head') {
          var i = headEnd(this.buf);
          if (i < 0) {
            if (this.buf.length > 65536) this._fail(431);
            return;
          }
          var text = b2s(this.buf.subarray(0, i));
          this.buf = this.buf.subarray(i + 4);
          this._start(text);
          continue;
        }
        if (this.state === 'body') {
          if (!this.buf.length) return;
          if (this.chunked) {
            var r = this.chunked.push(this.buf);
            this.buf = r.rest;
            if (r.out.length) this.req.push(netBuf(r.out));
            if (r.error) {
              this._fail(400);
              return;
            }
            if (this.chunked.done) this._bodyDone();
          } else {
            var take = Math.min(this.left, this.buf.length);
            if (take > 0) {
              this.req.push(netBuf(this.buf.subarray(0, take)));
              this.buf = this.buf.subarray(take);
              this.left -= take;
            }
            if (this.left === 0) this._bodyDone();
          }
          continue;
        }
        return;
      }
    };

    Conn.prototype._start = function (text) {
      var first = text.split('\r\n')[0] || '';
      var m = /^(\S+)\s+(\S+)\s+HTTP\/(\d)\.(\d)$/.exec(first);
      if (!m) {
        this._fail(400);
        return;
      }
      var h = headLines(text);
      // An upgrade is answered by the server's own listener, not by this
      // parser: Node hands it (req, socket, head) — head being the bytes that
      // arrived with the request, after the header block — and stops parsing
      // HTTP on that socket. `ws` (Vite's HMR client) is the caller that
      // matters here, and it reads those bytes before anything else arrives.
      var upgradeHeader = String(h.headers.upgrade || '');
      var wantsUpgrade =
        upgradeHeader !== '' &&
        String(h.headers.connection || '').toLowerCase().indexOf('upgrade') >= 0 &&
        this.server.listenerCount('upgrade') > 0;
      if (wantsUpgrade) {
        var upReq = new IncomingMessage(this.sock);
        upReq.method = m[1];
        upReq.url = m[2];
        upReq.headers = h.headers;
        upReq.rawHeaders = h.rawHeaders;
        upReq.httpVersion = m[3] + '.' + m[4];
        upReq.httpVersionMajor = parseInt(m[3], 10);
        upReq.httpVersionMinor = parseInt(m[4], 10);
        upReq.complete = true;
        var head = this.buf.length ? netBuf(this.buf) : netBuf(new Uint8Array(0));
        this.buf = new Uint8Array(0);
        this.state = 'upgraded';
        this.req = null;
        // This parser lets go of the socket: from here the bytes are the
        // upgraded protocol's, and re-emitting them from inside this same
        // listener is how a socket that echoes ends up recursing into itself.
        this.sock.removeListener('data', this._onData);
        this.server.emit('upgrade', upReq, this.sock, head);
        return;
      }
      var req = new IncomingMessage(this.sock);
      req.method = m[1];
      req.url = m[2];
      req.headers = h.headers;
      req.rawHeaders = h.rawHeaders;
      req.httpVersion = m[3] + '.' + m[4];
      req.httpVersionMajor = parseInt(m[3], 10);
      req.httpVersionMinor = parseInt(m[4], 10);
      var res = new ServerResponse(req);
      res._conn = this;
      this.req = req;
      this.res = res;
      // Keep-alive is the client's call, and HTTP/1.0 has to ask for it.
      var conn = String(h.headers.connection || '').toLowerCase();
      var keep = conn ? conn !== 'close' : req.httpVersion === '1.1';
      res._keepAlive = keep;
      var te = String(h.headers['transfer-encoding'] || '').toLowerCase();
      var cl = h.headers['content-length'];
      if (te.indexOf('chunked') >= 0) {
        this.chunked = new Chunked();
        this.left = 0;
        this.state = 'body';
      } else if (cl !== undefined && parseInt(cl, 10) > 0) {
        this.chunked = null;
        this.left = parseInt(cl, 10);
        this.state = 'body';
      } else {
        this.chunked = null;
        this.left = 0;
        this._emitRequest();
      }
    };

    Conn.prototype._emitRequest = function () {
      this.state = 'busy';
      var req = this.req;
      req.complete = true;
      req.push(null);
      this.server.emit('request', req, this.res);
    };

    Conn.prototype._bodyDone = function () {
      this._emitRequest();
    };

    Conn.prototype._responseDone = function (res) {
      this.req = null;
      this.res = null;
      this.chunked = null;
      this.left = 0;
      if (res._keepAlive && this.state !== 'closed') {
        this.state = 'head';
        this._pump();
      } else {
        this.state = 'closed';
        this.sock.end();
      }
    };

    Conn.prototype._fail = function (status) {
      var res = this.res;
      if (res && !res.headersSent) {
        try {
          res.writeHead(status, {'content-type': 'text/plain', connection: 'close'});
          res._keepAlive = false;
          res.end(STATUS_CODES[status] || 'Error');
          res._conn = null;
        } catch (e) {
          /* the socket is already gone */
        }
      }
      this.state = 'closed';
      this.sock.end();
    };

    // ---- http.Server ---------------------------------------------------
    function Server(opts, handler) {
      if (!(this instanceof Server)) return new Server(opts, handler);
      if (typeof opts === 'function') {
        handler = opts;
        opts = {};
      }
      EE.call(this);
      this._opts = opts || {};
      this._net = net.createServer();
      this.timeout = 0;
      this.keepAliveTimeout = 5000;
      this.headersTimeout = 60000;
      this.requestTimeout = 300000;
      var self = this;
      this._net.on('connection', function (sock) {
        new Conn(self, sock);
      });
      this._net.on('listening', function () {
        self.emit('listening');
      });
      this._net.on('close', function () {
        self.emit('close');
      });
      this._net.on('error', function (e) {
        self.emit('error', e);
      });
      if (typeof handler === 'function') this.on('request', handler);
    }
    Object.setPrototypeOf(Server.prototype, EE.prototype);
    Server.prototype.constructor = Server;
    Server.prototype.listen = function () {
      this._net.listen.apply(this._net, arguments);
      return this;
    };
    Server.prototype.close = function (cb) {
      if (cb) this.once('close', cb);
      this._net.close();
      return this;
    };
    Server.prototype.address = function () {
      return this._net.address();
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

    // ---- http.ClientRequest --------------------------------------------
    function optionOf(input, opts) {
      var o = opts ? Object.assign({}, opts) : {};
      if (input && typeof input === 'object') {
        var merged = {};
        for (var k in input) merged[k] = input[k];
        for (var k2 in o) merged[k2] = o[k2];
        o = merged;
      } else if (typeof input === 'string') {
        var U = G.__aetoxBuiltins.url.URL;
        var u = new U(input);
        o.protocol = u.protocol;
        o.hostname = u.hostname;
        o.port = u.port;
        o.path = u.pathname + u.search;
        o.auth = u.username ? u.username + (u.password ? ':' + u.password : '') : undefined;
      } else if (typeof input === 'number') {
        o.port = input;
      }
      return o;
    }

    function ClientRequest(input, opts, cb) {
      if (!(this instanceof ClientRequest)) return new ClientRequest(input, opts, cb);
      if (typeof opts === 'function') {
        cb = opts;
        opts = null;
      }
      EE.call(this);
      var o = optionOf(input, opts);
      this._reqOpts = o;
      this.method = String(o.method || 'GET').toUpperCase();
      this.path = o.path || '/';
      this.host = o.hostname || o.host || 'localhost';
      this.hostname = this.host;
      this.protocol = o.protocol || 'http:';
      this.port = Number(o.port) || (String(this.protocol) === 'https:' ? 443 : 80);
      // https.request sets this; plain http leaves it null and uses net.connect.
      this._createConnection = o.createConnection || null;
      this.headers = Object.create(null);
      this.headersSent = false;
      this.finished = false;
      this.aborted = false;
      this.res = null;
      this.socket = null;
      this.reusedSocket = false;
      this._chunked = false;
      this._sent = false;
      this._parser = null;
      this._head = null;
      var headers = o.headers || {};
      for (var k in headers) {
        if (Object.prototype.hasOwnProperty.call(headers, k)) this.setHeader(k, headers[k]);
      }
      if (cb) this.once('response', cb);
      this._connect();
    }
    Object.setPrototypeOf(ClientRequest.prototype, EE.prototype);
    ClientRequest.prototype.constructor = ClientRequest;

    ClientRequest.prototype.setHeader = function (k, v) {
      checkHeader(String(k), v);
      if (this.headersSent) {
        throw new Error('ERR_HTTP_HEADERS_SENT: cannot set headers after they are sent');
      }
      this.headers[String(k).toLowerCase()] = [String(k), v];
      return this;
    };
    ClientRequest.prototype.getHeader = function (k) {
      var e = this.headers[String(k).toLowerCase()];
      return e ? e[1] : undefined;
    };
    ClientRequest.prototype.removeHeader = function (k) {
      delete this.headers[String(k).toLowerCase()];
    };
    ClientRequest.prototype.hasHeader = function (k) {
      return this.headers[String(k).toLowerCase()] !== undefined;
    };
    ClientRequest.prototype.setNoDelay = function () {
      return this;
    };
    ClientRequest.prototype.setSocketKeepAlive = function () {
      return this;
    };
    ClientRequest.prototype.setTimeout = function (ms, cb) {
      if (this.socket) this.socket.setTimeout(ms, cb);
      return this;
    };
    ClientRequest.prototype.flushHeaders = function () {
      this._flushHead();
      return this;
    };

    ClientRequest.prototype._connect = function () {
      var self = this;
      var sock = this._createConnection
        ? this._createConnection(this._reqOpts)
        : net.connect({host: this.hostname, port: this.port});
      this.socket = sock;
      this._parser = new ClientParser(this);
      sock.on('data', function (c) {
        self._parser.push(toBytesOf(c));
      });
      sock.on('end', function () {
        self._parser.end();
      });
      sock.on('error', function (e) {
        self._abort(e);
      });
      sock.on('close', function () {
        self._parser.end();
        self.emit('close');
        if (!self.res && !self.aborted && !self._done) {
          self._abort(new Error('socket hang up'));
        }
      });
    };

    ClientRequest.prototype._flushHead = function () {
      if (this._sent) return;
      this._sent = true;
      // No keep-alive agent: one request per connection, so the socket is
      // closed by the peer and the event loop never waits on an idle handle.
      if (this.getHeader('host') === undefined) {
        this.setHeader('Host', this.host + ':' + this.port);
      }
      if (this.getHeader('connection') === undefined) this.setHeader('Connection', 'close');
      if (this._chunked && this.getHeader('transfer-encoding') === undefined) {
        this.setHeader('Transfer-Encoding', 'chunked');
      }
      this.headersSent = true;
      var out = this.method + ' ' + this.path + ' HTTP/1.1\r\n';
      for (var k in this.headers) {
        var pair = this.headers[k];
        var list = Array.isArray(pair[1]) ? pair[1] : [pair[1]];
        for (var i = 0; i < list.length; i++) out += pair[0] + ': ' + String(list[i]) + '\r\n';
      }
      out += '\r\n';
      this.socket.write(out);
    };

    ClientRequest.prototype.write = function (chunk, enc, cb) {
      if (this.finished) {
        if (typeof cb === 'function') queueMicrotask(cb);
        return false;
      }
      var u8 = toBytesOf(chunk, enc);
      if (!this._sent) {
        if (this.getHeader('content-length') === undefined) this._chunked = true;
        this._flushHead();
      }
      if (this._chunked) {
        this.socket.write(u8.length.toString(16) + '\r\n');
        this.socket.write(u8);
        this.socket.write('\r\n');
      } else {
        this.socket.write(u8);
      }
      if (typeof cb === 'function') queueMicrotask(cb);
      return true;
    };

    ClientRequest.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (chunk !== null && chunk !== undefined) this.write(chunk, enc);
      if (!this._sent) this._flushHead();
      if (this._chunked) this.socket.write('0\r\n\r\n');
      this.finished = true;
      if (typeof cb === 'function') queueMicrotask(cb);
      var self = this;
      queueMicrotask(function () {
        self.emit('finish');
      });
      return this;
    };

    ClientRequest.prototype.abort = function () {
      this.aborted = true;
      if (this.socket) this.socket.destroy();
      queueMicrotask(this.emit.bind(this, 'abort'));
      return this;
    };
    ClientRequest.prototype.destroy = ClientRequest.prototype.abort;

    ClientRequest.prototype._abort = function (err) {
      if (this.aborted) return;
      this.aborted = true;
      this.emit('error', err);
      if (this.socket) this.socket.destroy();
    };

    // ---- the response, frame by frame ----------------------------------
    function ClientParser(req) {
      this.req = req;
      this.buf = new Uint8Array(0);
      this.state = 'head';
      this.res = null;
      this.chunked = null;
      this.left = 0;
      this.ended = false;
    }
    ClientParser.prototype.end = function () {
      if (this.ended) return;
      this.ended = true;
      if (this.state === 'eof' && this.res) {
        this.res.push(null);
        this.state = 'finished';
      } else if (this.state === 'head' && !this.res) {
        // A socket that closed without answering: `close` reports it.
      }
    };
    ClientParser.prototype.push = function (u8) {
      this.buf = this.buf.length ? cat2(this.buf, u8) : u8;
      for (;;) {
        if (this.state === 'head') {
          var i = headEnd(this.buf);
          if (i < 0) {
            if (this.buf.length > 65536) this.req._abort(new Error('Invalid HTTP response'));
            return;
          }
          var text = b2s(this.buf.subarray(0, i));
          this.buf = this.buf.subarray(i + 4);
          var m = /^HTTP\/(\d)\.(\d)\s+(\d{3})\s*(.*)$/.exec(text.split('\r\n')[0] || '');
          if (!m) {
            this.req._abort(new Error('Invalid HTTP response'));
            return;
          }
          var h = headLines(text);
          var res = new IncomingMessage(this.req.socket);
          res.statusCode = parseInt(m[3], 10);
          res.statusMessage = m[4];
          res.headers = h.headers;
          res.rawHeaders = h.rawHeaders;
          res.httpVersion = m[1] + '.' + m[2];
          res.httpVersionMajor = parseInt(m[1], 10);
          res.httpVersionMinor = parseInt(m[2], 10);
          this.res = res;
          this.req.res = res;
          var te = String(h.headers['transfer-encoding'] || '').toLowerCase();
          if (this.req.method === 'HEAD' || res.statusCode === 204 || res.statusCode === 304) {
            this.state = 'done';
          } else if (te.indexOf('chunked') >= 0) {
            this.chunked = new Chunked();
            this.state = 'body';
          } else if (h.headers['content-length'] !== undefined) {
            this.left = parseInt(h.headers['content-length'], 10) || 0;
            this.state = this.left === 0 ? 'done' : 'body';
          } else {
            // No framing at all: the body runs to the end of the connection.
            this.state = 'eof';
          }
          this.req.emit('response', res);
          continue;
        }
        if (this.state === 'body') {
          if (!this.buf.length) return;
          if (this.chunked) {
            var r = this.chunked.push(this.buf);
            this.buf = r.rest;
            if (r.out.length) this.res.push(netBuf(r.out));
            if (r.error) {
              this.req._abort(new Error(r.error));
              return;
            }
            if (this.chunked.done) this.state = 'done';
          } else {
            var take = Math.min(this.left, this.buf.length);
            if (take > 0) {
              this.res.push(netBuf(this.buf.subarray(0, take)));
              this.buf = this.buf.subarray(take);
              this.left -= take;
            }
            if (this.left === 0) this.state = 'done';
          }
          continue;
        }
        if (this.state === 'done') {
          this.state = 'finished';
          this.req._done = true;
          this.res.push(null);
          // The request went out with Connection: close, so the socket has no
          // further use; closing it is what lets the job end.
          if (this.req.socket) this.req.socket.destroy();
          return;
        }
        return;
      }
    };

    function request(input, opts, cb) {
      return new ClientRequest(input, opts, cb);
    }
    function get(input, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = null;
      }
      var r = new ClientRequest(input, opts, cb);
      r.end();
      return r;
    }

    function Agent(opts) {
      this.options = opts || {};
      this.maxSockets = Infinity;
      this.maxFreeSockets = 256;
      this.keepAlive = false;
      this.requests = {};
      this.sockets = {};
      this.freeSockets = {};
    }
    Agent.prototype.destroy = function () {};
    Agent.prototype.addRequest = function (req) {
      req._connect();
    };

    function validateHeaderName(name) {
      if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(String(name))) {
        throw new TypeError('Header name must be a valid HTTP token');
      }
    }
    function validateHeaderValue(name, value) {
      if (value === undefined) throw new TypeError('Invalid value for header "' + name + '"');
    }

    return {
      Server: Server,
      IncomingMessage: IncomingMessage,
      ServerResponse: ServerResponse,
      OutgoingMessage: ServerResponse,
      ClientRequest: ClientRequest,
      createServer: function (opts, handler) {
        return new Server(opts, handler);
      },
      request: request,
      get: get,
      Agent: Agent,
      globalAgent: new Agent(),
      STATUS_CODES: STATUS_CODES,
      METHODS: METHODS,
      validateHeaderName: validateHeaderName,
      validateHeaderValue: validateHeaderValue,
      maxHeaderSize: 16384,
      setMaxIdleHTTPParsers: function () {},
      // `http2` with `allowHTTP1` answers an HTTP/1.1 client with this same
      // parser and these same message objects, on the socket the handshake
      // produced — one implementation, not a second one that drifts.
      _Conn: Conn,
      _IncomingMessage: IncomingMessage,
      _ServerResponse: ServerResponse,
    };
  }

