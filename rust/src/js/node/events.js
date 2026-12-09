  // ---------------------------------------------------------------- events
  // The shape Node ships, including the parts packages depend on by name:
  // `once`/`on` as promise and async-iterator helpers, `errorMonitor`, and
  // `captureRejections` with a rejection handler on the emitter.
  var kCapture = typeof Symbol === 'function' ? Symbol.for('nodejs.rejection') : '__rejection';

  function EventEmitter(opts) {
    EventEmitter.init.call(this, opts);
  }

  var defaultMaxListeners = 10;
  Object.defineProperty(EventEmitter, 'defaultMaxListeners', {
    enumerable: true,
    get: function () {
      return defaultMaxListeners;
    },
    set: function (n) {
      if (typeof n !== 'number' || n < 0 || n !== n) {
        throw new RangeError('The value of "defaultMaxListeners" is out of range.');
      }
      defaultMaxListeners = n;
    },
  });
  EventEmitter.errorMonitor = Symbol.for('nodejs.errorMonitor');
  EventEmitter.captureRejectionSymbol = kCapture;
  EventEmitter.captureRejections = false;

  EventEmitter.init = function (opts) {
    if (this._events === undefined || this._events === Object.getPrototypeOf(this)._events) {
      this._events = Object.create(null);
      this._eventsCount = 0;
    }
    this._maxListeners = this._maxListeners || undefined;
    if (opts && opts.captureRejections) {
      this[kCapture] = true;
    }
    if (this[kCapture] === undefined && EventEmitter.captureRejections) {
      this[kCapture] = true;
    }
  };

  function checkListener(listener) {
    if (typeof listener !== 'function') {
      throw new TypeError('The "listener" argument must be of type function. Received ' + typeof listener);
    }
  }

  function _addListener(target, type, listener, prepend) {
    checkListener(listener);
    var events = target._events;
    if (events === undefined) {
      events = target._events = Object.create(null);
      target._eventsCount = 0;
    }
    if (events.newListener !== undefined) {
      target.emit('newListener', type, listener.listener ? listener.listener : listener);
      events = target._events;
    }
    var existing = events[type];
    if (existing === undefined) {
      events[type] = listener;
      target._eventsCount += 1;
    } else if (typeof existing === 'function') {
      events[type] = prepend ? [listener, existing] : [existing, listener];
    } else if (prepend) {
      existing.unshift(listener);
    } else {
      existing.push(listener);
    }
    return target;
  }

  EventEmitter.prototype._events = undefined;
  EventEmitter.prototype._eventsCount = 0;
  EventEmitter.prototype._maxListeners = undefined;

  EventEmitter.prototype.setMaxListeners = function (n) {
    if (typeof n !== 'number' || n < 0 || n !== n) {
      throw new RangeError('The value of "n" is out of range.');
    }
    this._maxListeners = n;
    return this;
  };
  EventEmitter.prototype.getMaxListeners = function () {
    return this._maxListeners === undefined ? EventEmitter.defaultMaxListeners : this._maxListeners;
  };
  EventEmitter.prototype.addListener = function (type, listener) {
    return _addListener(this, type, listener, false);
  };
  EventEmitter.prototype.on = EventEmitter.prototype.addListener;
  EventEmitter.prototype.prependListener = function (type, listener) {
    return _addListener(this, type, listener, true);
  };

  function onceWrapper() {
    if (!this.fired) {
      this.target.removeListener(this.type, this.wrapFn);
      this.fired = true;
      if (arguments.length === 0) return this.listener.call(this.target);
      return this.listener.apply(this.target, arguments);
    }
  }

  function _onceWrap(target, type, listener) {
    var state = {fired: false, wrapFn: undefined, target: target, type: type, listener: listener};
    var bound = onceWrapper.bind(state);
    bound.listener = listener;
    state.wrapFn = bound;
    return bound;
  }

  EventEmitter.prototype.once = function (type, listener) {
    checkListener(listener);
    this.on(type, _onceWrap(this, type, listener));
    return this;
  };
  EventEmitter.prototype.prependOnceListener = function (type, listener) {
    checkListener(listener);
    this.prependListener(type, _onceWrap(this, type, listener));
    return this;
  };

  EventEmitter.prototype.removeListener = function (type, listener) {
    checkListener(listener);
    var events = this._events;
    if (events === undefined) return this;
    var list = events[type];
    if (list === undefined) return this;
    if (list === listener || list.listener === listener) {
      if (--this._eventsCount === 0) this._events = Object.create(null);
      else {
        delete events[type];
        if (events.removeListener !== undefined) {
          this.emit('removeListener', type, list.listener || listener);
        }
      }
    } else if (typeof list !== 'function') {
      var position = -1;
      for (var i = list.length - 1; i >= 0; i--) {
        if (list[i] === listener || list[i].listener === listener) {
          position = i;
          break;
        }
      }
      if (position < 0) return this;
      if (position === 0) list.shift();
      else list.splice(position, 1);
      if (list.length === 1) events[type] = list[0];
      if (events.removeListener !== undefined) this.emit('removeListener', type, listener);
    }
    return this;
  };
  EventEmitter.prototype.off = EventEmitter.prototype.removeListener;

  EventEmitter.prototype.removeAllListeners = function (type) {
    var events = this._events;
    if (events === undefined) return this;
    if (arguments.length === 0) {
      this._events = Object.create(null);
      this._eventsCount = 0;
    } else if (events[type] !== undefined) {
      if (--this._eventsCount === 0) this._events = Object.create(null);
      else delete events[type];
    }
    return this;
  };

  EventEmitter.prototype.emit = function (type) {
    var args = Array.prototype.slice.call(arguments, 1);
    var events = this._events;
    if (events !== undefined) {
      var handler = events[type];
    }
    var doError = type === 'error';
    // The monitor is told about every 'error' before the handlers see it, even
    // when one is registered: a reporter that only fires on an unhandled error
    // is a reporter that never sees the ones that were handled.
    if (doError && events !== undefined && events[EventEmitter.errorMonitor] !== undefined) {
      var monitor = events[EventEmitter.errorMonitor];
      var mono = typeof monitor === 'function' ? [monitor] : monitor.slice();
      for (var mi = 0; mi < mono.length; mi++) invoke(this, mono[mi], args);
    }
    if (events !== undefined && handler !== undefined) {
      if (typeof handler === 'function') {
        invoke(this, handler, args);
      } else {
        var listeners = handler.slice();
        for (var i = 0; i < listeners.length; i++) {
          invoke(this, listeners[i], args);
        }
      }
    } else if (doError) {
      var monitor = events !== undefined ? events[EventEmitter.errorMonitor] : undefined;
      if (monitor !== undefined) {
        var m = typeof monitor === 'function' ? [monitor] : monitor.slice();
        for (var k = 0; k < m.length; k++) invoke(this, m[k], args);
      }
      var er = args[0];
      if (er instanceof Error) throw er;
      var err = new Error('Unhandled error.' + (er === undefined ? '' : ' (' + er + ')'));
      err.context = er;
      throw err;
    }
    return true;
  };

  // A listener that returns a rejected promise is an 'error' event when the
  // emitter asked for captureRejections; otherwise the rejection is left to
  // the job, exactly as a Node emitter leaves it.
  function invoke(emitter, fn, args) {
    var out = fn.apply(emitter, args);
    if (out !== null && typeof out === 'object' && typeof out.then === 'function' && emitter[kCapture] !== undefined) {
      out.then(undefined, function (err) {
        var handler = emitter[kCapture];
        if (typeof handler === 'function') handler.call(emitter, err, fn, args);
        else emitter.emit('error', err);
      });
    }
    return out;
  }

  EventEmitter.prototype.listeners = function (type) {
    var events = this._events;
    var list = events === undefined ? undefined : events[type];
    if (list === undefined) return [];
    if (typeof list === 'function') return [list.listener || list];
    var out = [];
    for (var i = 0; i < list.length; i++) out.push(list[i].listener || list[i]);
    return out;
  };
  EventEmitter.prototype.rawListeners = function (type) {
    var events = this._events;
    var list = events === undefined ? undefined : events[type];
    if (list === undefined) return [];
    return typeof list === 'function' ? [list] : list.slice();
  };
  EventEmitter.prototype.listenerCount = function (type) {
    var events = this._events;
    if (events === undefined) return 0;
    var list = events[type];
    if (typeof list === 'function') return 1;
    if (list !== undefined) return list.length;
    return 0;
  };
  EventEmitter.prototype.eventNames = function () {
    return this._eventsCount > 0 ? Reflect.ownKeys(this._events) : [];
  };

  EventEmitter.listenerCount = function (emitter, type) {
    return emitter.listenerCount(type);
  };

  // `events.once(emitter, name)` resolves on the first event and rejects on
  // 'error' — unless the name asked for is 'error' itself.
  function once(emitter, name) {
    if (emitter === null || typeof emitter !== 'object') {
      throw new TypeError('The "emitter" argument must be of type EventEmitter. Received ' + typeof emitter);
    }
    return new Promise(function (resolve, reject) {
      function onError(err) {
        emitter.removeListener(name, resolver);
        reject(err);
      }
      function resolver() {
        if (name !== 'error') emitter.removeListener('error', onError);
        resolve(Array.prototype.slice.call(arguments));
      }
      if (name !== 'error') emitter.once('error', onError);
      emitter.once(name, resolver);
    });
  }

  // `events.on(emitter, name)` is the async iterator that ends on 'close' and
  // throws what 'error' carried, Node's contract.
  function on(emitter, name, options) {
    var queue = [];
    var waiting = [];
    var error = null;
    var done = false;
    function push(v) {
      if (waiting.length) waiting.shift().resolve({value: v, done: false});
      else queue.push(v);
    }
    function finish() {
      done = true;
      while (waiting.length) waiting.shift().resolve({value: undefined, done: true});
    }
    // Node yields the listener's arguments as an array, not the first one.
    emitter.on(name, function () {
      push(Array.prototype.slice.call(arguments));
    });
    emitter.once('error', function (err) {
      error = err;
      while (waiting.length) waiting.shift().reject(err);
      finish();
    });
    emitter.once('close', finish);
    if (options && options.signal) {
      // The iterator ends by throwing the signal's reason, which is Node's
      // contract: an aborted `on()` rejects the pending next().
      options.signal.addEventListener('abort', function () {
        error = options.signal.reason || new Error('aborted');
        while (waiting.length) waiting.shift().reject(error);
        finish();
      }, {once: true});
    }
    return {
      next: function () {
        if (queue.length) return Promise.resolve({value: queue.shift(), done: false});
        if (error) return Promise.reject(error);
        if (done) return Promise.resolve({value: undefined, done: true});
        return new Promise(function (resolve, reject) {
          waiting.push({resolve: resolve, reject: reject});
        });
      },
      return: function () {
        finish();
        return Promise.resolve({value: undefined, done: true});
      },
      throw: function (err) {
        error = err;
        finish();
        return Promise.reject(err);
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  }

  // Node's `events` module *is* the EventEmitter constructor, with the helpers
  // hung off it, and a package says so in the shape it uses: `const EE =
  // require('events'); class X extends EE`. An object here answers
  // "Class extends value #<Object> is not a constructor" from inside undici,
  // which names neither this module nor the cause.
  var events = EventEmitter;
  events.EventEmitter = EventEmitter;
  events.once = once;
  events.on = on;
  events.addAbortListener = function (signal, handler) {
    if (signal.aborted) {
      queueMicrotask(handler);
      return {dispose: function () {}};
    }
    signal.addEventListener('abort', handler, {once: true});
    return {
      dispose: function () {
        signal.removeEventListener('abort', handler);
      },
    };
  };
  events.getEventListeners = function (emitter, name) {
    return emitter.listeners(name);
  };
  events.getMaxListeners = function (emitter) {
    return emitter.getMaxListeners();
  };
  events.setMaxListeners = function (n) {
    EventEmitter.defaultMaxListeners = n;
    return EventEmitter;
  };
  events.init = EventEmitter.init;
  events.listenerCount = EventEmitter.listenerCount;
  events.usingDomains = false;

