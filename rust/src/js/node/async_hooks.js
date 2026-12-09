  // ---------------------------------------------------------- async_hooks
  // AsyncLocalStorage keeps its store across timers, `process.nextTick` and
  // `queueMicrotask`, which is how a request carries an id through a callback.
  // A bare `await` resumes on a microtask V8 owns, so a continuation that
  // crosses one and never touches a timer sees no store — the limit is written
  // here rather than discovered later.
  var currentStore;
  var patched = false;
  function patchAsyncScheduling() {
    if (patched) return;
    patched = true;
    ['setTimeout', 'setInterval', 'setImmediate'].forEach(function (name) {
      var orig = G[name];
      if (typeof orig !== 'function') return;
      G[name] = function (fn) {
        if (typeof fn === 'function' && currentStore !== undefined) {
          var rest = Array.prototype.slice.call(arguments, 1);
          return orig.apply(null, [wrapStore(fn)].concat(rest));
        }
        return orig.apply(null, arguments);
      };
    });
    var origTick = G.process.nextTick;
    G.process.nextTick = function (fn) {
      if (typeof fn === 'function' && currentStore !== undefined) {
        return origTick.apply(null, [wrapStore(fn)].concat(Array.prototype.slice.call(arguments, 1)));
      }
      return origTick.apply(null, arguments);
    };
    var origMicro = G.queueMicrotask;
    G.queueMicrotask = function (fn) {
      if (typeof fn === 'function' && currentStore !== undefined) return origMicro(wrapStore(fn));
      return origMicro(fn);
    };
  }
  function wrapStore(fn) {
    var store = currentStore;
    return function () {
      var prev = currentStore;
      currentStore = store;
      try {
        return fn.apply(this, arguments);
      } finally {
        currentStore = prev;
      }
    };
  }
  function AsyncLocalStorage() {
    this._enabled = true;
  }
  AsyncLocalStorage.prototype.run = function (store, fn) {
    if (typeof fn !== 'function') {
      throw new TypeError('The "callback" argument must be of type function. Received ' + typeof fn);
    }
    patchAsyncScheduling();
    var prev = currentStore;
    currentStore = store;
    try {
      return fn.apply(undefined, Array.prototype.slice.call(arguments, 2));
    } finally {
      currentStore = prev;
    }
  };
  AsyncLocalStorage.prototype.getStore = function () {
    return currentStore;
  };
  AsyncLocalStorage.prototype.exit = function (fn) {
    var prev = currentStore;
    currentStore = undefined;
    try {
      return fn();
    } finally {
      currentStore = prev;
    }
  };
  AsyncLocalStorage.prototype.enterWith = function (store) {
    patchAsyncScheduling();
    currentStore = store;
  };
  AsyncLocalStorage.prototype.disable = function () {
    currentStore = undefined;
  };
  AsyncLocalStorage.snapshot = function () {
    var store = currentStore;
    return function (fn) {
      var prev = currentStore;
      currentStore = store;
      try {
        return fn.apply(undefined, Array.prototype.slice.call(arguments, 1));
      } finally {
        currentStore = prev;
      }
    };
  };
  AsyncLocalStorage.bind = function (fn) {
    return wrapStore(fn);
  };

  var asyncId = 1;
  function AsyncResource(type, opts) {
    this.type = type;
    this._store = (opts && opts.requireManualDestroy) ? undefined : currentStore;
  }
  AsyncResource.prototype.runInAsyncScope = function (fn, thisArg) {
    var prev = currentStore;
    currentStore = this._store;
    try {
      return fn.apply(thisArg, Array.prototype.slice.call(arguments, 2));
    } finally {
      currentStore = prev;
    }
  };
  AsyncResource.prototype.emitDestroy = function () {
    this._store = undefined;
  };
  AsyncResource.prototype.asyncId = function () {
    return asyncId++;
  };
  AsyncResource.bind = function (fn) {
    return wrapStore(fn);
  };

  var async_hooks = {
    AsyncLocalStorage: AsyncLocalStorage,
    AsyncResource: AsyncResource,
    executionAsyncId: function () {
      return asyncId;
    },
    triggerAsyncId: function () {
      return 0;
    },
    executionAsyncResource: function () {
      return {};
    },
    createHook: function () {
      return {
        enable: function () {},
        disable: function () {},
      };
    },
  };

