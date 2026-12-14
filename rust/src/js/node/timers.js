  // ---------------------------------------------------------------- timers
  // The same functions the globals are, in the module shape `undici` imports.
  var timersBuilt = null;
  function timersModule() {
    if (timersBuilt === null) built('timers', (timersBuilt = makeTimers()));
    return timersBuilt;
  }
  function makeTimers() {
    return {
      setTimeout: G.setTimeout,
      clearTimeout: G.clearTimeout,
      setInterval: G.setInterval,
      clearInterval: G.clearInterval,
      setImmediate: G.setImmediate
        ? G.setImmediate
        : function (fn) {
            return G.setTimeout(fn, 0);
          },
      clearImmediate: G.clearImmediate
        ? G.clearImmediate
        : function (id) {
            return G.clearTimeout(id);
          },
      promises: {
        setTimeout: function (ms, value) {
          return new Promise(function (resolve) {
            G.setTimeout(function () {
              resolve(value);
            }, ms);
          });
        },
        setImmediate: function (value) {
          return new Promise(function (resolve) {
            G.setTimeout(function () {
              resolve(value);
            }, 0);
          });
        },
        setInterval: function (ms) {
          return G.setInterval.apply(null, arguments);
        },
        scheduler: {
          wait: function (ms) {
            return new Promise(function (resolve) {
              G.setTimeout(resolve, ms);
            });
          },
          yield: function () {
            return new Promise(function (resolve) {
              queueMicrotask(resolve);
            });
          },
        },
      },
    };
  }
  // `node:util/types` is the `types` object util already carries.
  Object.defineProperty(G.__aetoxBuiltins, 'util/types', {
    configurable: true,
    enumerable: true,
    get: function () {
      return util.types;
    },
  });

  Object.defineProperty(G.__aetoxBuiltins, 'timers', {
    configurable: true,
    enumerable: true,
    get: timersModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'timers/promises', {
    configurable: true,
    enumerable: true,
    get: function () {
      return timersModule().promises;
    },
  });

