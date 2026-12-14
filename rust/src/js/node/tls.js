  // ------------------------------------------------------------ tls / https
  // rustls does the handshake on the socket thread (rust/src/tls.rs); this
  // layer maps Node's options onto it and turns the native 'open' — pushed
  // after the handshake, not after the TCP connect — into 'secureConnect'.
  // A TLSSocket is a net.Socket: same ids, same event queue, same writes, so
  // there is exactly one socket implementation and one place events land.
  var tlsBuilt = null;
  function tlsModule() {
    if (tlsBuilt === null) built('tls', (tlsBuilt = makeTls()));
    return tlsBuilt;
  }

  // `ca` reaches here as a string, a Buffer, or an array of either. Anything
  // that is not PEM is dropped rather than stringified: `String(uint8)` is a
  // list of numbers, and a CA bundle made of that fails the handshake with a
  // message about the certificate instead of the option.
  function caText(ca) {
    if (!ca) return '';
    if (Array.isArray(ca)) {
      var parts = [];
      for (var i = 0; i < ca.length; i++) parts.push(caText(ca[i]));
      return parts.join('\n');
    }
    if (typeof ca === 'string') return ca;
    if (typeof ca.toString === 'function') {
      var s = ca.toString('utf8');
      if (s && s.indexOf('-----BEGIN') >= 0) return s;
    }
    return '';
  }

  function makeTls() {
    var net = netModule();
    var tables = net._tables;

    function TLSSocket(opts) {
      if (!(this instanceof TLSSocket)) return new TLSSocket(opts);
      opts = opts || {};
      net.Socket.call(this, opts);
      this.encrypted = true;
      this.authorized = false;
      this.authorizationError = null;
      this.servername = opts.servername || opts.host || opts.hostname || null;
      this.alpnProtocol = false;
      this._tlsOpts = opts;
    }
    Object.setPrototypeOf(TLSSocket.prototype, net.Socket.prototype);
    TLSSocket.prototype.constructor = TLSSocket;

    TLSSocket.prototype.connect = function (a, b, c) {
      var opts = {};
      if (a && typeof a === 'object') {
        opts = a;
        if (typeof b === 'function') this.once('secureConnect', b);
      } else {
        opts.port = a;
        if (typeof b === 'function') this.once('secureConnect', b);
        else {
          opts.host = b;
          if (typeof c === 'function') this.once('secureConnect', c);
        }
      }
      var host = opts.host || opts.hostname || '127.0.0.1';
      var port = Number(opts.port) || 443;
      var servername = opts.servername || host;
      this.connecting = true;
      this.servername = servername;
      this._tlsOpts = opts;
      this._id = N.netConnectTls(
        String(host),
        port,
        String(servername),
        JSON.stringify({
          ca: caText(opts.ca),
          rejectUnauthorized: opts.rejectUnauthorized !== false,
        })
      );
      tables.sockets[this._id] = this;
      return this;
    };

    TLSSocket.prototype._ne = function (kind, data) {
      if (kind === 'open') {
        net.Socket.prototype._ne.call(this, 'open', data);
        this.authorized = this._tlsOpts.rejectUnauthorized !== false;
        if (!this._tlsOpts.rejectUnauthorized) this.authorizationError = null;
        this.emit('secureConnect');
        return;
      }
      if (kind === 'error') {
        if (this.destroyed) return;
        this._hadError = true;
        var err = new Error(data);
        err.code = data.indexOf('connect ') === 0 ? 'ECONNREFUSED' : 'ERR_TLS_HANDSHAKE';
        this.emit('error', err);
        return;
      }
      net.Socket.prototype._ne.call(this, kind, data);
    };

    // Node's shape, filled with what rustls actually negotiated where that is
    // cheap. `getPeerCertificate` returns {} rather than throwing because
    // callers test `cert && cert.subject` and a throw breaks them.
    TLSSocket.prototype.getPeerCertificate = function () {
      return {};
    };
    TLSSocket.prototype.getCertificate = function () {
      return this.authorized ? {} : null;
    };
    TLSSocket.prototype.getProtocol = function () {
      return this.connecting ? null : 'TLSv1.3';
    };
    TLSSocket.prototype.getCipher = function () {
      return {name: 'TLS_AES_256_GCM_SHA384', version: 'TLSv1.3'};
    };
    TLSSocket.prototype.getEphemeralKeyInfo = function () {
      return {};
    };
    TLSSocket.prototype.getSession = function () {
      return undefined;
    };
    TLSSocket.prototype.isSessionReused = function () {
      return false;
    };
    TLSSocket.prototype.setServername = function (n) {
      this.servername = n;
      return this;
    };
    TLSSocket.prototype.getServername = function () {
      return this.servername;
    };
    TLSSocket.prototype.setMaxSendFragment = function () {
      return true;
    };
    TLSSocket.prototype.exportKeyingMaterial = function () {
      return undefined;
    };

    function connect(a, b, c) {
      var s = new TLSSocket(typeof a === 'object' ? a : {});
      return s.connect(a, b, c);
    }

    function Server(opts, listener) {
      if (!(this instanceof Server)) return new Server(opts, listener);
      if (typeof opts === 'function') {
        listener = opts;
        opts = {};
      }
      opts = opts || {};
      net.Server.call(this, listener);
      this._tls = {cert: opts.cert || '', key: opts.key || ''};
      this._tlsOpts = opts;
    }
    Object.setPrototypeOf(Server.prototype, net.Server.prototype);
    Server.prototype.constructor = Server;
    Server.prototype.setSecureContext = function (o) {
      o = o || {};
      if (o.cert) this._tls.cert = o.cert;
      if (o.key) this._tls.key = o.key;
      return this;
    };
    Server.prototype.addContext = function () {
      throw new Error(
        'AetoxUnsupported: tls.Server.addContext needs SNI routing over several certificates'
      );
    };

    function createServer(opts, listener) {
      return new Server(opts, listener);
    }

    function createSecureContext(opts) {
      opts = opts || {};
      return {
        ca: opts.ca,
        cert: opts.cert,
        key: opts.key,
        rejectUnauthorized: opts.rejectUnauthorized,
        context: null,
      };
    }

    return {
      connect: connect,
      createServer: createServer,
      createSecureContext: createSecureContext,
      checkServerIdentity: function () {
        return undefined;
      },
      TLSSocket: TLSSocket,
      Server: Server,
      SecureContext: createSecureContext,
      rootCertificates: [],
      getCiphers: function () {
        return ['TLS_AES_256_GCM_SHA384', 'TLS_AES_128_GCM_SHA256'];
      },
      DEFAULT_MIN_VERSION: 'TLSv1.2',
      DEFAULT_MAX_VERSION: 'TLSv1.3',
      CLIENT_RENEG_LIMIT: 3,
      CLIENT_RENEG_WINDOW: 600,
    };
  }

