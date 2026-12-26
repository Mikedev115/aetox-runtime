  G.__aetoxBuiltins.events = events;
  Object.defineProperty(G.__aetoxBuiltins, 'stream', {
    configurable: true,
    enumerable: true,
    get: streamModule,
  });
  G.__aetoxBuiltins.util = util;
  G.__aetoxBuiltins.os = os;
  G.__aetoxBuiltins.tty = tty;
  G.__aetoxBuiltins.readline = readline;
  G.__aetoxBuiltins.repl = repl;
  G.__aetoxBuiltins.perf_hooks = perf_hooks;
  G.__aetoxBuiltins['fs/promises'] = fsPromises;
  Object.defineProperty(G.__aetoxBuiltins, 'assert', {
    configurable: true,
    enumerable: true,
    get: assertModule,
  });
  G.__aetoxBuiltins.querystring = querystring;
  G.__aetoxBuiltins.string_decoder = {StringDecoder: StringDecoder};
  G.__aetoxBuiltins.async_hooks = async_hooks;
  G.__aetoxBuiltins.module = moduleMod;
  G.__aetoxNodeCompat = {
    events: events,
    net: netModule,
    http: httpModule,
    https: httpsModule,
    tls: tlsModule,
    dns: dnsModule,
    util: util,
    stream: streamModule,
    os: os,
    tty: tty,
    readline: readline,
    perf_hooks: perf_hooks,
    async_hooks: async_hooks,
    module: moduleMod,
    assert: assertModule,
    querystring: querystring,
    string_decoder: {StringDecoder: StringDecoder},
    fsPromises: fsPromises,
  };
})();
