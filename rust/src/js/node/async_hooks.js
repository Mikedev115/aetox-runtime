  // ---------------------------------------------------------- async_hooks
  // A store lives in the async context (prelude.js), which V8 carries across every
  // `await` and the timers, ticks and callbacks carry with them. The context is a
  // map that is never changed, only replaced, so two that run side by side, and two
  // storages in one of them, do not see each other's.
  var context = G.__aetoxContext;
  function withStore(owner, store) {
    var next = new Map(context.now() || []);
    next.set(owner, store);
    return next;
  }
  function needsFn(fn) {
    if (typeof fn !== 'function') {
      throw new TypeError('The "callback" argument must be of type function. Received ' + typeof fn);
    }
  }
  function AsyncLocalStorage(opts) {
    if (!(this instanceof AsyncLocalStorage)) throw new TypeError("Class constructor AsyncLocalStorage cannot be invoked without 'new'");
    Object.defineProperty(this, '_default', { value: opts && opts.defaultValue });
    if (opts && opts.name !== undefined) this.name = String(opts.name);
  }
  AsyncLocalStorage.prototype.run = function (store, fn) {
    needsFn(fn);
    context.on();
    return context.call(withStore(this, store), fn, undefined, Array.prototype.slice.call(arguments, 2));
  };
  AsyncLocalStorage.prototype.getStore = function () {
    var now = context.now();
    return now && now.has(this) ? now.get(this) : this._default;
  };
  AsyncLocalStorage.prototype.exit = function (fn) {
    needsFn(fn);
    context.on();
    return context.call(withStore(this, undefined), fn, undefined, Array.prototype.slice.call(arguments, 1));
  };
  AsyncLocalStorage.prototype.enterWith = function (store) {
    context.on();
    N.contextSet(withStore(this, store));
  };
  AsyncLocalStorage.prototype.disable = function () {
    var now = context.now();
    if (!now || !now.has(this)) return;
    var next = new Map(now);
    next.delete(this);
    N.contextSet(next);
  };
  AsyncLocalStorage.snapshot = function () {
    var ctx = context.now();
    return function (fn) {
      return context.call(ctx, fn, undefined, Array.prototype.slice.call(arguments, 1));
    };
  };
  function bound(fn, thisArg) {
    needsFn(fn);
    var ctx = context.now();
    return function () {
      return context.call(ctx, fn, thisArg === undefined ? this : thisArg, arguments);
    };
  }
  AsyncLocalStorage.bind = function (fn) {
    return bound(fn);
  };

  var asyncId = 1;
  function AsyncResource(type) {
    this.type = type;
    Object.defineProperty(this, '_context', { value: context.now(), writable: true });
    Object.defineProperty(this, '_id', { value: ++asyncId });
  }
  AsyncResource.prototype.runInAsyncScope = function (fn, thisArg) {
    return context.call(this._context, fn, thisArg, Array.prototype.slice.call(arguments, 2));
  };
  AsyncResource.prototype.bind = function (fn, thisArg) {
    var self = this;
    return function () {
      return context.call(self._context, fn, thisArg === undefined ? this : thisArg, arguments);
    };
  };
  AsyncResource.prototype.emitDestroy = function () {
    return this;
  };
  AsyncResource.prototype.asyncId = function () {
    return this._id;
  };
  AsyncResource.prototype.triggerAsyncId = function () {
    return 0;
  };
  AsyncResource.bind = function (fn, type, thisArg) {
    return bound(fn, thisArg);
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

