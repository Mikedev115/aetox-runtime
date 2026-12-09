  var httpsBuilt = null;
  function httpsModule() {
    if (httpsBuilt === null) httpsBuilt = makeHttps();
    return httpsBuilt;
  }
  function makeHttps() {
    var http = httpModule();
    var tls = tlsModule();

    // The one thing that makes a request an HTTPS one: the socket it is
    // written into. http.ClientRequest asks for it through `createConnection`.
    function connector(o) {
      return tls.connect({
        host: o.host || o.hostname,
        port: o.port || 443,
        servername: o.servername,
        ca: o.ca,
        rejectUnauthorized: o.rejectUnauthorized,
      });
    }

    function request(input, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = null;
      }
      var o = Object.assign({}, opts || {});
      o.protocol = o.protocol || 'https:';
      o.createConnection = o.createConnection || connector;
      return http.request(input, o, cb);
    }

    function get(input, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = null;
      }
      var o = Object.assign({}, opts || {});
      o.protocol = o.protocol || 'https:';
      o.createConnection = o.createConnection || connector;
      return http.get(input, o, cb);
    }

    function createServer(opts, handler) {
      if (typeof opts === 'function') {
        handler = opts;
        opts = {};
      }
      opts = opts || {};
      var s = http.createServer(opts, handler);
      s._net._tls = {cert: opts.cert || '', key: opts.key || ''};
      s._net.on('tlsClientError', function (e) {
        s.emit('tlsClientError', e);
      });
      s.setSecureContext = function (o) {
        o = o || {};
        if (o.cert) s._net._tls.cert = o.cert;
        if (o.key) s._net._tls.key = o.key;
        return s;
      };
      return s;
    }

    function Server(opts, handler) {
      return createServer(opts, handler);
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

    return {
      Server: Server,
      createServer: createServer,
      request: request,
      get: get,
      Agent: Agent,
      globalAgent: new Agent(),
    };
  }

