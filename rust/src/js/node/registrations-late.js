  Object.defineProperty(G.__aetoxBuiltins, 'worker_threads', {
    configurable: true,
    enumerable: true,
    get: workerThreadsModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'cluster', {
    configurable: true,
    enumerable: true,
    get: clusterModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'stream/consumers', {
    configurable: true,
    enumerable: true,
    get: function () {
      streamModule();
      return nodeRequire('stream/consumers');
    },
  });
  // `node:stream/promises` is the same object `stream.promises` already is.
  Object.defineProperty(G.__aetoxBuiltins, 'stream/promises', {
    configurable: true,
    enumerable: true,
    get: function () {
      return streamModule().promises;
    },
  });

  Object.defineProperty(G.__aetoxBuiltins, 'child_process', {
    configurable: true,
    enumerable: true,
    get: childProcessModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'zlib', {
    configurable: true,
    enumerable: true,
    get: zlibModule,
  });
