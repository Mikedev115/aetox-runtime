  // -------------------------------------------------------------------- dns
  var dnsBuilt = null;
  function dnsModule() {
    if (dnsBuilt === null) dnsBuilt = makeDns();
    return dnsBuilt;
  }
  function makeDns() {
    var t = netTable();
    var RESOLVE_UNSUPPORTED =
      'AetoxUnsupported: dns.resolve* needs a resolver; only dns.lookup (literal addresses and localhost) is available in this runtime';
    function unsupported() {
      throw new Error(RESOLVE_UNSUPPORTED);
    }
    // The promise API never throws where the callback API calls back: a
    // resolve* that cannot answer rejects, so `await dns.promises.resolve4(h)`
    // fails in the caller's `catch` rather than at the call site.
    function rejected() {
      return Promise.reject(new Error(RESOLVE_UNSUPPORTED));
    }
    function rejectedTlsa() {
      return Promise.reject(new Error(TLSA_UNSUPPORTED));
    }
    var TLSA_UNSUPPORTED =
      'AetoxUnsupported: dns.resolveTlsa needs a resolver — run with node: node <entry>';
    function tlsaUnsupported() {
      throw new Error(TLSA_UNSUPPORTED);
    }
    // The three answers that need no resolver are given without leaving the
    // isolate; anything else goes to `getaddrinfo` on its own thread and comes
    // back through the same queue a socket event uses.
    function lookup(host, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      opts = opts || {};
      host = String(host);
      var done = typeof cb === 'function' ? cb : function () {};
      var want6 = opts.family === 6 || opts.family === 'IPv6';
      var fam = netModule().isIP(host);
      if (fam) {
        queueMicrotask(function () {
          done(null, host, fam);
        });
        return {};
      }
      if (host === 'localhost') {
        var ip = want6 ? '::1' : '127.0.0.1';
        var f = want6 ? 6 : 4;
        queueMicrotask(function () {
          done(null, ip, f);
        });
        return {};
      }
      var id = N.netLookup(host);
      t.lookups[id] = function (data) {
        var bar = data.indexOf('|');
        var kind = data.slice(0, bar);
        var rest = data.slice(bar + 1);
        if (kind === 'E') {
          var e = new Error('getaddrinfo ENOTFOUND ' + host);
          e.code = 'ENOTFOUND';
          e.syscall = 'getaddrinfo';
          e.hostname = host;
          e.detail = rest;
          done(e);
          return;
        }
        done(null, rest, kind === '6' ? 6 : 4);
      };
      return {};
    }
    function lookupSync(host, opts) {
      opts = opts || {};
      host = String(host);
      var fam = netModule().isIP(host);
      if (fam) return {address: host, family: fam};
      if (host === 'localhost') {
        var w6 = opts.family === 6;
        return {address: w6 ? '::1' : '127.0.0.1', family: w6 ? 6 : 4};
      }
      var out = String(N.netLookupSync(host));
      var bar = out.indexOf('|');
      var kind = out.slice(0, bar);
      var rest = out.slice(bar + 1);
      if (kind === 'E') {
        var e = new Error('getaddrinfo ENOTFOUND ' + host);
        e.code = 'ENOTFOUND';
        e.syscall = 'getaddrinfo';
        e.hostname = host;
        e.detail = rest;
        throw e;
      }
      return {address: rest, family: kind === '6' ? 6 : 4};
    }
    function promisesLookup(host, opts) {
      return new Promise(function (resolve, reject) {
        lookup(host, opts, function (err, address, family) {
          if (err) reject(err);
          else resolve({address: address, family: family});
        });
      });
    }
    function Resolver() {}
    Resolver.prototype.lookup = lookup;
    Resolver.prototype.lookupService = unsupported;
    Resolver.prototype.resolve = unsupported;
    Resolver.prototype.resolve4 = unsupported;
    Resolver.prototype.resolve6 = unsupported;
    Resolver.prototype.resolveAny = unsupported;
    Resolver.prototype.resolveCaa = unsupported;
    Resolver.prototype.resolveCname = unsupported;
    Resolver.prototype.resolveMx = unsupported;
    Resolver.prototype.resolveNaptr = unsupported;
    Resolver.prototype.resolveNs = unsupported;
    Resolver.prototype.resolvePtr = unsupported;
    Resolver.prototype.resolveSoa = unsupported;
    Resolver.prototype.resolveSrv = unsupported;
    Resolver.prototype.resolveTlsa = tlsaUnsupported;
    Resolver.prototype.resolveTxt = unsupported;
    Resolver.prototype.reverse = unsupported;
    Resolver.prototype.cancel = function () {};

    // `dns/promises` is this same object: Node publishes one promise-shaped
    // API and `require('node:dns/promises') === require('node:dns').promises`
    // holds there, so a package that patches one and a package that imports
    // the other cannot disagree.
    function PromiseResolver() {}
    PromiseResolver.prototype.lookup = promisesLookup;
    PromiseResolver.prototype.lookupService = function () {
      return rejected();
    };
    PromiseResolver.prototype.resolve = function () {
      return rejected();
    };
    PromiseResolver.prototype.resolve4 = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolve6 = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveAny = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveCaa = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveCname = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveMx = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveNaptr = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveNs = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolvePtr = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveSoa = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveSrv = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.resolveTlsa = rejectedTlsa;
    PromiseResolver.prototype.resolveTxt = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.reverse = PromiseResolver.prototype.resolve;
    PromiseResolver.prototype.cancel = function () {};

    // The error names a failed lookup can carry, as Node publishes them:
    // `dns.NODATA` is the string `'ENODATA'`, which is what an `err.code`
    // comparison in the wild is written against. The three flags are libuv's
    // `getaddrinfo` hints (1024/2048/256), not invented numbers.
    var codes = {
      NODATA: 'ENODATA',
      FORMERR: 'EFORMERR',
      SERVFAIL: 'ESERVFAIL',
      NOTFOUND: 'ENOTFOUND',
      NOTIMP: 'ENOTIMP',
      REFUSED: 'EREFUSED',
      BADQUERY: 'EBADQUERY',
      BADNAME: 'EBADNAME',
      BADFAMILY: 'EBADFAMILY',
      BADRESP: 'EBADRESP',
      CONNREFUSED: 'ECONNREFUSED',
      TIMEOUT: 'ETIMEOUT',
      EOF: 'EOF',
      FILE: 'EFILE',
      NOMEM: 'ENOMEM',
      DESTRUCTION: 'EDESTRUCTION',
      BADSTR: 'EBADSTR',
      BADFLAGS: 'EBADFLAGS',
      NONAME: 'ENONAME',
      BADHINTS: 'EBADHINTS',
      NOTINITIALIZED: 'ENOTINITIALIZED',
      LOADIPHLPAPI: 'ELOADIPHLPAPI',
      ADDRGETNETWORKPARAMS: 'EADDRGETNETWORKPARAMS',
      CANCELLED: 'ECANCELLED',
    };

    var promises = {
      Resolver: PromiseResolver,
      lookup: promisesLookup,
      lookupService: function () {
        return rejected();
      },
      resolve: function () {
        return rejected();
      },
      resolve4: function () {
        return rejected();
      },
      resolve6: function () {
        return rejected();
      },
      resolveAny: function () {
        return rejected();
      },
      resolveCaa: function () {
        return rejected();
      },
      resolveCname: function () {
        return rejected();
      },
      resolveMx: function () {
        return rejected();
      },
      resolveNaptr: function () {
        return rejected();
      },
      resolveNs: function () {
        return rejected();
      },
      resolvePtr: function () {
        return rejected();
      },
      resolveSoa: function () {
        return rejected();
      },
      resolveSrv: function () {
        return rejected();
      },
      resolveTlsa: rejectedTlsa,
      resolveTxt: function () {
        return rejected();
      },
      reverse: function () {
        return rejected();
      },
      getServers: function () {
        return [];
      },
      setServers: function () {},
      getDefaultResultOrder: function () {
        return 'verbatim';
      },
      setDefaultResultOrder: function () {},
    };
    for (var codeName in codes) promises[codeName] = codes[codeName];

    return {
      lookup: lookup,
      lookupSync: lookupSync,
      lookupService: unsupported,
      resolve: unsupported,
      resolve4: unsupported,
      resolve6: unsupported,
      resolveAny: unsupported,
      resolveCaa: unsupported,
      resolveCname: unsupported,
      resolveMx: unsupported,
      resolveNs: unsupported,
      resolvePtr: unsupported,
      resolveSoa: unsupported,
      resolveSrv: unsupported,
      resolveTxt: unsupported,
      resolveNaptr: unsupported,
      resolveTlsa: tlsaUnsupported,
      reverse: unsupported,
      getServers: function () {
        return [];
      },
      setServers: function () {},
      getDefaultResultOrder: function () {
        return 'verbatim';
      },
      setDefaultResultOrder: function () {},
      Resolver: Resolver,
      ADDRCONFIG: 1024,
      V4MAPPED: 2048,
      ALL: 256,
      promises: promises,
      // The error names, published on the callback API too (Node has them on
      // both: `dns.NODATA` and `dns.promises.NODATA` are the same string).
      NODATA: codes.NODATA,
      FORMERR: codes.FORMERR,
      SERVFAIL: codes.SERVFAIL,
      NOTFOUND: codes.NOTFOUND,
      NOTIMP: codes.NOTIMP,
      REFUSED: codes.REFUSED,
      BADQUERY: codes.BADQUERY,
      BADNAME: codes.BADNAME,
      BADFAMILY: codes.BADFAMILY,
      BADRESP: codes.BADRESP,
      CONNREFUSED: codes.CONNREFUSED,
      TIMEOUT: codes.TIMEOUT,
      EOF: codes.EOF,
      FILE: codes.FILE,
      NOMEM: codes.NOMEM,
      DESTRUCTION: codes.DESTRUCTION,
      BADSTR: codes.BADSTR,
      BADFLAGS: codes.BADFLAGS,
      NONAME: codes.NONAME,
      BADHINTS: codes.BADHINTS,
      NOTINITIALIZED: codes.NOTINITIALIZED,
      LOADIPHLPAPI: codes.LOADIPHLPAPI,
      ADDRGETNETWORKPARAMS: codes.ADDRGETNETWORKPARAMS,
      CANCELLED: codes.CANCELLED,
    };
  }
