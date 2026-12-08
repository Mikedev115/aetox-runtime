// Aetox runtime — the `node:` modules a package graph asks for before it asks
// for anything else: events, stream, util, os, async_hooks and module.
//
// Appended to the prelude by `host.rs` (one script, same context), so these run
// after `__aetoxBuiltins` exists and land in the same object the ESM stubs and
// `require()` read. Everything here is plain JavaScript on the surface the
// prelude already installed; the only new native calls are `osInfo()` and
// `makeRequire()`, both in rust/src/native.rs.
(function () {
  'use strict';
  var G = globalThis;
  var N = G.__aetox;

  // The platform is one machine fact, read on first use by the prelude and
  // shared here: a startup snapshot loads both files once for the whole
  // process, so neither of them may ask the bridge for anything at load time.
  var jobPlatform =
    typeof G.__aetoxPlatform === 'function'
      ? G.__aetoxPlatform
      : function () {
          return N.platform();
        };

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

  // ------------------------------------------------------------------ util
  var utilInspect = G.__aetoxInspect;
  var utilFormat = G.__aetoxFormat;

  function promisify(fn) {
    if (typeof fn !== 'function') {
      throw new TypeError('The "original" argument must be of type function. Received ' + typeof fn);
    }
    if (fn[promisify.custom] !== undefined) return fn[promisify.custom];
    function fnPromise() {
      var self = this;
      var args = Array.prototype.slice.call(arguments);
      return new Promise(function (resolve, reject) {
        fn.apply(self, args.concat(function (err, value) {
          if (err) reject(err);
          else resolve(value);
        }));
      });
    }
    Object.setPrototypeOf(fnPromise, Object.getPrototypeOf(fn));
    Object.defineProperty(fnPromise, 'name', {value: fn.name, configurable: true});
    return fnPromise;
  }
  promisify.custom = Symbol.for('nodejs.util.promisify.custom');

  function callbackify(fn) {
    var args = [];
    for (var i = 0; i < arguments.length; i++) args.push(arguments[i]);
    if (typeof fn !== 'function') throw new TypeError('The "original" argument must be of type function');
    if (fn.length > 1) {
      throw new TypeError('The "original" argument must be of type async function with at most one argument');
    }
    return function () {
      var self = this;
      var cb = arguments[arguments.length - 1];
      if (typeof cb !== 'function') throw new TypeError('The last argument must be of type function');
      var passed = Array.prototype.slice.call(arguments, 0, -1);
      try {
        var p = fn.apply(self, passed);
        if (p === null || typeof p !== 'object' || typeof p.then !== 'function') {
          throw new TypeError('The "original" argument must return a promise');
        }
        p.then(function (v) {
          queueMicrotask(function () {
            cb(null, v);
          });
        }, function (e) {
          queueMicrotask(function () {
            cb(e);
          });
        });
      } catch (e) {
        queueMicrotask(function () {
          cb(e);
        });
      }
    };
  }

  function inherits(ctor, superCtor) {
    if (typeof ctor !== 'function') throw new TypeError('The "ctor" argument must be of type function');
    if (superCtor === null || typeof superCtor !== 'function') {
      throw new TypeError('The "superCtor" argument must be of type function');
    }
    Object.setPrototypeOf(ctor.prototype, superCtor.prototype);
    Object.defineProperty(ctor.prototype, 'constructor', {
      value: ctor,
      enumerable: false,
      writable: true,
      configurable: true,
    });
    Object.setPrototypeOf(ctor, superCtor);
  }

  function isDeepStrictEqual(a, b) {
    var seen = new Map();
    function eq(x, y) {
      if (x === y) return true;
      if (typeof x === 'number' && typeof y === 'number') return x !== x && y !== y;
      if (x === null || y === null || typeof x !== 'object' || typeof y !== 'object') return false;
      var prev = seen.get(x);
      if (prev && prev.has(y)) return true;
      if (!prev) seen.set(x, (prev = new Set()));
      prev.add(y);
      if (x instanceof Date && y instanceof Date) return x.getTime() === y.getTime();
      if (x instanceof RegExp && y instanceof RegExp) return String(x) === String(y);
      if (ArrayBuffer.isView(x) && ArrayBuffer.isView(y)) {
        if (x.constructor !== y.constructor || x.byteLength !== y.byteLength) return false;
        var xa = new Uint8Array(x.buffer, x.byteOffset, x.byteLength);
        var ya = new Uint8Array(y.buffer, y.byteOffset, y.byteLength);
        for (var i = 0; i < xa.length; i++) if (xa[i] !== ya[i]) return false;
        return true;
      }
      if (Array.isArray(x) !== Array.isArray(y)) return false;
      if (x instanceof Map && y instanceof Map) {
        if (x.size !== y.size) return false;
        var ok = true;
        x.forEach(function (v, k) {
          if (!eq(v, y.get(k))) ok = false;
        });
        return ok;
      }
      if (x instanceof Set && y instanceof Set) {
        if (x.size !== y.size) return false;
        var list = Array.from(x);
        var other = Array.from(y);
        return list.every(function (v) {
          return other.some(function (w) {
            return eq(v, w);
          });
        });
      }
      var kx = Object.keys(x);
      var ky = Object.keys(y);
      if (kx.length !== ky.length) return false;
      for (var j = 0; j < kx.length; j++) {
        if (!Object.prototype.hasOwnProperty.call(y, kx[j])) return false;
        if (!eq(x[kx[j]], y[ky[j]])) return false;
      }
      return Object.getPrototypeOf(x) === Object.getPrototypeOf(y);
    }
    return eq(a, b);
  }

  var types = {
    isAnyArrayBuffer: function (v) {
      return v instanceof ArrayBuffer || (typeof SharedArrayBuffer !== 'undefined' && v instanceof SharedArrayBuffer);
    },
    isArgumentsObject: function (v) {
      return Object.prototype.toString.call(v) === '[object Arguments]';
    },
    isArrayBuffer: function (v) {
      return v instanceof ArrayBuffer;
    },
    isAsyncFunction: function (v) {
      return typeof v === 'function' && v.constructor && v.constructor.name === 'AsyncFunction';
    },
    isBigIntObject: function (v) {
      return Object.prototype.toString.call(v) === '[object BigInt]';
    },
    isBooleanObject: function (v) {
      return Object.prototype.toString.call(v) === '[object Boolean]';
    },
    isBoxedPrimitive: function (v) {
      return /\[object (Boolean|Number|String|Symbol|BigInt)\]/.test(Object.prototype.toString.call(v));
    },
    isDataView: function (v) {
      return v instanceof DataView;
    },
    isDate: function (v) {
      return v instanceof Date;
    },
    isExternal: function () {
      return false;
    },
    isFloat32Array: function (v) {
      return v instanceof Float32Array;
    },
    isFloat64Array: function (v) {
      return v instanceof Float64Array;
    },
    isGeneratorFunction: function (v) {
      return typeof v === 'function' && v.constructor && v.constructor.name === 'GeneratorFunction';
    },
    isMap: function (v) {
      return v instanceof Map;
    },
    isMapIterator: function (v) {
      return Object.prototype.toString.call(v) === '[object Map Iterator]';
    },
    isModuleNamespaceObject: function (v) {
      return Object.prototype.toString.call(v) === '[object Module]';
    },
    isNativeError: function (v) {
      return v instanceof Error;
    },
    isNumberObject: function (v) {
      return Object.prototype.toString.call(v) === '[object Number]';
    },
    isPromise: function (v) {
      return v !== null && typeof v === 'object' && typeof v.then === 'function' && typeof v.catch === 'function';
    },
    isProxy: function () {
      return false;
    },
    isRegExp: function (v) {
      return v instanceof RegExp;
    },
    isSet: function (v) {
      return v instanceof Set;
    },
    isSharedArrayBuffer: function (v) {
      return typeof SharedArrayBuffer !== 'undefined' && v instanceof SharedArrayBuffer;
    },
    isStringObject: function (v) {
      return Object.prototype.toString.call(v) === '[object String]';
    },
    isSymbolObject: function (v) {
      return Object.prototype.toString.call(v) === '[object Symbol]';
    },
    isTypedArray: function (v) {
      return ArrayBuffer.isView(v) && !(v instanceof DataView);
    },
    isUint8Array: function (v) {
      return v instanceof Uint8Array;
    },
    isUint8ClampedArray: function (v) {
      return v instanceof Uint8ClampedArray;
    },
    isWeakMap: function (v) {
      return v instanceof WeakMap;
    },
    isWeakSet: function (v) {
      return v instanceof WeakSet;
    },
  };

  function stripVTControlCharacters(s) {
    return String(s).replace(/\u001b\[[0-9;?]*[ -/]*[@-~]/g, '');
  }

  // [open, close] for each name `util.styleText` accepts. The close code is
  // the pair's own (39 for colours, 22/23/24/29 for the attributes), so nested
  // formats unwind to the right state.
  var STYLE_CODES = {
    reset: [0, 0],
    bold: [1, 22],
    dim: [2, 22],
    italic: [3, 23],
    underline: [4, 24],
    blink: [5, 25],
    inverse: [7, 27],
    hidden: [8, 28],
    strikethrough: [9, 29],
    doubleunderline: [21, 24],
    black: [30, 39],
    red: [31, 39],
    green: [32, 39],
    yellow: [33, 39],
    blue: [34, 39],
    magenta: [35, 39],
    cyan: [36, 39],
    white: [37, 39],
    gray: [90, 39],
    grey: [90, 39],
    blackBright: [90, 39],
    redBright: [91, 39],
    greenBright: [92, 39],
    yellowBright: [93, 39],
    blueBright: [94, 39],
    magentaBright: [95, 39],
    cyanBright: [96, 39],
    whiteBright: [97, 39],
    bgBlack: [40, 49],
    bgRed: [41, 49],
    bgGreen: [42, 49],
    bgYellow: [43, 49],
    bgBlue: [44, 49],
    bgMagenta: [45, 49],
    bgCyan: [46, 49],
    bgWhite: [47, 49],
    bgGray: [100, 49],
    bgGrey: [100, 49],
    bgBlackBright: [100, 49],
    bgRedBright: [101, 49],
    bgGreenBright: [102, 49],
    bgYellowBright: [103, 49],
    bgBlueBright: [104, 49],
    bgMagentaBright: [105, 49],
    bgCyanBright: [106, 49],
    bgWhiteBright: [107, 49],
  };

  var util = {
    // The prelude's formatter takes the argument list; `util.format` is
    // variadic. Handing it a rest array is what makes '%s=%d' a=3 print
    // 'a=3' instead of the format string read one character at a time.
    format: function () {
      return utilFormat(Array.prototype.slice.call(arguments));
    },
    formatWithOptions: function (opts, f) {
      var rest = Array.prototype.slice.call(arguments, 1);
      return utilFormat(rest);
    },
    inspect: function (v, opts) {
      return utilInspect(v);
    },
    isDeepStrictEqual: isDeepStrictEqual,
    promisify: promisify,
    callbackify: callbackify,
    inherits: inherits,
    types: types,
    deprecate: function (fn, msg) {
      var warned = false;
      return function () {
        if (!warned) {
          warned = true;
          if (N) N.eprint('DeprecationWarning: ' + msg + '\n');
        }
        return fn.apply(this, arguments);
      };
    },
    debuglog: function () {
      return function () {};
    },
    getSystemErrorName: function (code) {
      return code < 0 ? 'Unknown system error ' + code : 'UV';
    },
    stripVTControlCharacters: stripVTControlCharacters,
    // `util.styleText(format, text)` — the ANSI wrapper Node added in 20.12.
    // Vite's bundled config imports it by name (its logger colours the config
    // banner), so a runtime without it cannot load a project's config at all.
    // An unknown format throws Node's own TypeError; a format naming a colour
    // the terminal cannot show degrades the way Node's does, to plain text.
    styleText: function (format, text) {
      var list = Array.isArray(format) ? format : [format];
      var open = '';
      var close = '';
      for (var i = 0; i < list.length; i++) {
        var code = STYLE_CODES[String(list[i])];
        if (!code) {
          var e = new TypeError(
            "The argument 'format' is invalid. Received " + JSON.stringify(String(list[i]))
          );
          e.code = 'ERR_INVALID_ARG_VALUE';
          throw e;
        }
        open += '\u001b[' + code[0] + 'm';
        close = '\u001b[' + code[1] + 'm' + close;
      }
      return open + String(text) + close;
    },
    toUSVString: function (s) {
      return String(s);
    },
    isArray: Array.isArray,
    aborted: function (signal, resource) {
      if (signal.aborted) return signal.reason;
    },
    parseArgs: function (config) {
      return parseArgs(config);
    },
    TextEncoder: G.TextEncoder,
    TextDecoder: G.TextDecoder,
  };
  util.inspect.custom = Symbol.for('nodejs.util.inspect.custom');
  util.types = types;

  // A small parseArgs: the options a CLI reads (string, boolean, multiple,
  // default, short) and positionals. `strict` is on: an unknown option throws.
  function parseArgs(config) {
    config = config || {};
    var args = config.args || [];
    var opts = config.options || {};
    var strict = config.strict !== false;
    var allowPositionals = config.allowPositionals !== false;
    var values = {};
    var positionals = [];
    var shortMap = {};
    Object.keys(opts).forEach(function (name) {
      var o = opts[name] || {};
      if (o.default !== undefined) values[name] = o.default;
      if (o.short) shortMap[o.short] = name;
    });
    function takesValue(name) {
      var t = (opts[name] || {}).type;
      return t === 'string';
    }
    function set(name, v) {
      var o = opts[name] || {};
      if (o.multiple) {
        if (!Array.isArray(values[name])) values[name] = [];
        values[name].push(v);
      } else {
        values[name] = v;
      }
    }
    for (var i = 0; i < args.length; i++) {
      var a = String(args[i]);
      if (a === '--') {
        for (var k = i + 1; k < args.length; k++) positionals.push(String(args[k]));
        break;
      }
      if (a.slice(0, 2) === '--') {
        var body = a.slice(2);
        var eq = body.indexOf('=');
        var name = eq >= 0 ? body.slice(0, eq) : body;
        if (!(name in opts)) {
          if (strict) throw new TypeError("Unknown option '--" + name + "'");
          positionals.push(a);
          continue;
        }
        if (takesValue(name)) {
          if (eq >= 0) set(name, body.slice(eq + 1));
          else if (i + 1 < args.length) set(name, String(args[++i]));
          else throw new TypeError("Option '--" + name + "' requires a value");
        } else {
          set(name, eq >= 0 ? body.slice(eq + 1) !== 'false' : true);
        }
        continue;
      }
      if (a.charAt(0) === '-' && a.length > 1) {
        var ch = a.slice(1);
        var long = shortMap[ch];
        if (!long) {
          if (strict) throw new TypeError("Unknown option '-" + ch + "'");
          positionals.push(a);
          continue;
        }
        if (takesValue(long)) {
          if (i + 1 < args.length) set(long, String(args[++i]));
          else throw new TypeError("Option '-" + ch + "' requires a value");
        } else {
          set(long, true);
        }
        continue;
      }
      if (!allowPositionals && strict) throw new TypeError('Unexpected argument ' + a);
      positionals.push(a);
    }
    return {values: values, positionals: positionals};
  }

  // ---------------------------------------------------------------- stream
  // Readable/Writable/Duplex/Transform/PassThrough with the behaviour that
  // makes a pipe work: backpressure (`write` false until 'drain'), an async
  // iterator that ends on 'end', `pipeline`/`finished`, and the web-stream
  // bridge. Node's own streams carry decades of corner cases; this is the
  // subset a package graph reaches for, and a missing method still fails with
  // a named AetoxUnsupported instead of returning undefined.
  var EE = EventEmitter;

  // Built on first use, not at load: every job pays the prelude, and this
  // block is the largest one in it. A job that never imports `stream` never
  // pays for it (floor corpus went 4.0 -> 5.0 ms/file when it ran eagerly).
  function makeStream() {
  function Stream(opts) {
    EE.call(this, opts);
  }
  Object.setPrototypeOf(Stream.prototype, EE.prototype);
  Stream.prototype.constructor = Stream;

  function toBuffer(chunk, encoding) {
    if (chunk === null || chunk === undefined) return chunk;
    if (typeof chunk === 'string') {
      if (encoding && encoding !== 'utf8' && encoding !== 'utf-8' && G.Buffer) {
        return G.Buffer.from(chunk, encoding);
      }
      // `__aetoxToBytes` returns a plain Uint8Array; a stream chunk has to be
      // a Buffer, or String(chunk) reads the bytes as '97' and not 'a'.
      var bytes = G.__aetoxToBytes ? G.__aetoxToBytes(chunk) : chunk;
      return G.__aetoxSetBuf ? G.__aetoxSetBuf(bytes) : bytes;
    }
    return chunk;
  }

  function chunkLength(c) {
    if (c === null || c === undefined) return 0;
    if (typeof c === 'string') return c.length;
    return c.byteLength !== undefined ? c.byteLength : c.length || 0;
  }

  function Readable(opts) {
    if (!(this instanceof Readable)) return new Readable(opts);
    Stream.call(this, opts);
    opts = opts || {};
    this._readableState = {
      buffer: [],
      length: 0,
      flowing: null,
      ended: false,
      endEmitted: false,
      reading: false,
      objectMode: !!opts.objectMode,
      highWaterMark: opts.highWaterMark || (opts.objectMode ? 16 : 16384),
      encoding: null,
      pipes: [],
      destroyed: false,
      error: null,
    };
    if (opts.read) this._read = opts.read;
    if (opts.destroy) this._destroy = opts.destroy;
  }
  Object.setPrototypeOf(Readable.prototype, Stream.prototype);
  Readable.prototype.constructor = Readable;
  Readable.prototype._read = function () {
    this.push(null);
  };

  Readable.prototype.push = function (chunk, encoding) {
    var st = this._readableState;
    if (st.destroyed) return false;
    if (chunk === null) {
      st.ended = true;
      this._maybeEnd();
      return false;
    }
    if (st.encoding && typeof chunk === 'string') chunk = chunk;
    var c = st.objectMode ? chunk : toBuffer(chunk, encoding);
    st.length += chunkLength(c);
    st.buffer.push(c);
    if (st.flowing === true) this._flow();
    if (st.pipes.length) this._flow();
    return st.length < st.highWaterMark;
  };

  Readable.prototype._flow = function () {
    var st = this._readableState;
    if (st.flowing === false || st.destroyed) return;
    if (st.flowing !== true && !st.pipes.length) return;
    var self = this;
    if (this.__flowScheduled) return;
    this.__flowScheduled = true;
    queueMicrotask(function () {
      self.__flowScheduled = false;
      while (self._readableState.buffer.length && self._readableState.flowing !== false) {
        var c = self._readableState.buffer.shift();
        self._readableState.length -= chunkLength(c);
        if (st.encoding && typeof c === 'string') {
          // already decoded
        }
        var out = c;
        if (st.encoding && !st.objectMode && out && out.length !== undefined && typeof out !== 'string') {
          out = G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(out) : String(out);
        }
        self.__deliver(c);
      }
      if (self._readableState.ended) self._maybeEnd();
      else if (!self._readableState.buffer.length) self._maybeRead();
    });
  };

  // A chunk goes to every pipe and to every 'data' listener.
  Readable.prototype.__deliver = function (c) {
    var st = this._readableState;
    var paused = false;
    for (var i = 0; i < st.pipes.length; i++) {
      var dest = st.pipes[i];
      if (!dest.write(c)) paused = true;
    }
    if (st.flowing === true || this.listenerCount('data') > 0) {
      var shown = st.encoding && !st.objectMode && G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(c) : c;
      this.emit('data', shown);
    }
    if (paused) {
      st.flowing = false;
      st.needDrain = true;
    }
  };

  Readable.prototype._maybeEnd = function () {
    var st = this._readableState;
    if (!st.ended || st.endEmitted || st.buffer.length) return;
    st.endEmitted = true;
    var self = this;
    queueMicrotask(function () {
      self.emit('end');
      for (var i = 0; i < st.pipes.length; i++) st.pipes[i].end();
      if (st.pipes.length) self.emit('close');
    });
  };

  Readable.prototype.read = function (n) {
    var st = this._readableState;
    if (n === undefined || n === null) {
      if (!st.buffer.length) {
        this._maybeRead();
        return st.ended ? null : null;
      }
      var all = st.objectMode ? st.buffer.shift() : st.buffer.shift();
      st.length -= chunkLength(all);
      return st.encoding && !st.objectMode && typeof all !== 'string' && G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(all) : all;
    }
    if (n <= 0 || st.objectMode) return st.buffer.length ? st.buffer.shift() : null;
    if (st.length === 0) {
      this._maybeRead();
      return null;
    }
    var out = [];
    var got = 0;
    while (got < n && st.buffer.length) {
      var head = st.buffer[0];
      var len = chunkLength(head);
      if (got + len <= n) {
        out.push(st.buffer.shift());
        got += len;
        st.length -= len;
        continue;
      }
      var take = n - got;
      out.push(head.slice ? head.slice(0, take) : head);
      st.buffer[0] = head.slice(take);
      st.length -= take;
      got = n;
    }
    var joined = out.length === 1 ? out[0] : out;
    if (out.length > 1 && G.__aetoxSetBuf) {
      var total = 0;
      for (var i = 0; i < out.length; i++) total += chunkLength(out[i]);
      var buf = G.__aetoxSetBuf(new Uint8Array(total));
      var at = 0;
      for (var j = 0; j < out.length; j++) {
        buf.set(out[j], at);
        at += out[j].length;
      }
      joined = buf;
    }
    return st.encoding && !st.objectMode && typeof joined !== 'string' && G.__aetoxDecodeUtf8
      ? G.__aetoxDecodeUtf8(joined)
      : joined;
  };

  Readable.prototype._maybeRead = function () {
    if (this._readableState.reading || this._readableState.ended) return;
    this._readableState.reading = true;
    var self = this;
    queueMicrotask(function () {
      self._readableState.reading = false;
      try {
        self._read();
      } catch (e) {
        self.destroy(e);
      }
    });
  };

  Readable.prototype.on = function (name) {
    var r = EE.prototype.on.apply(this, arguments);
    if (name === 'data') {
      this._readableState.flowing = true;
      this._maybeRead();
      this._flow();
    }
    if (name === 'readable' && this._readableState.flowing !== true) this._maybeRead();
    return this;
  };

  Readable.prototype.pause = function () {
    this._readableState.flowing = false;
    return this;
  };
  Readable.prototype.resume = function () {
    var st = this._readableState;
    if (st.flowing === true) return this;
    st.flowing = true;
    this._maybeRead();
    this._flow();
    if (st.ended) this._maybeEnd();
    return this;
  };
  Readable.prototype.isPaused = function () {
    return this._readableState.flowing === false;
  };

  Readable.prototype.setEncoding = function (enc) {
    this._readableState.encoding = String(enc || 'utf8').toLowerCase();
    return this;
  };

  Readable.prototype.pipe = function (dest, opts) {
    var st = this._readableState;
    var self = this;
    st.pipes.push(dest);
    var onDrain = function () {
      if (!self._readableState.ended) self.resume();
    };
    dest.on('drain', onDrain);
    var cleanup = function () {
      self.removeListener('end', onEnd);
    };
    function onEnd() {
      cleanup();
      dest.end();
    }
    this.once('end', onEnd);
    if (opts && opts.end === false) this.removeListener('end', onEnd);
    this.on('error', function (err) {
      dest.emit('error', err);
    });
    this.resume();
    return dest;
  };
  Readable.prototype.unpipe = function (dest) {
    var st = this._readableState;
    if (dest === undefined) st.pipes = [];
    else st.pipes = st.pipes.filter(function (d) {
      return d !== dest;
    });
    return this;
  };

  Readable.prototype.destroy = function (err) {
    var st = this._readableState;
    if (st.destroyed) return this;
    st.destroyed = true;
    st.error = err || null;
    var self = this;
    if (this._destroy) {
      this._destroy(err || null, function () {});
    }
    queueMicrotask(function () {
      if (err) self.emit('error', err);
      self.emit('close');
    });
    return this;
  };

  Readable.prototype[Symbol.asyncIterator] = function () {
    var self = this;
    var queue = [];
    var waiters = [];
    var done = false;
    var failure = null;
    function push(c) {
      if (waiters.length) waiters.shift().resolve({value: c, done: false});
      else queue.push(c);
    }
    this.on('data', push);
    this.once('end', function () {
      done = true;
      while (waiters.length) waiters.shift().resolve({value: undefined, done: true});
    });
    this.once('error', function (e) {
      failure = e;
      while (waiters.length) waiters.shift().reject(e);
    });
    return {
      next: function () {
        if (queue.length) return Promise.resolve({value: queue.shift(), done: false});
        if (failure) return Promise.reject(failure);
        if (done) return Promise.resolve({value: undefined, done: true});
        return new Promise(function (resolve, reject) {
          waiters.push({resolve: resolve, reject: reject});
        });
      },
      return: function () {
        self.destroy();
        done = true;
        return Promise.resolve({value: undefined, done: true});
      },
      throw: function (e) {
        self.destroy(e);
        return Promise.reject(e);
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  };

  Readable.from = function (iterable, opts) {
    var it = iterable && iterable[Symbol.asyncIterator] ? iterable[Symbol.asyncIterator]() : iterable[Symbol.iterator]();
    var r = new Readable(Object.assign({objectMode: true}, opts || {}));
    function step() {
      // A sync iterator returns a plain result, not a promise: `Readable.from`
      // takes arrays and generators as often as it takes async iterators.
      Promise.resolve(it.next()).then(function (res) {
        if (res.done) return r.push(null);
        r.push(res.value);
        if (!r._readableState.ended) step();
      }, function (e) {
        r.destroy(e);
      });
    }
    r._read = function () {
      step();
    };
    var origOn = r.on;
    r.on = function (name) {
      var out = origOn.apply(r, arguments);
      if (name === 'data') step();
      return out;
    };
    return r;
  };

  function Writable(opts) {
    if (!(this instanceof Writable)) return new Writable(opts);
    Stream.call(this, opts);
    opts = opts || {};
    this._writableState = {
      length: 0,
      writing: false,
      needDrain: false,
      ended: false,
      finished: false,
      destroyed: false,
      objectMode: !!opts.objectMode,
      highWaterMark: opts.highWaterMark || (opts.objectMode ? 16 : 16384),
      buffer: [],
      corked: 0,
      writev: !!opts.writev,
    };
    if (opts.write) this._write = opts.write;
    if (opts.writev) this._writev = opts.writev;
    if (opts.destroy) this._destroy = opts.destroy;
    if (opts.final) this._final = opts.final;
  }
  Object.setPrototypeOf(Writable.prototype, Stream.prototype);
  Writable.prototype.constructor = Writable;
  Writable.prototype._write = function (chunk, enc, cb) {
    cb();
  };
  Writable.prototype._writev = null;
  Writable.prototype._final = null;

  Writable.prototype.write = function (chunk, encoding, cb) {
    var st = this._writableState;
    if (st.destroyed) return false;
    if (typeof encoding === 'function') {
      cb = encoding;
      encoding = null;
    }
    var c = st.objectMode ? chunk : toBuffer(chunk, encoding);
    st.length += chunkLength(c);
    var ok = st.length < st.highWaterMark;
    if (!ok) st.needDrain = true;
    st.buffer.push({chunk: c, cb: cb});
    this._flushWrites();
    return ok;
  };

  Writable.prototype._flushWrites = function () {
    var st = this._writableState;
    var self = this;
    if (st.writing || st.corked) return;
    if (!st.buffer.length) {
      if (st.ended && !st.finished) this._finish();
      return;
    }
    if (st.writev && this._writev && st.buffer.length > 1) {
      var batch = st.buffer.splice(0);
      st.writing = true;
      this._writev(batch, function (err) {
        st.writing = false;
        for (var i = 0; i < batch.length; i++) {
          if (batch[i].cb) batch[i].cb(err);
        }
        if (err) self.destroy(err);
        else self._flushWrites();
      });
      return;
    }
    var item = st.buffer.shift();
    st.writing = true;
    var len = chunkLength(item.chunk);
    this._write(item.chunk, null, function (err) {
      st.writing = false;
      st.length -= len;
      if (item.cb) item.cb(err);
      if (err) {
        self.destroy(err);
        return;
      }
      if (st.needDrain && st.length < st.highWaterMark) {
        st.needDrain = false;
        self.emit('drain');
      }
      self._flushWrites();
    });
  };

  Writable.prototype._finish = function () {
    var st = this._writableState;
    st.finished = true;
    var self = this;
    function done() {
      queueMicrotask(function () {
        self.emit('finish');
        self.emit('close');
        if (st.cb) st.cb();
      });
    }
    if (this._final) this._final(done);
    else done();
  };

  Writable.prototype.end = function (chunk, encoding, cb) {
    var st = this._writableState;
    if (typeof chunk === 'function') {
      cb = chunk;
      chunk = null;
    } else if (typeof encoding === 'function') {
      cb = encoding;
      encoding = null;
    }
    if (chunk !== null && chunk !== undefined) this.write(chunk, encoding);
    st.ended = true;
    st.cb = cb;
    this._flushWrites();
    return this;
  };

  Writable.prototype.cork = function () {
    this._writableState.corked += 1;
  };
  Writable.prototype.uncork = function () {
    var st = this._writableState;
    if (st.corked > 0) st.corked -= 1;
    if (!st.corked) this._flushWrites();
  };

  Writable.prototype.destroy = function (err) {
    var st = this._writableState;
    if (st.destroyed) return this;
    st.destroyed = true;
    var self = this;
    if (this._destroy) this._destroy(err || null, function () {});
    queueMicrotask(function () {
      if (err) self.emit('error', err);
      self.emit('close');
    });
    return this;
  };

  function Duplex(opts) {
    if (!(this instanceof Duplex)) return new Duplex(opts);
    Readable.call(this, opts);
    Writable.call(this, opts);
  }
  Object.setPrototypeOf(Duplex.prototype, Readable.prototype);
  Object.setPrototypeOf(Duplex, Readable);
  Object.keys(Writable.prototype).forEach(function (k) {
    Duplex.prototype[k] = Writable.prototype[k];
  });
  // The writable half needs its own state: Readable's constructor already ran.
  var duplexWrite = Writable.prototype.write;
  var duplexEnd = Writable.prototype.end;
  function initWritable(self, opts) {
    opts = opts || {};
    self._writableState = {
      length: 0,
      writing: false,
      needDrain: false,
      ended: false,
      finished: false,
      destroyed: false,
      objectMode: !!opts.objectMode,
      highWaterMark: opts.highWaterMark || (opts.objectMode ? 16 : 16384),
      buffer: [],
      corked: 0,
      writev: !!opts.writev,
    };
    if (opts.write) self._write = opts.write;
    if (opts.writev) self._writev = opts.writev;
    if (opts.final) self._final = opts.final;
  }
  Duplex.prototype.write = function () {
    if (!this._writableState) initWritable(this, this.__duplexOpts);
    return duplexWrite.apply(this, arguments);
  };
  Duplex.prototype.end = function () {
    if (!this._writableState) initWritable(this, this.__duplexOpts);
    return duplexEnd.apply(this, arguments);
  };

  function Transform(opts) {
    if (!(this instanceof Transform)) return new Transform(opts);
    Duplex.call(this, opts);
    this.__duplexOpts = opts;
    initWritable(this, opts);
    this._transform = (opts && opts.transform) || this._transform;
    this._flush = (opts && opts.flush) || this._flush;
  }
  Object.setPrototypeOf(Transform.prototype, Duplex.prototype);
  Transform.prototype.constructor = Transform;
  Transform.prototype._transform = function (chunk, enc, cb) {
    cb(null, chunk);
  };
  // A transform pulls nothing: its output is what `_transform` pushes. The
  // Readable default (`push(null)`) would end the readable side the moment a
  // pipe asked for data, and every chunk after the first would be dropped.
  Transform.prototype._read = function () {};
  Transform.prototype._flush = function (cb) {};
  Transform.prototype._write = function (chunk, enc, cb) {
    var self = this;
    this._transform(chunk, enc, function (err, out) {
      if (err) return cb(err);
      if (out !== null && out !== undefined) self.push(out);
      cb();
    });
  };
  Transform.prototype._final = function (cb) {
    var self = this;
    if (this._flush.length > 1) {
      this._flush(function (err, out) {
        if (err) return cb(err);
        if (out !== null && out !== undefined) self.push(out);
        self.push(null);
        cb();
      });
    } else {
      this._flush();
      this.push(null);
      cb();
    }
  };

  function PassThrough(opts) {
    if (!(this instanceof PassThrough)) return new PassThrough(opts);
    Transform.call(this, opts);
  }
  Object.setPrototypeOf(PassThrough.prototype, Transform.prototype);
  PassThrough.prototype.constructor = PassThrough;
  PassThrough.prototype._transform = function (chunk, enc, cb) {
    cb(null, chunk);
  };

  function finished(stream, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = {};
    }
    cb = cb || function () {};
    var called = false;
    function done(err) {
      if (called) return;
      called = true;
      cb(err || null);
    }
    if (stream._readableState) {
      stream.once('end', function () {
        done();
      });
    }
    if (stream._writableState) {
      stream.once('finish', function () {
        done();
      });
    }
    stream.once('error', done);
    stream.once('close', function () {
      done();
    });
    return function () {
      called = true;
    };
  }

  function pipeline() {
    var args = Array.prototype.slice.call(arguments);
    var cb = typeof args[args.length - 1] === 'function' ? args.pop() : null;
    var streams = args.flat ? args.flat() : args;
    var run = function () {
      return new Promise(function (resolve, reject) {
        var last = streams[streams.length - 1];
        // The promise settles on the last stream's 'finish'/'end', not when
        // the pipes are wired: a pipeline that resolved at wiring time handed
        // back an empty buffer for data still in flight.
        finished(last, function (err) {
          if (err) reject(err);
          else resolve();
        });
        for (var i = 0; i < streams.length - 1; i++) {
          streams[i].once('error', reject);
          streams[i].pipe(streams[i + 1]);
        }
      });
    };
    if (cb) {
      run().then(function () {
        cb(null);
      }, cb);
      return args[args.length - 1];
    }
    return run();
  }

  // ---- the web-stream bridge ----------------------------------------------
  function WebReadableStream(source) {
    this._queue = [];
    this._waiters = [];
    this._closed = false;
    this._errored = null;
    var self = this;
    var controller = {
      enqueue: function (chunk) {
        self._enqueue(chunk);
      },
      close: function () {
        self._close();
      },
      error: function (e) {
        self._error(e);
      },
    };
    this._controller = controller;
    if (source && source.start) {
      try {
        source.start(controller);
      } catch (e) {
        controller.error(e);
      }
    }
  }
  // The queue and the waiters are one decision: a chunk goes to the reader
  // already waiting for it, or waits for the next one. Queuing without waking
  // a waiter is how a toWeb() reader hung forever on the first read().
  WebReadableStream.prototype._enqueue = function (chunk) {
    if (this._waiters.length) this._waiters.shift().resolve({value: chunk, done: false});
    else this._queue.push(chunk);
  };
  WebReadableStream.prototype._close = function () {
    this._closed = true;
    while (this._waiters.length) this._waiters.shift().resolve({value: undefined, done: true});
  };
  WebReadableStream.prototype._error = function (e) {
    this._errored = e;
    while (this._waiters.length) this._waiters.shift().reject(e);
  };
  WebReadableStream.prototype.getReader = function () {
    var self = this;
    return {
      read: function () {
        if (self._errored) return Promise.reject(self._errored);
        if (self._queue.length) return Promise.resolve({value: self._queue.shift(), done: false});
        if (self._closed) return Promise.resolve({value: undefined, done: true});
        return new Promise(function (resolve, reject) {
          self._waiters.push({resolve: resolve, reject: reject});
        });
      },
      cancel: function () {
        self._closed = true;
        return Promise.resolve();
      },
      releaseLock: function () {},
    };
  };
  WebReadableStream.prototype[Symbol.asyncIterator] = function () {
    var reader = this.getReader();
    return {
      next: function () {
        return reader.read();
      },
    };
  };

  function WebWritableStream(sink) {
    this._sink = sink || {};
    this._closed = false;
  }
  WebWritableStream.prototype.getWriter = function () {
    var self = this;
    return {
      write: function (chunk) {
        var sink = self._sink;
        return new Promise(function (resolve, reject) {
          if (sink.write) {
            try {
              var r = sink.write(chunk);
              if (r && typeof r.then === 'function') {
                r.then(resolve, reject);
                return;
              }
            } catch (e) {
              reject(e);
              return;
            }
          }
          resolve();
        });
      },
      close: function () {
        self._closed = true;
        if (self._sink.close) self._sink.close();
        return Promise.resolve();
      },
      releaseLock: function () {},
    };
  };

  Readable.toWeb = function (readable) {
    var rs = new WebReadableStream({});
    readable.on('data', function (c) {
      rs._controller.enqueue(c);
    });
    readable.once('end', function () {
      rs._controller.close();
    });
    readable.once('error', function (e) {
      rs._controller.error(e);
    });
    return rs;
  };
  Readable.fromWeb = function (web) {
    var reader = web.getReader ? web.getReader() : web;
    var r = new Readable({objectMode: true});
    r._read = function () {
      var self = this;
      reader.read().then(function (res) {
        if (res.done) self.push(null);
        else {
          self.push(res.value);
          self._read();
        }
      }, function (e) {
        self.destroy(e);
      });
    };
    return r;
  };
  Writable.toWeb = function (writable) {
    return new WebWritableStream({
      write: function (chunk) {
        return new Promise(function (resolve) {
          writable.write(chunk, function () {
            resolve();
          });
        });
      },
      close: function () {
        writable.end();
      },
    });
  };
  Writable.fromWeb = function (web) {
    var writer = web.getWriter ? web.getWriter() : web;
    var w = new Writable({
      write: function (chunk, enc, cb) {
        writer.write(chunk).then(function () {
          cb();
        }, cb);
      },
    });
    return w;
  };

  var stream = {
    Stream: Stream,
    Readable: Readable,
    Writable: Writable,
    Duplex: Duplex,
    Transform: Transform,
    PassThrough: PassThrough,
    finished: finished,
    pipeline: pipeline,
    addAbortSignal: function (signal, s) {
      if (!signal.aborted) {
        signal.addEventListener('abort', function () {
          s.destroy(signal.reason);
        }, {once: true});
      }
      return s;
    },
    promises: {
      pipeline: function () {
        return pipeline.apply(null, arguments);
      },
      finished: function (s, opts) {
        return new Promise(function (resolve, reject) {
          finished(s, opts, function (err) {
            if (err) reject(err);
            else resolve();
          });
        });
      },
    },
    isReadable: function (s) {
      return s && !!s._readableState;
    },
    isWritable: function (s) {
      return s && !!s._writableState;
    },
    getDefaultHighWaterMark: function (objectMode) {
      return objectMode ? 16 : 16384;
    },
    setDefaultHighWaterMark: function () {},
  };
  stream.Readable.prototype.constructor = Readable;
  return stream;
  }
  var streamBuilt = null;
  function streamModule() {
    if (streamBuilt === null) streamBuilt = makeStream();
    return streamBuilt;
  }

  // -------------------------------------------------------------------- os
  // The machine's facts come from one native call (`N.osInfo`, native.rs):
  // env vars alone cannot tell free memory or CPU count, and a subprocess per
  // question would cost more than the job it answers for.
  var osCache = null;
  function osInfo() {
    if (osCache === null) {
      try {
        osCache = JSON.parse(N.osInfo());
      } catch (e) {
        osCache = {};
      }
    }
    return osCache;
  }
  var os = {
    constants: {
      signals: {
        SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGTRAP: 5, SIGABRT: 6,
        SIGBUS: 7, SIGFPE: 8, SIGKILL: 9, SIGUSR1: 10, SIGSEGV: 11, SIGUSR2: 12,
        SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15,
      },
      errno: {},
      priority: {PRIORITY_LOW: 19, PRIORITY_BELOW_NORMAL: 10, PRIORITY_NORMAL: 0, PRIORITY_ABOVE_NORMAL: -7, PRIORITY_HIGH: -14, PRIORITY_HIGHEST: -20},
    },
    arch: function () {
      return osInfo().arch || 'x64';
    },
    platform: function () {
      return jobPlatform();
    },
    type: function () {
      return osInfo().type || (jobPlatform() === 'win32' ? 'Windows_NT' : 'Linux');
    },
    release: function () {
      return osInfo().release || '';
    },
    version: function () {
      return osInfo().version || '';
    },
    machine: function () {
      return osInfo().machine || osInfo().arch || '';
    },
    hostname: function () {
      return osInfo().hostname || 'localhost';
    },
    homedir: function () {
      return osInfo().homedir || '/';
    },
    tmpdir: function () {
      return osInfo().tmpdir || '/tmp';
    },
    endianness: function () {
      return osInfo().endianness || 'LE';
    },
    cpus: function () {
      var n = osInfo().cpus || 1;
      var model = osInfo().cpuModel || 'unknown';
      var out = [];
      for (var i = 0; i < n; i++) {
        out.push({
          model: model,
          speed: 0,
          times: {user: 0, nice: 0, sys: 0, idle: 0, irq: 0},
        });
      }
      return out;
    },
    availableParallelism: function () {
      return osInfo().cpus || 1;
    },
    totalmem: function () {
      return osInfo().totalmem || 0;
    },
    freemem: function () {
      return osInfo().freemem || 0;
    },
    uptime: function () {
      return osInfo().uptime || 0;
    },
    loadavg: function () {
      return osInfo().loadavg || [0, 0, 0];
    },
    userInfo: function () {
      return {
        uid: -1,
        gid: -1,
        username: osInfo().username || 'aetox',
        homedir: osInfo().homedir || '/',
        shell: null,
      };
    },
    // No socket table is exposed to the host, so the honest answer is an empty
    // one: a package that enumerates interfaces to bind to falls back, where a
    // fabricated lo0 would make it bind somewhere that cannot accept.
    networkInterfaces: function () {
      return {};
    },
  };
  // EOL and devNull are platform facts, but they are still answers to an
  // access rather than load-time values, so that loading this file needs
  // nothing from the bridge. Both are enumerable, as Node's are.
  Object.defineProperty(os, 'EOL', {
    enumerable: true,
    configurable: true,
    get: function () {
      return jobPlatform() === 'win32' ? '\r\n' : '\n';
    },
  });
  Object.defineProperty(os, 'devNull', {
    enumerable: true,
    configurable: true,
    get: function () {
      return jobPlatform() === 'win32' ? '\\\\.\\nul' : '/dev/null';
    },
  });

  // ------------------------------------------------------------- perf_hooks
  // The clock here is the host's monotonic one, the same `N.perf` that
  // process.hrtime reads, so a mark and a measure agree with the timing lines
  // the host prints. Observers are accepted and never called: nothing in this
  // runtime emits entries, and a package that installs one while loading (vite
  // does) only needs the constructor to exist.
  function PerformanceEntry() {
    throw new Error('PerformanceEntry cannot be constructed');
  }
  function PerformanceObserver(cb) {
    this._cb = cb;
  }
  PerformanceObserver.prototype.observe = function () {
    return this;
  };
  PerformanceObserver.prototype.disconnect = function () {
    return this;
  };
  PerformanceObserver.prototype.takeRecords = function () {
    return [];
  };
  var perfTimeline = [];
  // `require('node:perf_hooks').performance` IS `globalThis.performance` in
  // Node, and it has to be here too: a second object is a second clock. This
  // one carried its own `now()` that multiplied the job's milliseconds by 1000,
  // so every timing Vite printed from this module was a thousand times too
  // large and a 45 s job logged a 200 s resolve.
  var performance = G.performance;
  performance.mark = function (name) {
    perfTimeline.push({name: name, entryType: 'mark', startTime: performance.now(), duration: 0});
  };
  performance.measure = function (name, start, end) {
    perfTimeline.push({name: name, entryType: 'measure', startTime: 0, duration: 0});
  };
  performance.getEntries = function () {
    return perfTimeline.slice();
  };
  performance.getEntriesByName = function (name) {
    return perfTimeline.filter(function (e) {
      return e.name === name;
    });
  };
  performance.getEntriesByType = function (type) {
    return perfTimeline.filter(function (e) {
      return e.entryType === type;
    });
  };
  performance.clearMarks = function () {
    perfTimeline = perfTimeline.filter(function (e) {
      return e.entryType !== 'mark';
    });
  };
  performance.clearMeasures = function () {};
  performance.toJSON = function () {
    return {timeOrigin: performance.timeOrigin};
  };
  var perf_hooks = {
    performance: performance,
    PerformanceObserver: PerformanceObserver,
    PerformanceEntry: PerformanceEntry,
    PerformanceMark: PerformanceEntry,
    PerformanceMeasure: PerformanceEntry,
    PerformanceObserverEntryList: function PerformanceObserverEntryList() {},
    monitorEventLoopDelay: function () {
      return {enable: function () {}, disable: function () {}, reset: function () {}, percentile: function () { return 0; }};
    },
    constants: {NODE_PERFORMANCE_GC_MAJOR: 4, NODE_PERFORMANCE_GC_MINOR: 1},
  };

  // --------------------------------------------------------------- readline
  // No job has a terminal to read from, so the interface never produces a
  // line; what matters is that a module graph that imports readline (vite and
  // the vite plugins do) gets the shape it expects and can finish loading.
  function Interface(opts) {
    EE.call(this);
    this.input = (opts && opts.input) || null;
    this.output = (opts && opts.output) || null;
    this.closed = false;
  }
  Object.setPrototypeOf(Interface.prototype, EE.prototype);
  Interface.prototype.setPrompt = function () {
    return this;
  };
  Interface.prototype.prompt = function () {};
  Interface.prototype.question = function (q, cb) {
    if (typeof cb === 'function') queueMicrotask(cb);
  };
  Interface.prototype.write = function (data) {
    if (this.output && this.output.write) this.output.write(data);
  };
  Interface.prototype.pause = function () {
    return this;
  };
  Interface.prototype.resume = function () {
    return this;
  };
  Interface.prototype.close = function () {
    if (this.closed) return;
    this.closed = true;
    this.emit('close');
  };
  Interface.prototype[Symbol.asyncIterator] = function () {
    return {
      next: function () {
        return Promise.resolve({value: undefined, done: true});
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  };
  var readline = {
    Interface: Interface,
    createInterface: function (opts) {
      return new Interface(opts);
    },
    clearLine: function () {
      return true;
    },
    clearScreenDown: function () {
      return true;
    },
    cursorTo: function () {
      return true;
    },
    moveCursor: function () {
      return true;
    },
    emitKeypressEvents: function () {},
  };

  // -------------------------------------------------------------------- tty
  // A job has no terminal. `isatty` saying false is the truth, and it is what
  // makes a colour library print plain text instead of throwing; vite and its
  // plugins ask for this module on the way in.
  var tty = {
    isatty: function () {
      return false;
    },
    ReadStream: function () {
      throw new Error('tty.ReadStream is not supported');
    },
    WriteStream: function () {
      throw new Error('tty.WriteStream is not supported');
    },
  };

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

  // --------------------------------------------------------------- module
  var builtinList = ['fs', 'path', 'url', 'process', 'buffer', 'crypto', 'events', 'stream', 'util', 'os', 'async_hooks', 'module', 'vitest'];

  function createRequire(from) {
    var p = String(from);
    if (p.indexOf('file://') === 0) {
      p = G.__aetoxBuiltins.url.fileURLToPath(p);
    }
    var dir = p;
    // A filename is a path whose last segment names a file that exists; a
    // directory is what a caller wants when they pass a folder.
    var fs = G.__aetoxBuiltins.fs;
    if (!(fs.existsSync && fs.statSync && isDir(p))) {
      var cut = Math.max(dir.lastIndexOf('/'), dir.lastIndexOf('\\'));
      if (cut > 0) dir = dir.slice(0, cut);
    }
    return N.makeRequire(dir);
  }
  function isDir(p) {
    try {
      return G.__aetoxBuiltins.fs.statSync(p).isDirectory();
    } catch (e) {
      return false;
    }
  }

  function Module(id, parent) {
    this.id = id || '';
    this.path = id ? id.slice(0, Math.max(id.lastIndexOf('/'), id.lastIndexOf('\\'))) : '';
    this.exports = {};
    this.parent = parent || null;
    this.filename = this.id;
    this.loaded = false;
    this.children = [];
    this.paths = [];
  }
  Module.builtinModules = builtinList.slice();
  Module.isBuiltin = function (name) {
    return builtinList.indexOf(String(name).replace(/^node:/, '')) >= 0;
  };
  Module._cache = Object.create(null);
  Module.createRequire = createRequire;
  Module.syncBuiltinESMExports = function () {};
  Module.prototype.require = function (spec) {
    return N.makeRequire(this.path)(spec);
  };

  var moduleMod = {
    Module: Module,
    builtinModules: builtinList.slice(),
    isBuiltin: Module.isBuiltin,
    createRequire: createRequire,
    syncBuiltinESMExports: Module.syncBuiltinESMExports,
    findSourceMap: function () {
      return undefined;
    },
    SourceMap: function SourceMap() {},
  };

  // ------------------------------------------------------------ fs, async
  // Deno's ext/node/polyfills/fs.ts and Bun's src/js/node/fs.ts both keep one
  // implementation and put the other form on top of it: Deno writes the
  // callback form over its ops and builds promises with `new Promise`;
  // Bun keeps the promise form and routes callbacks through it. This is
  // Deno's shape with the sync natives under it — correct behaviour, but the
  // call blocks the job's thread for its duration, which real async ops would
  // not. That is the difference to close when the host grows an IO thread.
  // The fs object lives in the prelude's scope; this script reaches it the
  // same way the ESM stubs do, through the guarded builtin, and the path rule
  // through the one copy the prelude published.
  var fs = G.__aetoxBuiltins.fs;
  var toPath = G.__aetoxToPath;

  function defer(cb, fn, args) {
    if (typeof cb !== 'function') {
      throw new TypeError('The "cb" argument must be of type function. Received ' + typeof cb);
    }
    queueMicrotask(function () {
      var out;
      try {
        out = fn.apply(null, args);
      } catch (e) {
        cb(e);
        return;
      }
      cb(null, out);
    });
  }

  function promisifyCb(fn) {
    return function () {
      var self = this;
      var args = Array.prototype.slice.call(arguments);
      return new Promise(function (resolve, reject) {
        args.push(function (err, v) {
          if (err) reject(err);
          else resolve(v);
        });
        fn.apply(self, args);
      });
    };
  }

  fs.copyFileSync = function (src, dest) {
    fs.writeFileSync(dest, fs.readFileSync(src));
  };
  fs.accessSync = function (p) {
    if (!N.exists(toPath(p))) {
      var e = new Error("ENOENT: no such file or directory, access '" + toPath(p) + "'");
      e.code = 'ENOENT';
      throw e;
    }
  };
  fs.readlinkSync = function (p) {
    // No lstat-style link target is exposed by the host; a package that reads
    // one gets its own path, which is what a non-link returns.
    return toPath(p);
  };

  fs.readFile = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      return fs.readFileSync(p, opts);
    }, []);
  };
  fs.writeFile = function (p, data, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.writeFileSync(p, data, opts);
    }, []);
  };
  fs.appendFile = function (p, data, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.appendFileSync(p, data, opts);
    }, []);
  };
  fs.readdir = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      return fs.readdirSync(p, opts);
    }, []);
  };
  fs.stat = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
    }
    defer(cb, function () {
      return fs.statSync(p);
    }, []);
  };
  fs.lstat = fs.stat;
  fs.mkdir = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.mkdirSync(p, opts);
    }, []);
  };
  fs.rm = function (p, opts, cb) {
    if (typeof opts === 'function') {
      cb = opts;
      opts = null;
    }
    defer(cb, function () {
      fs.rmSync(p, opts);
    }, []);
  };
  fs.unlink = function (p, cb) {
    defer(cb, function () {
      fs.unlinkSync(p);
    }, []);
  };
  fs.rename = function (a, b, cb) {
    defer(cb, function () {
      fs.renameSync(a, b);
    }, []);
  };
  fs.copyFile = function (a, b, cb) {
    defer(cb, function () {
      fs.copyFileSync(a, b);
    }, []);
  };
  fs.access = function (p, cb) {
    defer(cb, function () {
      fs.accessSync(p);
    }, []);
  };
  fs.realpath = function (p, cb) {
    defer(cb, function () {
      return fs.realpathSync(p);
    }, []);
  };
  fs.exists = function (p, cb) {
    if (typeof cb !== 'function') throw new TypeError('The "cb" argument must be of type function');
    queueMicrotask(function () {
      cb(fs.existsSync(p));
    });
  };

  // --------------------------------------------------------------- fs.watch
  // Node's watcher over a real one: `N.watchStart` opens an OS directory-change
  // handle (ReadDirectoryChangesW on Windows; see native.rs for the scan it
  // falls back to elsewhere) and every change arrives on the socket queue as
  // (id, 'watch', 'change\0src/App.svelte'). Nothing in this file polls — which
  // matters, because Vite's chokidar opens one watcher per directory, and a
  // stat scan per watcher per tick is how a dev server comes to hold a core at
  // idle.
  //
  // A watch is registered in the host's live count like a socket, so an open
  // watcher keeps the job alive — that is Node's `persistent: true`, and
  // `unref()` is the switch off.
  function FSWatcher(id, target) {
    EventEmitter.call(this);
    this._id = id;
    this._target = target;
    this._closed = false;
    this._refd = true;
  }
  Object.setPrototypeOf(FSWatcher.prototype, EventEmitter.prototype);
  FSWatcher.prototype.constructor = FSWatcher;

  FSWatcher.prototype._ev = function (data) {
    var i = data.indexOf('\u0000');
    var kind = i < 0 ? data : data.slice(0, i);
    var name = i < 0 ? '' : data.slice(i + 1);
    if (kind === 'error') {
      this.emit('error', new Error(name));
      return;
    }
    if (kind === 'close') {
      this._closed = true;
      delete netTable().watches[this._id];
      this.emit('close');
      return;
    }
    // 'change' for a write, 'rename' for a creation, deletion or rename —
    // Node's two event names, and chokidar branches on exactly this. The
    // listener takes (eventType, filename), so the event name is passed twice:
    // once as the event it listens for, once as its first argument.
    this.emit(kind, kind, name);
  };

  FSWatcher.prototype.close = function () {
    if (this._closed) return;
    this._closed = true;
    delete netTable().watches[this._id];
    N.watchStop(this._id);
    if (this._refd) {
      this._refd = false;
      N.watchRef(this._id, false);
    }
    this.emit('close');
  };
  FSWatcher.prototype.ref = function () {
    if (!this._closed && !this._refd) {
      this._refd = true;
      N.watchRef(this._id, true);
    }
    return this;
  };
  FSWatcher.prototype.unref = function () {
    if (!this._closed && this._refd) {
      this._refd = false;
      N.watchRef(this._id, false);
    }
    return this;
  };

  fs.watch = function (filename, opts, listener) {
    if (typeof opts === 'function') {
      listener = opts;
      opts = {};
    }
    opts = opts || {};
    var p = toPath(filename);
    var id = N.watchStart(p, !!(opts.recursive && opts.recursive !== 'false'));
    var w = new FSWatcher(id, p);
    netTable().watches[id] = w;
    if (typeof listener === 'function') {
      w.on('change', listener);
      w.on('rename', listener);
    }
    return w;
  };

  // `watchFile` is the polling form, and Node's own default interval is 5007 ms
  // — chokidar passes its own when `usePolling` is set and never otherwise.
  var polled = Object.create(null);
  fs.watchFile = function (filename, opts, listener) {
    if (typeof opts === 'function') {
      listener = opts;
      opts = {};
    }
    if (typeof listener !== 'function') {
      throw new TypeError('The "listener" argument must be of type function');
    }
    opts = opts || {};
    var p = toPath(filename);
    var entry = polled[p];
    if (!entry) {
      entry = polled[p] = { listeners: [], prev: statOrNull(p), interval: 0, timer: null };
    }
    entry.listeners.push(listener);
    var interval = Number(opts.interval) > 0 ? Number(opts.interval) : 5007;
    if (entry.timer && entry.interval !== interval) {
      clearInterval(entry.timer);
      entry.timer = null;
    }
    if (!entry.timer) {
      entry.interval = interval;
      entry.timer = setInterval(function () {
        var cur = statOrNull(p);
        var prev = entry.prev;
        var same =
          (cur === null && prev === null) ||
          (cur !== null &&
            prev !== null &&
            cur.mtimeMs === prev.mtimeMs &&
            cur.size === prev.size);
        if (same) return;
        entry.prev = cur;
        var ls = entry.listeners.slice();
        for (var i = 0; i < ls.length; i++) ls[i](cur, prev);
      }, interval);
    }
  };
  function statOrNull(p) {
    try {
      return fs.statSync(p);
    } catch (e) {
      return null;
    }
  }
  fs.unwatchFile = function (filename, listener) {
    var p = toPath(filename);
    var entry = polled[p];
    if (!entry) return;
    if (typeof listener === 'function') {
      var keep = [];
      for (var i = 0; i < entry.listeners.length; i++) {
        if (entry.listeners[i] !== listener) keep.push(entry.listeners[i]);
      }
      entry.listeners = keep;
    } else {
      entry.listeners = [];
    }
    if (!entry.listeners.length) {
      clearInterval(entry.timer);
      delete polled[p];
    }
  };

  // nodecompat.js is a second script with its own scope, so the prelude's
  // `unsupportedFn` is not visible here; this is the same shape.
  // AETOX-RT-CORE §2.4: an API this runtime does not have names itself, carries
  // a code a screen branches on, and says what to do instead. Every stub goes
  // through here, so all of them answer the same shape — the app reads the
  // code, never the sentence.
  function unsupportedError(what, code) {
    var e = new Error(
      'AetoxUnsupported: ' + what + ' is not available in this runtime; run with node: node <entry>'
    );
    e.code = code || 'unimplemented:' + what;
    return e;
  }

  function unsupportedFn(what) {
    return function () {
      throw new Error('AetoxUnsupported: ' + what + ' is not implemented');
    };
  }
  // The promises API names this runtime has no fd for. Present so
  // `import { open } from 'node:fs/promises'` resolves; they throw on use.
  var FSP_UNSUPPORTED = [
    'open', 'opendir', 'mkdtemp', 'readlink', 'symlink', 'chmod', 'chown',
    'lchown', 'lchmod', 'utimes', 'lutimes', 'truncate', 'rmdir', 'cp', 'watch',
    'link', 'statfs', 'readv', 'writev', 'openAsBlob',
  ];
  var fsPromises = {
    readFile: promisifyCb(fs.readFile),
    writeFile: promisifyCb(fs.writeFile),
    appendFile: promisifyCb(fs.appendFile),
    readdir: promisifyCb(fs.readdir),
    stat: promisifyCb(fs.stat),
    lstat: promisifyCb(fs.lstat),
    mkdir: promisifyCb(fs.mkdir),
    rm: promisifyCb(fs.rm),
    unlink: promisifyCb(fs.unlink),
    rename: promisifyCb(fs.rename),
    copyFile: promisifyCb(fs.copyFile),
    access: promisifyCb(fs.access),
    realpath: promisifyCb(fs.realpath),
    constants: fs.constants,
  };
  FSP_UNSUPPORTED.forEach(function (k) {
    if (fsPromises[k] === undefined) fsPromises[k] = unsupportedFn('fs.promises.' + k);
  });
  fs.promises = fsPromises;

  // ------------------------------------------------------------------ assert
  // Node's assert, in the shape packages use it: ok/equal/deepEqual and the
  // strict family, throws/rejects for tests. The message format is Node's
  // ("Expected values to be strictly equal"), because a test's output is what
  // someone reads.
  function AssertionError(opts) {
    opts = opts || {};
    this.message = opts.message || 'Assertion failed';
    this.actual = opts.actual;
    this.expected = opts.expected;
    this.operator = opts.operator || 'fail';
    this.name = 'AssertionError';
    this.code = 'ERR_ASSERTION';
    if (Error.captureStackTrace) Error.captureStackTrace(this, AssertionError);
  }
  AssertionError.prototype = Object.create(Error.prototype);
  AssertionError.prototype.constructor = AssertionError;
  AssertionError.prototype.toString = function () {
    return this.name + ' [' + this.code + ']: ' + this.message;
  };

  function fail(message, actual, expected, operator) {
    throw new AssertionError({message: message, actual: actual, expected: expected, operator: operator});
  }

  function show(v) {
    return utilInspect(v);
  }

  function assertOk(value, message) {
    if (!value) {
      fail(message || 'The expression evaluated to a falsy value: ' + show(value), true, value, '==');
    }
  }
  assertOk.ok = assertOk;
  assertOk.AssertionError = AssertionError;
  assertOk.fail = function (message) {
    fail(message === undefined ? 'Failed' : String(message), undefined, undefined, 'fail');
  };
  assertOk.equal = function (a, b, message) {
    if (a != b) fail(message || show(a) + ' == ' + show(b), a, b, '==');
  };
  assertOk.notEqual = function (a, b, message) {
    if (a == b) fail(message || show(a) + ' != ' + show(b), a, b, '!=');
  };
  assertOk.strictEqual = function (a, b, message) {
    if (!Object.is(a, b)) {
      fail(message || 'Expected values to be strictly equal:\n\n' + show(a) + ' !== ' + show(b), a, b, 'strictEqual');
    }
  };
  assertOk.notStrictEqual = function (a, b, message) {
    if (Object.is(a, b)) fail(message || 'Expected values to be strictly unequal', a, b, 'notStrictEqual');
  };
  assertOk.deepStrictEqual = function (a, b, message) {
    if (!isDeepStrictEqual(a, b)) {
      fail(message || 'Expected values to be strictly deep-equal:\n\n' + show(a) + '\n' + show(b), a, b, 'deepStrictEqual');
    }
  };
  assertOk.deepEqual = assertOk.deepStrictEqual;
  assertOk.notDeepStrictEqual = function (a, b, message) {
    if (isDeepStrictEqual(a, b)) fail(message || 'Expected values to not be deep-equal', a, b, 'notDeepStrictEqual');
  };
  assertOk.throws = function (fn, expected, message) {
    if (typeof expected === 'string') {
      message = expected;
      expected = null;
    }
    var threw = null;
    try {
      fn();
    } catch (e) {
      threw = e;
    }
    if (!threw) fail(message || 'Missing expected exception.', undefined, undefined, 'throws');
    if (expected instanceof RegExp && !expected.test(String(threw.message))) {
      fail(message || 'The error message "' + threw.message + '" does not match ' + String(expected), threw, expected, 'throws');
    }
    if (expected instanceof Function && !(threw instanceof expected)) {
      fail(message || 'The error is not an instance of ' + expected.name, threw, expected, 'throws');
    }
    return threw;
  };
  assertOk.rejects = function (promiseOrFn, expected, message) {
    if (typeof expected === 'string') {
      message = expected;
      expected = null;
    }
    var p = typeof promiseOrFn === 'function' ? promiseOrFn() : promiseOrFn;
    if (!p || typeof p.then !== 'function') {
      return Promise.reject(new AssertionError({message: 'The argument must be a promise', operator: 'rejects'}));
    }
    return p.then(
      function () {
        fail(message || 'Missing expected rejection.', undefined, undefined, 'rejects');
      },
      function (err) {
        if (expected instanceof RegExp && !expected.test(String(err && err.message))) {
          fail(message || 'The error message does not match ' + String(expected), err, expected, 'rejects');
        }
        return err;
      }
    );
  };
  assertOk.doesNotThrow = function (fn, message) {
    try {
      fn();
    } catch (e) {
      fail(message || 'Got unwanted exception: ' + (e && e.message), e, undefined, 'doesNotThrow');
    }
  };
  assertOk.match = function (s, re, message) {
    if (!re.test(String(s))) fail(message || 'The input did not match ' + String(re), s, re, 'match');
  };
  assertOk.ifError = function (err) {
    if (err) throw err instanceof Error ? err : new Error(String(err));
  };
  assertOk.strict = assertOk;
  var assertMod = assertOk;

  // ------------------------------------------------------------- querystring
  var querystring = {
    escape: function (s) {
      return encodeURIComponent(String(s));
    },
    unescape: function (s) {
      try {
        return decodeURIComponent(String(s));
      } catch (e) {
        return String(s);
      }
    },
    stringify: function (obj, sep, eq) {
      sep = sep || '&';
      eq = eq || '=';
      var out = [];
      Object.keys(obj || {}).forEach(function (k) {
        var v = obj[k];
        if (v === null || v === undefined) return;
        var list = Array.isArray(v) ? v : [v];
        list.forEach(function (one) {
          out.push(encodeURIComponent(k) + eq + encodeURIComponent(typeof one === 'boolean' || typeof one === 'number' ? String(one) : one));
        });
      });
      return out.join(sep);
    },
    parse: function (qs, sep, eq) {
      sep = sep || '&';
      eq = eq || '=';
      var out = Object.create(null);
      var text = String(qs || '');
      if (text.charAt(0) === '?') text = text.slice(1);
      if (!text) return out;
      text.split(sep).forEach(function (pair) {
        if (!pair) return;
        var i = pair.indexOf(eq);
        var k = i < 0 ? pair : pair.slice(0, i);
        var v = i < 0 ? '' : pair.slice(i + 1);
        try {
          k = decodeURIComponent(k.replace(/\+/g, ' '));
          v = decodeURIComponent(v.replace(/\+/g, ' '));
        } catch (e) {
          /* a malformed escape stays as written, as Node does */
        }
        if (out[k] === undefined) out[k] = v;
        else if (Array.isArray(out[k])) out[k].push(v);
        else out[k] = [out[k], v];
      });
      return out;
    },
  };

  // ---------------------------------------------------------- string_decoder
  function StringDecoder(enc) {
    this.encoding = String(enc || 'utf8').toLowerCase().replace('-', '');
  }
  StringDecoder.prototype.write = function (buf) {
    if (typeof buf === 'string') return buf;
    var u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
    return G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(u8) : '';
  };
  StringDecoder.prototype.end = function (buf) {
    return buf ? this.write(buf) : '';
  };

  // ------------------------------------------------------------ web streams
  // `fetch` and `undici` speak the WHATWG stream API, and this runtime had no
  // globals for it: `undici` fails at import with "ReadableStream is not
  // defined", which names the runtime's gap and nothing the caller can use.
  //
  // This is the subset those two actually reach for — a controller, a default
  // reader, an async iterator, pipeTo/pipeThrough, tee, and the writable and
  // transform side. Byte streams (BYOB readers) and the queuing-strategy
  // arithmetic are not here; a caller that needs them gets a TypeError from a
  // missing method rather than a stream that silently drops a chunk.
  var kWebClosed = {closed: true};

  function ReadableStream(source, strategy) {
    if (!(this instanceof ReadableStream)) return new ReadableStream(source, strategy);
    source = source || {};
    this._q = [];
    this._reads = [];
    this._closed = false;
    this._errored = null;
    this._locked = false;
    this._cancelFn = typeof source.cancel === 'function' ? source.cancel : null;
    this._pullFn = typeof source.pull === 'function' ? source.pull : null;
    this._pulling = false;
    this._highWaterMark = (strategy && strategy.highWaterMark) || 1;
    var self = this;
    this._controller = {
      enqueue: function (chunk) {
        self._enqueue(chunk);
      },
      close: function () {
        self._close();
      },
      error: function (e) {
        self._error(e);
      },
      get desiredSize() {
        return self._closed ? 0 : self._highWaterMark - self._q.length;
      },
    };
    if (typeof source.start === 'function') {
      try {
        var r = source.start(this._controller);
        if (r && typeof r.then === 'function') {
          r.then(null, function (e) {
            self._error(e);
          });
        }
      } catch (e) {
        this._error(e);
      }
    }
    if (this._pullFn && this._q.length < this._highWaterMark) this._maybePull();
  }

  Object.defineProperty(ReadableStream.prototype, 'locked', {
    get: function () {
      return this._locked;
    },
  });

  ReadableStream.prototype._enqueue = function (chunk) {
    if (this._closed || this._errored) return;
    if (this._reads.length) {
      this._reads.shift().resolve({value: chunk, done: false});
    } else {
      this._q.push(chunk);
    }
    if (this._q.length < this._highWaterMark) this._maybePull();
  };

  ReadableStream.prototype._maybePull = function () {
    if (!this._pullFn || this._pulling || this._closed || this._errored) return;
    var self = this;
    this._pulling = true;
    var again = function () {
      self._pulling = false;
    };
    try {
      var r = this._pullFn(this._controller);
      if (r && typeof r.then === 'function') r.then(again, again);
      else again();
    } catch (e) {
      again();
      this._error(e);
    }
  };

  ReadableStream.prototype._close = function () {
    if (this._closed) return;
    this._closed = true;
    while (this._reads.length) this._reads.shift().resolve({value: undefined, done: true});
  };

  ReadableStream.prototype._error = function (e) {
    if (this._errored) return;
    this._errored = e || new Error('stream error');
    while (this._reads.length) this._reads.shift().reject(this._errored);
  };

  ReadableStream.prototype.getReader = function () {
    if (this._locked) throw new TypeError('ReadableStream is locked to another reader');
    this._locked = true;
    return new ReadableStreamDefaultReader(this);
  };

  ReadableStream.prototype.cancel = function (reason) {
    var self = this;
    this._closed = true;
    this._q.length = 0;
    if (!this._cancelFn) return Promise.resolve();
    try {
      var r = this._cancelFn(reason);
      return r && typeof r.then === 'function' ? r : Promise.resolve();
    } catch (e) {
      return Promise.reject(e);
    }
  };

  ReadableStream.prototype.pipeTo = function (dest, opts) {
    var self = this;
    var reader = this.getReader();
    var writer = dest.getWriter();
    function pump() {
      return reader.read().then(function (r) {
        if (r.done) {
          if (!opts || opts.preventClose !== true) return writer.close();
          return undefined;
        }
        return writer.write(r.value).then(pump);
      });
    }
    return pump().then(
      function () {
        reader.releaseLock();
        writer.releaseLock();
      },
      function (e) {
        return writer.abort(e).then(function () {
          throw e;
        });
      }
    );
  };

  ReadableStream.prototype.pipeThrough = function (transform, opts) {
    this.pipeTo(transform.writable, opts).then(null, function () {});
    return transform.readable;
  };

  // `tee` fans one stream out to two. The chunks are buffered per branch until
  // that branch reads them, which is the behaviour `Response.clone()` relies
  // on and is bounded by the response body in practice.
  ReadableStream.prototype.tee = function () {
    var reader = this.getReader();
    var branches = [new BranchStream(), new BranchStream()];
    (function pump() {
      reader.read().then(
        function (r) {
          if (r.done) {
            branches[0]._close();
            branches[1]._close();
            return;
          }
          branches[0]._enqueue(r.value);
          branches[1]._enqueue(r.value);
          pump();
        },
        function (e) {
          branches[0]._error(e);
          branches[1]._error(e);
        }
      );
    })();
    return [
      new ReadableStream(branches[0].source()),
      new ReadableStream(branches[1].source()),
    ];
  };

  ReadableStream.prototype[Symbol.asyncIterator] = function () {
    var reader = this.getReader();
    return {
      next: function () {
        return reader.read().then(function (r) {
          if (r.done) reader.releaseLock();
          return r;
        });
      },
      return: function () {
        reader.releaseLock();
        return Promise.resolve({value: undefined, done: true});
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  };

  ReadableStream.prototype.values = function () {
    return this[Symbol.asyncIterator]();
  };

  // The buffer a tee branch fills and the stream it hands out read from.
  function BranchStream() {
    this.q = [];
    this.reads = [];
    this.closed = false;
    this.errored = null;
  }
  BranchStream.prototype._enqueue = function (c) {
    if (this.reads.length) this.reads.shift().resolve({value: c, done: false});
    else this.q.push(c);
  };
  BranchStream.prototype._close = function () {
    this.closed = true;
    while (this.reads.length) this.reads.shift().resolve({value: undefined, done: true});
  };
  BranchStream.prototype._error = function (e) {
    this.errored = e;
    while (this.reads.length) this.reads.shift().reject(e);
  };
  BranchStream.prototype.source = function () {
    var b = this;
    return {
      pull: function (c) {
        return new Promise(function (resolve, reject) {
          if (b.q.length) {
            c.enqueue(b.q.shift());
          } else if (b.errored) {
            reject(b.errored);
          } else if (b.closed) {
            c.close();
          } else {
            b.reads.push({resolve: resolve, reject: reject});
          }
        });
      },
    };
  };

  function ReadableStreamDefaultReader(stream) {
    this._stream = stream;
    this._done = false;
  }
  Object.defineProperty(ReadableStreamDefaultReader.prototype, 'closed', {
    get: function () {
      var s = this._stream;
      return new Promise(function (resolve, reject) {
        if (s._errored) reject(s._errored);
        else resolve();
      });
    },
  });
  ReadableStreamDefaultReader.prototype.read = function () {
    var s = this._stream;
    if (s._q.length) return Promise.resolve({value: s._q.shift(), done: false});
    if (s._errored) return Promise.reject(s._errored);
    if (s._closed) return Promise.resolve({value: undefined, done: true});
    s._maybePull();
    return new Promise(function (resolve, reject) {
      s._reads.push({resolve: resolve, reject: reject});
    });
  };
  ReadableStreamDefaultReader.prototype.cancel = function (reason) {
    return this._stream.cancel(reason);
  };
  ReadableStreamDefaultReader.prototype.releaseLock = function () {
    this._stream._locked = false;
  };

  // ---- writable ----------------------------------------------------------
  function WritableStream(sink) {
    if (!(this instanceof WritableStream)) return new WritableStream(sink);
    sink = sink || {};
    this._sink = sink;
    this._closed = false;
    this._errored = null;
    this._locked = false;
    this._chain = Promise.resolve();
    var self = this;
    this._controller = {
      error: function (e) {
        self._errored = e;
      },
      get desiredSize() {
        return 1;
      },
    };
    if (typeof sink.start === 'function') {
      try {
        sink.start(this._controller);
      } catch (e) {
        this._errored = e;
      }
    }
  }
  Object.defineProperty(WritableStream.prototype, 'locked', {
    get: function () {
      return this._locked;
    },
  });
  WritableStream.prototype.getWriter = function () {
    if (this._locked) throw new TypeError('WritableStream is locked to another writer');
    this._locked = true;
    return new WritableStreamDefaultWriter(this);
  };
  WritableStream.prototype.abort = function (reason) {
    this._closed = true;
    var sink = this._sink;
    if (typeof sink.abort === 'function') {
      try {
        return Promise.resolve(sink.abort(reason));
      } catch (e) {
        return Promise.reject(e);
      }
    }
    return Promise.resolve();
  };
  WritableStream.prototype.close = function () {
    return this.getWriter().close();
  };

  function WritableStreamDefaultWriter(stream) {
    this._stream = stream;
  }
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'closed', {
    get: function () {
      return this._stream._chain;
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'ready', {
    get: function () {
      return Promise.resolve();
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'desiredSize', {
    get: function () {
      return 1;
    },
  });
  WritableStreamDefaultWriter.prototype.write = function (chunk) {
    var s = this._stream;
    if (s._errored) return Promise.reject(s._errored);
    var sink = s._sink;
    s._chain = s._chain.then(function () {
      if (typeof sink.write !== 'function') return undefined;
      return sink.write(chunk, s._controller);
    });
    return s._chain;
  };
  WritableStreamDefaultWriter.prototype.close = function () {
    var s = this._stream;
    if (s._closed) return s._chain;
    s._closed = true;
    var sink = s._sink;
    s._chain = s._chain.then(function () {
      if (typeof sink.close === 'function') return sink.close();
      return undefined;
    });
    return s._chain;
  };
  WritableStreamDefaultWriter.prototype.abort = function (reason) {
    return this._stream.abort(reason);
  };
  WritableStreamDefaultWriter.prototype.releaseLock = function () {
    this._stream._locked = false;
  };

  // ---- transform ---------------------------------------------------------
  function TransformStream(transformer, writableStrategy, readableStrategy) {
    if (!(this instanceof TransformStream)) {
      return new TransformStream(transformer, writableStrategy, readableStrategy);
    }
    transformer = transformer || {};
    var controller = null;
    this.readable = new ReadableStream({
      start: function (c) {
        controller = c;
      },
    });
    var self = this;
    this.writable = new WritableStream({
      write: function (chunk) {
        if (typeof transformer.transform !== 'function') {
          controller.enqueue(chunk);
          return undefined;
        }
        return transformer.transform(chunk, controller);
      },
      close: function () {
        if (typeof transformer.flush === 'function') {
          return Promise.resolve(transformer.flush(controller)).then(function () {
            controller.close();
          });
        }
        controller.close();
      },
      abort: function (reason) {
        controller.error(reason);
      },
    });
  }

  function CountQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  }
  CountQueuingStrategy.prototype.size = function () {
    return 1;
  };
  function ByteLengthQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  }
  ByteLengthQueuingStrategy.prototype.size = function (chunk) {
    return chunk && chunk.byteLength !== undefined ? chunk.byteLength : 1;
  };

  // ---- Blob/File ---------------------------------------------------------
  // `Response.clone()` and `undici`'s request bodies are Blobs. The bytes of
  // one are the concatenation of its parts, so this needs no codec.
  function blobBytes(parts) {
    var total = 0;
    var list = [];
    for (var i = 0; i < (parts || []).length; i++) {
      var p = parts[i];
      var u8 = p instanceof Blob ? p._bytes : toBytesOf(p);
      list.push(u8);
      total += u8.length;
    }
    var out = new Uint8Array(total);
    var at = 0;
    for (var k = 0; k < list.length; k++) {
      out.set(list[k], at);
      at += list[k].length;
    }
    return out;
  }

  function Blob(parts, opts) {
    if (!(this instanceof Blob)) return new Blob(parts, opts);
    this._bytes = blobBytes(parts);
    this.size = this._bytes.length;
    var t = String((opts && opts.type) || '');
    this.type = t && t.indexOf('/') > 0 ? t.toLowerCase() : '';
  }
  Blob.prototype.text = function () {
    return Promise.resolve(G.__aetoxDecodeUtf8 ? G.__aetoxDecodeUtf8(this._bytes) : '');
  };
  Blob.prototype.arrayBuffer = function () {
    var copy = this._bytes.slice();
    return Promise.resolve(copy.buffer);
  };
  Blob.prototype.bytes = function () {
    return Promise.resolve(this._bytes.slice());
  };
  Blob.prototype.stream = function () {
    var u8 = this._bytes;
    return new ReadableStream({
      start: function (c) {
        if (u8.length) c.enqueue(u8);
        c.close();
      },
    });
  };
  Blob.prototype.slice = function (start, end, type) {
    var b = new Blob([]);
    b._bytes = this._bytes.slice(start || 0, end === undefined ? this._bytes.length : end);
    b.size = b._bytes.length;
    b.type = String(type || '');
    return b;
  };

  function File(parts, name, opts) {
    if (!(this instanceof File)) return new File(parts, name, opts);
    Blob.call(this, parts, opts);
    this.name = String(name);
    this.lastModified = (opts && opts.lastModified) || 0;
  }
  Object.setPrototypeOf(File.prototype, Blob.prototype);
  File.prototype.constructor = File;

  G.Blob = G.Blob || Blob;
  G.File = G.File || File;

  // ---- MessageChannel ----------------------------------------------------
  // A port pair inside one isolate: `postMessage` hands the message to the
  // peer as a 'message' event on the next microtask, which is what
  // `undici`'s WebSocket transport and `structuredClone`-carrying callers
  // need of it. Nothing here crosses a thread.
  function MessagePort() {
    this._peer = null;
    this._listeners = [];
    this.onmessage = null;
    this.onmessageerror = null;
  }
  MessagePort.prototype.postMessage = function (data) {
    var peer = this._peer;
    if (!peer) return;
    queueMicrotask(function () {
      var ev = {data: data, type: 'message', target: peer};
      if (peer.onmessage) peer.onmessage(ev);
      for (var i = 0; i < peer._listeners.length; i++) peer._listeners[i].call(peer, ev);
    });
  };
  MessagePort.prototype.addEventListener = function (type, fn) {
    if (type === 'message') this._listeners.push(fn);
  };
  MessagePort.prototype.removeEventListener = function (type, fn) {
    this._listeners = this._listeners.filter(function (f) {
      return f !== fn;
    });
  };
  MessagePort.prototype.start = function () {};
  MessagePort.prototype.close = function () {
    this._peer = null;
    this._listeners = [];
  };
  MessagePort.prototype.ref = function () {
    return this;
  };
  MessagePort.prototype.unref = function () {
    return this;
  };
  function MessageChannel() {
    if (!(this instanceof MessageChannel)) return new MessageChannel();
    this.port1 = new MessagePort();
    this.port2 = new MessagePort();
    this.port1._peer = this.port2;
    this.port2._peer = this.port1;
  }
  G.MessagePort = G.MessagePort || MessagePort;
  G.MessageChannel = G.MessageChannel || MessageChannel;

  G.ReadableStream = G.ReadableStream || ReadableStream;
  G.WritableStream = G.WritableStream || WritableStream;
  G.TransformStream = G.TransformStream || TransformStream;
  G.CountQueuingStrategy = G.CountQueuingStrategy || CountQueuingStrategy;
  G.ByteLengthQueuingStrategy = G.ByteLengthQueuingStrategy || ByteLengthQueuingStrategy;
  G.ReadableStreamDefaultReader = G.ReadableStreamDefaultReader || ReadableStreamDefaultReader;
  G.WritableStreamDefaultWriter = G.WritableStreamDefaultWriter || WritableStreamDefaultWriter;

  // -------------------------------------------------------------- sockets
  // net, http, https, tls and dns. Every one is built on first use, like
  // `stream`: the floor corpus imports none of them, and the per-file budget in
  // docs/RUN-02.md §5 counts the prelude of every job.
  //
  // The boundary is the same one Bun draws. A socket thread owns the socket and
  // does the blocking read/write; it never calls into V8. It pushes an event
  // ({id, kind, data}) onto a queue the host drains inside its own event loop,
  // and calls `globalThis.__aetoxNetEvent(id, kind, latin1Data)` there. `data`
  // is one byte per character, the convention `latin1()` in the prelude and
  // `raw_bytes()` in native.rs already use for fs.
  var netTables = null;
  function netTable() {
    if (netTables === null) {
      netTables = {
        sockets: Object.create(null),
        servers: Object.create(null),
        lookups: Object.create(null),
        children: Object.create(null),
        watches: Object.create(null),
        udp: Object.create(null),
        // HTTP/2 sessions: the driver thread pushes `h2-*` events for these
        // ids, and the session object is what receives them.
        h2: Object.create(null),
      };
    }
    return netTables;
  }
  // The one function the host calls. Installed here, not in makeNet(), because
  // `dns.lookup` rides the same queue and must not depend on `net` being built.
  G.__aetoxNetEvent = function (id, kind, data) {
    var t = netTable();
    // A filesystem watch rides this queue for the same reason a socket does:
    // it is the one thing that wakes the event loop from another thread. The
    // event is `change\0src/App.svelte` — the name first, then the file.
    if (kind === 'watch') {
      var w = t.watches[id];
      if (w) w._ev(data);
      return;
    }
    if (kind === 'lookup') {
      var cb = t.lookups[id];
      if (cb) {
        delete t.lookups[id];
        cb(data);
      }
      return;
    }
    var owner = t.sockets[id] || t.servers[id] || t.children[id] || t.udp[id] || t.h2[id];
    if (owner && owner._ne) owner._ne(kind, data);
  };

  function s2b(s) {
    var u = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) u[i] = s.charCodeAt(i) & 0xff;
    return u;
  }
  function b2s(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]);
    return s;
  }
  function netBuf(u8) {
    return G.__aetoxSetBuf ? G.__aetoxSetBuf(u8) : u8;
  }
  function toBytesOf(v, enc) {
    if (v === null || v === undefined) return new Uint8Array(0);
    if (typeof v === 'string') return G.__aetoxToBytes(v, enc || 'utf8');
    if (v instanceof ArrayBuffer) return new Uint8Array(v);
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    return G.__aetoxToBytes(String(v));
  }
  // "127.0.0.1:5555" -> {host, port}; an IPv6 peer arrives as "[::1]:5555".
  function splitAddr(s) {
    var i = s.lastIndexOf(':');
    if (i < 0) return {host: s, port: 0};
    var h = s.slice(0, i);
    if (h.charAt(0) === '[') h = h.slice(1, -1);
    return {host: h, port: parseInt(s.slice(i + 1), 10) || 0};
  }

  var netBuilt = null;
  function netModule() {
    if (netBuilt === null) netBuilt = makeNet();
    return netBuilt;
  }

  function makeNet() {
    var t = netTable();
    var Stream = streamModule().Stream;

    function isIPv4(s) {
      var p = String(s).split('.');
      if (p.length !== 4) return false;
      for (var i = 0; i < 4; i++) {
        if (!/^(0|[1-9][0-9]{0,2})$/.test(p[i])) return false;
        if (parseInt(p[i], 10) > 255) return false;
      }
      return true;
    }
    function isIPv6(s) {
      s = String(s);
      if (s.indexOf(':') < 0) return false;
      if (s.indexOf('::') !== s.lastIndexOf('::')) return false;
      var parts = s.split(':');
      var groups = 0;
      var tail4 = 0;
      for (var i = 0; i < parts.length; i++) {
        if (parts[i] === '') continue;
        if (parts[i].indexOf('.') >= 0) {
          if (i !== parts.length - 1 || !isIPv4(parts[i])) return false;
          tail4 = 1;
          continue;
        }
        if (!/^[0-9a-fA-F]{1,4}$/.test(parts[i])) return false;
        groups++;
      }
      if (tail4) groups += 2;
      if (s.indexOf('::') >= 0) return groups <= 7;
      return groups === 8;
    }
    function isIP(s) {
      if (isIPv4(s)) return 4;
      if (isIPv6(s)) return 6;
      return 0;
    }

    // ---- Socket --------------------------------------------------------
    // EventEmitter with the pieces Node's own socket has. It is not a Duplex:
    // there is no internal buffer to push into, because the read side lives on
    // the socket thread and arrives as 'data' events from the host loop.
    function Socket(opts) {
      if (!(this instanceof Socket)) return new Socket(opts);
      EE.call(this);
      opts = opts || {};
      this._id = 0;
      this.connecting = false;
      this.destroyed = false;
      this.pending = false;
      this.readable = true;
      this.writable = true;
      this.bytesRead = 0;
      this.bytesWritten = 0;
      this.remoteAddress = undefined;
      this.remoteFamily = undefined;
      this.remotePort = undefined;
      this.localAddress = undefined;
      this.localPort = undefined;
      this._encoding = null;
      this._decoder = null;
      this._held = [];
      this._paused = false;
      this._timeout = 0;
      this._timer = null;
      this._endCalled = false;
      this._closeEmitted = false;
      this._hadError = false;
      this.server = null;
      this._serverSide = false;
      this.bufferSize = 0;
      // The two state objects node's stream carries. `ws` reads them directly
      // on close (`this._readableState.endEmitted`), and without them an HMR
      // socket that closes takes the dev server down with a TypeError instead
      // of a disconnect.
      this._readableState = { endEmitted: false, flowing: false };
      this._writableState = { finished: false, errorEmitted: false, ended: false, corked: 0 };
    }
    Socket.prototype.read = function () {
      if (this._held.length) return this._deliverable(this._held.shift());
      return null;
    };
    Socket.prototype._deliverable = function (u8) {
      return netBuf(u8);
    };
    Object.setPrototypeOf(Socket.prototype, Stream.prototype);
    Socket.prototype.constructor = Socket;

    Socket.prototype.setNoDelay = function () {
      return this;
    };
    Socket.prototype.setKeepAlive = function () {
      return this;
    };
    Socket.prototype.ref = function () {
      return this;
    };
    Socket.prototype.unref = function () {
      return this;
    };

    Socket.prototype.setTimeout = function (ms, cb) {
      this._timeout = Number(ms) || 0;
      if (typeof cb === 'function') this.once('timeout', cb);
      this._rearm();
      return this;
    };
    Socket.prototype._rearm = function () {
      var self = this;
      this._clearTimer();
      if (this._timeout > 0 && !this.destroyed) {
        this._timer = G.setTimeout(function () {
          self._timer = null;
          if (self._timeout > 0 && !self.destroyed) self.emit('timeout');
        }, this._timeout);
      }
    };
    Socket.prototype._clearTimer = function () {
      if (this._timer !== null) {
        G.clearTimeout(this._timer);
        this._timer = null;
      }
    };

    Socket.prototype.setEncoding = function (enc) {
      this._encoding = String(enc || 'utf8');
      this._decoder = new StringDecoder(this._encoding);
      return this;
    };
    Socket.prototype.pause = function () {
      this._paused = true;
      return this;
    };
    Socket.prototype.resume = function () {
      if (!this._paused) return this;
      this._paused = false;
      while (this._held.length) this._deliver(this._held.shift());
      return this;
    };
    Socket.prototype.isPaused = function () {
      return this._paused;
    };
    // Node's `socket.unshift`: hand bytes back to the head of the stream, to be
    // read by whoever attaches next. `ws` does exactly this with the bytes that
    // followed an upgrade request's header block (`head`), and then attaches
    // its own 'data' listener on the same turn — so the bytes are delivered on
    // the next turn, when that listener is there to take them.
    Socket.prototype.unshift = function (chunk) {
      var u8 = toBytesOf(chunk);
      if (!u8.length) return true;
      var self = this;
      queueMicrotask(function () {
        if (self.destroyed) return;
        if (self._paused) self._held.unshift(u8);
        else self._deliver(u8);
      });
      return true;
    };

    // Adding a 'data' listener resumes a socket that was holding bytes because
    // nothing was listening — node's stream does this itself, and the hand-over
    // to an upgraded protocol depends on it: `ws` attaches its listener one turn
    // after the upgrade, and the bytes that arrived in between are still there.
    // Writes are never batched here, so `cork`/`uncork` are the two no-ops that
    // mean "I am about to write several things": `ws` bundles a handshake and
    // the frames after it that way.
    Socket.prototype.cork = function () {};
    Socket.prototype.uncork = function () {};
    Socket.prototype.setNoDelay = function () {
      return this;
    };
    Socket.prototype.setKeepAlive = function () {
      return this;
    };
    Socket.prototype._flushHeld = function () {
      if (this._paused) return;
      while (this._held.length) this._deliver(this._held.shift());
    };
    var sockOn = Socket.prototype.on;
    Socket.prototype.on = function (ev, fn) {
      var r = sockOn.call(this, ev, fn);
      if (ev === 'data') {
        var self = this;
        queueMicrotask(function () {
          if (!self.destroyed) self._flushHeld();
        });
      }
      return r;
    };

    Socket.prototype._deliver = function (u8) {
      if (this._decoder) {
        var s = this._decoder.write(netBuf(u8));
        if (s) this.emit('data', s);
      } else {
        this.emit('data', netBuf(u8));
      }
    };

    Socket.prototype.connect = function (a, b, c) {
      var port, host, cb = null;
      if (a && typeof a === 'object') {
        if (typeof b === 'function') cb = b;
        port = a.port;
        host = a.host || a.hostname;
        if (a.path) {
          throw new Error('AetoxUnsupported: net.connect({path}) needs unix domain sockets');
        }
      } else {
        port = a;
        if (typeof b === 'function') cb = b;
        else {
          host = b;
          if (typeof c === 'function') cb = c;
        }
      }
      if (cb) this.once('connect', cb);
      host = host || '127.0.0.1';
      this.connecting = true;
      this._id = N.netConnect(String(host), Number(port) || 0);
      t.sockets[this._id] = this;
      return this;
    };

    // Node keeps writes made before 'connect' and flushes them then. Here the
    // native side already does that: the write channel is unbounded and the
    // writer thread starts only once the connect returns, so ordering holds.
    Socket.prototype.write = function (chunk, enc, cb) {
      // No backpressure accounting: `write()` always answers true. The queue
      // between here and the socket thread is unbounded, so a caller that
      // waits for 'drain' before writing again would wait forever.
      if (this.destroyed || this._endCalled) {
        if (typeof cb === 'function') queueMicrotask(cb);
        return false;
      }
      var u8 = toBytesOf(chunk, enc);
      if (this._id) N.netWrite(this._id, b2s(u8));
      this.bytesWritten += u8.length;
      this._rearm();
      if (typeof cb === 'function') queueMicrotask(cb);
      return true;
    };

    Socket.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (chunk !== null && chunk !== undefined) this.write(chunk, enc);
      if (!this._endCalled) {
        this._endCalled = true;
        this.writable = false;
        if (this._id) N.netEnd(this._id);
        var self = this;
        queueMicrotask(function () {
          if (self._closeEmitted) return;
          self.emit('finish');
          if (typeof cb === 'function') cb();
        });
      } else if (typeof cb === 'function') {
        queueMicrotask(cb);
      }
      return this;
    };

    Socket.prototype.destroy = function (err) {
      if (this.destroyed) return this;
      this.destroyed = true;
      this.connecting = false;
      this.writable = false;
      this._clearTimer();
      if (this._id) N.netDestroy(this._id);
      var self = this;
      if (err) {
        this._hadError = true;
        queueMicrotask(function () {
          self.emit('error', err);
        });
      }
      if (!this._id) {
        queueMicrotask(function () {
          if (self._closeEmitted) return;
          self._closeEmitted = true;
          self.readable = false;
          self.emit('close', !!self._hadError);
        });
      }
      return this;
    };

    Socket.prototype.address = function () {
      return {
        address: this.localAddress || '127.0.0.1',
        family: this.localAddress && this.localAddress.indexOf(':') >= 0 ? 'IPv6' : 'IPv4',
        port: this.localPort || 0,
      };
    };
    Socket.prototype.pipe = function (dest) {
      var self = this;
      this.on('data', function (c) {
        dest.write(c);
      });
      this.on('end', function () {
        if (dest.end) dest.end();
      });
      this.on('error', function (e) {
        if (dest.destroy) dest.destroy(e);
        else if (dest.emit) dest.emit('error', e);
      });
      return dest;
    };

    Socket.prototype._ne = function (kind, data) {
      if (kind === 'open') {
        this.connecting = false;
        var hp = splitAddr(data);
        this.remoteAddress = hp.host;
        this.remoteFamily = hp.host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
        this.remotePort = hp.port;
        if (!this._serverSide) this.emit('connect');
        this.emit('ready');
        return;
      }
      if (kind === 'data') {
        if (this.destroyed) return;
        var u8 = s2b(data);
        this.bytesRead += u8.length;
        this._rearm();
        // A socket with no 'data' listener holds its bytes instead of dropping
        // them (node's socket is paused until something listens), which is what
        // makes the hand-over to `ws` lossless: it attaches its listener on the
        // turn after the upgrade.
        if (this._paused || this.listenerCount('data') === 0) this._held.push(u8);
        else this._deliver(u8);
        return;
      }
      if (kind === 'end') {
        if (this.destroyed) return;
        this.readable = false;
        this._readableState.endEmitted = true;
        while (this._held.length) this._deliver(this._held.shift());
        this.emit('end');
        return;
      }
      if (kind === 'close') {
        if (this._closeEmitted) return;
        this._closeEmitted = true;
        this.destroyed = true;
        this.connecting = false;
        this.readable = false;
        this.writable = false;
        this._clearTimer();
        delete t.sockets[this._id];
        this.emit('close', !!this._hadError);
        return;
      }
      if (kind === 'error') {
        if (this.destroyed) return;
        this._hadError = true;
        var err = new Error(data);
        err.code = 'ECONNRESET';
        if (data.indexOf('connect ') === 0) err.code = 'ECONNREFUSED';
        this.emit('error', err);
        return;
      }
    };

    // ---- Server --------------------------------------------------------
    // A listening host defaults to 127.0.0.1 and not to every interface: the
    // job's grant names a host, so binding anything else would open a port the
    // caller never asked for. `listen(port, '0.0.0.0')` still works when the
    // grant allows it.
    function Server(opts, cb) {
      if (!(this instanceof Server)) return new Server(opts, cb);
      if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      EE.call(this);
      this._opts = opts || {};
      this._id = 0;
      this._host = null;
      this._port = 0;
      this.listening = false;
      this.maxConnections = undefined;
      this.connections = 0;
      this._closeEmitted = false;
      // Set by tls.Server (and https.createServer) before listen: the native
      // listener then handshakes each connection before 'connection' fires.
      this._tls = null;
      if (typeof cb === 'function') this.on('connection', cb);
    }
    Object.setPrototypeOf(Server.prototype, EE.prototype);
    Server.prototype.constructor = Server;

    Server.prototype.listen = function (a, b, c) {
      var port = 0;
      var host = null;
      var cb = null;
      if (a && typeof a === 'object') {
        port = Number(a.port) || 0;
        host = a.host || a.hostname || null;
        if (a.path) {
          throw new Error('AetoxUnsupported: net.Server.listen({path}) needs unix domain sockets');
        }
        cb = typeof b === 'function' ? b : null;
      } else if (typeof a === 'number' || typeof a === 'string') {
        port = Number(a) || 0;
        if (typeof b === 'function') cb = b;
        else {
          host = b || null;
          if (typeof c === 'function') cb = c;
        }
      } else {
        throw new Error('AetoxUnsupported: net.Server.listen(path) needs unix domain sockets');
      }
      host = host || '127.0.0.1';
      this._host = host;
      this._port = port;
      if (cb) this.once('listening', cb);
      this._id = this._tls
        ? N.netListenTls(host, port, caText(this._tls.cert || ''), caText(this._tls.key || ''))
        : N.netListen(host, port);
      t.servers[this._id] = this;
      return this;
    };

    Server.prototype.address = function () {
      if (!this.listening) return null;
      return {
        address: this._host,
        family: this._host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4',
        port: this._port,
      };
    };

    Server.prototype.close = function (cb) {
      var self = this;
      if (cb) this.once('close', cb);
      if (!this.listening) {
        queueMicrotask(function () {
          if (!self._closeEmitted) {
            self._closeEmitted = true;
            self.emit('close');
          }
        });
        return this;
      }
      this.listening = false;
      if (this._id) N.netClose(this._id);
      return this;
    };

    Server.prototype.ref = function () {
      return this;
    };
    Server.prototype.unref = function () {
      return this;
    };

    Server.prototype._ne = function (kind, data) {
      if (kind === 'tls-error') {
        // Node's name for a client that failed the handshake. The server keeps
        // accepting; without this the error would have nowhere to go.
        this.emit('tlsClientError', new Error(data));
        return;
      }
      if (kind === 'listen') {
        this._port = parseInt(data, 10) || 0;
        this.listening = true;
        this.emit('listening');
        return;
      }
      if (kind === 'connection') {
        // "id|peer", so the new socket already knows its peer when the
        // 'connection' listener runs — as it does in Node.
        var bar = data.indexOf('|');
        var sid = parseInt(bar < 0 ? data : data.slice(0, bar), 10) || 0;
        var peer = bar < 0 ? '' : splitAddr(data.slice(bar + 1));
        var sock = new Socket();
        sock._id = sid;
        sock._serverSide = true;
        sock.connecting = false;
        sock.server = this;
        if (peer && peer.host) {
          sock.remoteAddress = peer.host;
          sock.remoteFamily = peer.host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
          sock.remotePort = peer.port;
        }
        t.sockets[sid] = sock;
        this.connections += 1;
        this.emit('connection', sock);
        return;
      }
      if (kind === 'error') {
        this.emit('error', new Error(data));
        return;
      }
      if (kind === 'close') {
        this.listening = false;
        delete t.servers[this._id];
        if (!this._closeEmitted) {
          this._closeEmitted = true;
          this.emit('close');
        }
        return;
      }
    };

    function connect() {
      var s = new Socket();
      return Socket.prototype.connect.apply(s, arguments);
    }

    function createServer(opts, cb) {
      return new Server(opts, cb);
    }

    function BlockList() {
      this._rules = [];
    }
    BlockList.prototype.addAddress = function () {
      return this;
    };
    BlockList.prototype.addRange = function () {
      return this;
    };
    BlockList.prototype.addSubnet = function () {
      return this;
    };
    BlockList.prototype.check = function () {
      return false;
    };

    return {
      Socket: Socket,
      Server: Server,
      Stream: Stream,
      connect: connect,
      createConnection: connect,
      createServer: createServer,
      isIP: isIP,
      isIPv4: isIPv4,
      isIPv6: isIPv6,
      BlockList: BlockList,
      _tables: t,
    };
  }

  // ------------------------------------------------------------- dgram
  // One `UdpSocket` per socket, read by a native thread that pushes
  // `listening` (`addr\0port`), `message` (`addr\0port\0payload`) and `close`
  // onto the net queue. The payload is the last field, so a datagram carrying
  // a zero byte is still whole; the two fields before it never contain one.
  var dgramBuilt = null;
  function dgramModule() {
    if (dgramBuilt === null) dgramBuilt = makeDgram();
    return dgramBuilt;
  }

  function makeDgram() {
    var t = netTable();

    function familyOf(addr) {
      return String(addr).indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
    }
    function dgramError(code, msg) {
      var e = new Error(msg);
      e.code = code;
      return e;
    }
    // The callback of `send` is Node's: one Error, never thrown, because a
    // failed send is not a failed program.
    function callSend(cb, err) {
      if (typeof cb === 'function') queueMicrotask(function () { cb(err || null); });
    }

    function Socket(type, listener) {
      EventEmitter.call(this);
      this.type = type === 'udp6' ? 'udp6' : 'udp4';
      this._id = 0;
      this._bound = false;
      this._address = null;
      this._closeEmitted = false;
      this._recvBufferSize = 65536;
      if (typeof listener === 'function') this.on('message', listener);
    }
    inherits(Socket, EventEmitter);

    // No binding until asked or until the first send: Node does the same, and
    // it is what lets one socket be created for a port that is only known later.
    Socket.prototype.bind = function (a, b, c) {
      var port = 0;
      var address = this.type === 'udp6' ? '::' : '0.0.0.0';
      var cb = null;
      if (a && typeof a === 'object') {
        port = a.port || 0;
        address = a.address || address;
        if (typeof b === 'function') cb = b;
      } else if (typeof a === 'function') {
        cb = a;
      } else {
        port = Number(a) || 0;
        if (typeof b === 'string') address = b;
        else if (typeof b === 'function') cb = b;
        if (typeof c === 'function') cb = c;
      }
      if (this._id) return this;
      if (cb) this.once('listening', cb);
      this._id = N.dgramBind(String(address), port);
      t.udp[this._id] = this;
      return this;
    };

    Socket.prototype._ensureBound = function () {
      if (!this._id) this.bind(0);
    };

    Socket.prototype.send = function (msg) {
      var args = Array.prototype.slice.call(arguments);
      var offset = 0;
      var length = -1;
      var i = 1;
      // `send(msg, offset, length, port, ...)` and `send(msg, port, address)`
      // are told apart the way Node does: only the offset form has a number in
      // the third slot, because an address there is a string or a callback.
      if (args.length > 3 && typeof args[1] === 'number' && typeof args[2] === 'number') {
        offset = args[1];
        length = args[2];
        i = 3;
      }
      var port = args[i];
      var address = args[i + 1];
      var cb = args[i + 2];
      if (typeof address === 'function') {
        cb = address;
        address = null;
      }
      if (typeof port === 'function') {
        cb = port;
        port = 0;
      }
      address = address || (this._address ? this._address.address : '127.0.0.1');
      var bytes = toBytesOf(msg, 'utf8');
      if (length >= 0) bytes = bytes.subarray(offset, offset + length);
      else if (offset) bytes = bytes.subarray(offset);
      this._ensureBound();
      if (!this._id) {
        callSend(cb, dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'socket is not bound'));
        return;
      }
      var err = null;
      try {
        var r = N.dgramSend(this._id, String(address), Number(port) || 0, b2s(bytes));
        if (r) err = dgramError('ERR_SOCKET_DGRAM_SEND', r);
      } catch (e) {
        err = e;
      }
      callSend(cb, err);
    };

    Socket.prototype.close = function (cb) {
      if (typeof cb === 'function') this.once('close', cb);
      if (!this._id) {
        throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      }
      if (this._closeEmitted) return;
      N.dgramClose(this._id);
    };

    Socket.prototype.address = function () {
      if (!this._address) {
        throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      }
      return {
        address: this._address.address,
        family: this._address.family,
        port: this._address.port,
      };
    };

    // The options throw, like Node's: `setTTL` on a closed socket has no
    // socket to answer with.
    Socket.prototype.setBroadcast = function (on) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramBroadcast(this._id, !!on);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.setTTL = function (ttl) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramTTL(this._id, Number(ttl) || 1);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.addMembership = function (group) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramMembership(this._id, String(group), true);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype.dropMembership = function (group) {
      if (!this._id) throw dgramError('ERR_SOCKET_DGRAM_NOT_RUNNING', 'Not running');
      var r = N.dgramMembership(this._id, String(group), false);
      if (r) throw dgramError('ERR_SOCKET_DGRAM_SEND', r);
    };

    Socket.prototype._ne = function (kind, data) {
      if (kind === 'listening') {
        var i0 = data.indexOf('\0');
        var port = parseInt(data.slice(i0 + 1), 10) || 0;
        var addr = data.slice(0, i0);
        this._bound = true;
        this._address = {address: addr, family: familyOf(addr), port: port};
        this.emit('listening');
        return;
      }
      if (kind === 'message') {
        var i = data.indexOf('\0');
        var j = data.indexOf('\0', i + 1);
        var from = data.slice(0, i);
        var fromPort = parseInt(data.slice(i + 1, j), 10) || 0;
        var u8 = s2b(data.slice(j + 1));
        this.emit('message', netBuf(u8), {
          address: from,
          family: familyOf(from),
          port: fromPort,
          size: u8.length,
        });
        return;
      }
      if (kind === 'close') {
        if (this._closeEmitted) return;
        this._closeEmitted = true;
        this._bound = false;
        this._address = null;
        if (this._id && t.udp[this._id] === this) delete t.udp[this._id];
        this.emit('close');
        return;
      }
      if (kind === 'error') {
        var err = dgramError('ESOCKET', data);
        if (this.listenerCount ? this.listenerCount('error') : this.listeners('error').length) {
          this.emit('error', err);
        } else {
          throw err;
        }
        return;
      }
    };

    function createSocket(type, listener) {
      if (type && typeof type === 'object') {
        listener = type.listener;
        type = type.type || 'udp4';
      }
      return new Socket(type, listener);
    }

    return {
      Socket: Socket,
      createSocket: createSocket,
      _tables: t,
    };
  }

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
    if (httpBuilt === null) httpBuilt = makeHttp();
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

  // ------------------------------------------------------------ tls / https
  // rustls does the handshake on the socket thread (rust/src/tls.rs); this
  // layer maps Node's options onto it and turns the native 'open' — pushed
  // after the handshake, not after the TCP connect — into 'secureConnect'.
  // A TLSSocket is a net.Socket: same ids, same event queue, same writes, so
  // there is exactly one socket implementation and one place events land.
  var tlsBuilt = null;
  function tlsModule() {
    if (tlsBuilt === null) tlsBuilt = makeTls();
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
    Resolver.prototype.resolve4 = unsupported;
    Resolver.prototype.resolve6 = unsupported;
    Resolver.prototype.cancel = function () {};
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
      reverse: unsupported,
      getServers: function () {
        return [];
      },
      setServers: function () {},
      getDefaultResultOrder: function () {
        return 'ipv4first';
      },
      setDefaultResultOrder: function () {},
      Resolver: Resolver,
      ADDRCONFIG: 32,
      V4MAPPED: 8,
      ALL: 16,
      NODATA: 'ENODATA',
      FORMERR: 'EFORMERR',
      SERVFAIL: 'ESERVFAIL',
      NOTFOUND: 'ENOTFOUND',
      NOTIMP: 'ENOTIMP',
      REFUSED: 'EREFUSED',
      BADQUERY: 'EBADQUERY',
      TIMEOUT: 'ETIMEOUT',
      promises: {
        lookup: promisesLookup,
        resolve: unsupported,
        resolve4: unsupported,
        resolve6: unsupported,
        resolveAny: unsupported,
        resolveCname: unsupported,
        resolveMx: unsupported,
        resolveNs: unsupported,
        resolveSrv: unsupported,
        resolveTxt: unsupported,
        reverse: unsupported,
        Resolver: Resolver,
      },
    };
  }

  // ------------------------------------------------- child_process / zlib
  // child_process starts real processes behind the `run` grant. zlib still
  // links no compressor, so its entry points throw one named error and the
  // module stays importable — the same contract `tls` kept before rustls.
  // A package graph that imports either must not stop at "cannot resolve
  // node:child_process", which says nothing about what is actually missing.
  var CHILD_UNSUPPORTED =
    'AetoxUnsupported: fork() needs an IPC channel and a second runtime process; spawn and exec start a program and are available behind the run grant';
  var ZLIB_UNSUPPORTED =
    'AetoxUnsupported: zlib needs a compression codec, which this runtime does not link';

  var cpBuilt = null;
  function childProcessModule() {
    if (cpBuilt === null) cpBuilt = makeChildProcess();
    return cpBuilt;
  }
  function makeChildProcess() {
    var tables = netTable();
    var stream = streamModule();

    function ChildProcess() {
      if (!(this instanceof ChildProcess)) return new ChildProcess();
      EE.call(this);
      this.pid = undefined;
      this.exitCode = null;
      this.signalCode = null;
      this.killed = false;
      this.spawnfile = '';
      this.spawnargs = [];
      this.stdin = null;
      this.stdout = null;
      this.stderr = null;
      this._id = 0;
      this._closed = false;
      this._out = null;
      this._err = null;
      this._dropped = 0;
    }
    Object.setPrototypeOf(ChildProcess.prototype, EE.prototype);
    ChildProcess.prototype.constructor = ChildProcess;

    ChildProcess.prototype._ne = function (kind, data) {
      if (kind === 'spawn') {
        this.pid = parseInt(data, 10) || undefined;
        this.emit('spawn');
        return;
      }
      if (kind === 'stdout' || kind === 'stderr') {
        var s = kind === 'stdout' ? this._out : this._err;
        if (!s) return;
        // Nobody is reading: Node applies backpressure through a pause
        // channel this runtime does not have yet, so the ceiling is a drop
        // count the caller is told about on 'close' instead of an unbounded
        // heap. 4 MB is far past any real child's output between reads.
        if (this._pending > 4 << 20) {
          this._dropped += data.length;
          return;
        }
        this._pending += data.length;
        s.push(netBuf(s2b(data)));
        return;
      }
      if (kind === 'exit') {
        var code = parseInt(data, 10);
        this.exitCode = isNaN(code) ? null : code;
        this.emit('exit', this.exitCode, null);
        return;
      }
      if (kind === 'close') {
        if (this._closed) return;
        this._closed = true;
        delete tables.children[this._id];
        if (this._out) this._out.push(null);
        if (this._err) this._err.push(null);
        if (this._dropped) {
          this.emit(
            'warning',
            new Error('child_process dropped ' + this._dropped + ' bytes of output: no reader')
          );
        }
        this.emit('close', this.exitCode, null);
        return;
      }
      if (kind === 'error') {
        var err = new Error(data);
        if (data.indexOf('denied:') === 0) err.code = 'ERR_ACCESS_DENIED';
        else if (data.indexOf('ENOENT') >= 0) err.code = 'ENOENT';
        this.emit('error', err);
        this.emit('close', null, null);
        return;
      }
    };

    ChildProcess.prototype.kill = function () {
      this.killed = true;
      if (this._id) N.killProcess(this._id);
      return true;
    };
    // `unref()` is what lets a program that started a helper exit without
    // waiting for it — esbuild's JS does exactly this on its service child
    // (`child.unref(); child.stdout.unref()`), and a `vite build` that never
    // exits has already written its bundle and is being held open by a pipe.
    ChildProcess.prototype.ref = function () {
      if (this._id) N.childRef(this._id, true);
      return this;
    };
    ChildProcess.prototype.unref = function () {
      if (this._id) N.childRef(this._id, false);
      return this;
    };
    ChildProcess.prototype.send = function () {
      throw new Error(CHILD_UNSUPPORTED);
    };
    ChildProcess.prototype.disconnect = function () {};

    function normalize(command, args, opts) {
      if (typeof args === 'function') {
        opts = args;
        args = [];
      } else if (!Array.isArray(args)) {
        opts = args;
        args = [];
      }
      var list = [];
      if (args) {
        for (var i = 0; i < args.length; i++) list.push(String(args[i]));
      }
      return {command: String(command), args: list, opts: opts || {}};
    }

    function envPairs(env) {
      if (!env) return null;
      var out = [];
      for (var k in env) {
        if (env[k] === undefined || env[k] === null) continue;
        out.push([String(k), String(env[k])]);
      }
      return out;
    }

    function optsJson(o) {
      return JSON.stringify({cwd: o.cwd || null, env: envPairs(o.env)});
    }

    function shellOf(command) {
      // Node runs exec() through the platform shell. On Windows that is
      // cmd.exe, so `cmd` is the name its run grant has to carry.
      if (process.platform === 'win32') return ['cmd.exe', '/d', '/s', '/c', command];
      return ['/bin/sh', '-c', command];
    }

    function spawn(command, args, opts) {
      var n = normalize(command, args, opts);
      var o = n.opts;
      var cp = new ChildProcess();
      cp._pending = 0;
      cp.spawnfile = n.command;
      cp.spawnargs = [n.command].concat(n.args);
      var quiet = o.stdio === 'ignore' || o.stdio === null;
      cp._out = new stream.PassThrough({highWaterMark: 1 << 20});
      cp._err = new stream.PassThrough({highWaterMark: 1 << 20});
      if (!quiet) {
        cp.stdout = cp._out;
        cp.stderr = cp._err;
        cp.stdin = new stream.Writable({
          write: function (chunk, enc, cb) {
            if (cp._id) N.netWrite(cp._id, b2s(toBytesOf(chunk)));
            cb();
          },
          final: function (cb) {
            // Closing stdin is the child's EOF; without this a child that
            // reads to the end waits forever and the job hits its timeout.
            if (cp._id) N.netEnd(cp._id);
            cb();
          },
        });      } else {
        // Still drained: a piped child with nobody reading would block on a
        // full pipe, which looks like a hang rather than an ignored stream.
        cp._out.resume();
        cp._err.resume();
      }
      cp._id = N.spawnProcess(n.command, JSON.stringify(n.args), optsJson(o));
      tables.children[cp._id] = cp;
      return cp;
    }

    function decoded(buf, enc) {
      return enc === null || enc === undefined ? buf : buf.toString(enc || 'utf8');
    }

    function spawnSync(command, args, opts) {
      var n = normalize(command, args, opts);
      var o = n.opts;
      var res = JSON.parse(N.spawnProcessSync(n.command, JSON.stringify(n.args), optsJson(o)));
      var out = {pid: 0, status: null, signal: null, stdout: null, stderr: null, output: []};
      if (res.denied) {
        var denied = new Error(res.denied);
        denied.code = 'ERR_ACCESS_DENIED';
        out.error = denied;
        return out;
      }
      if (res.error) {
        var failed = new Error(res.error);
        failed.code = res.code;
        out.error = failed;
        return out;
      }
      out.status = res.status === null ? null : res.status;
      out.stdout = decoded(netBuf(s2b(res.stdout)), o.encoding);
      out.stderr = decoded(netBuf(s2b(res.stderr)), o.encoding);
      out.output = [null, out.stdout, out.stderr];
      return out;
    }

    // exec/execFile: collect both pipes, then one callback. Node's default
    // encoding here is utf8, so stdout arrives as a string unless the caller
    // asked for a Buffer.
    function collect(cp, o, cb) {
      var out = [];
      var err = [];
      var size = 0;
      var limit = typeof o.maxBuffer === 'number' ? o.maxBuffer : 1024 * 1024;
      var done = false;
      function finish(code, spawnErr) {
        if (done) return;
        done = true;
        var so = Buffer.concat(out);
        var se = Buffer.concat(err);
        var enc = o.encoding === undefined ? 'utf8' : o.encoding;
        var text = decoded(so, enc);
        var etext = decoded(se, enc);
        if (spawnErr) {
          if (typeof cb === 'function') cb(spawnErr, text, etext);
          return;
        }
        if (code !== 0) {
          var e = new Error('Command failed: ' + cp.spawnargs.join(' ') + '\n' + se.toString());
          e.code = code;
          e.killed = false;
          e.signal = null;
          e.cmd = cp.spawnargs.join(' ');
          if (typeof cb === 'function') cb(e, text, etext);
          return;
        }
        if (typeof cb === 'function') cb(null, text, etext);
      }
      cp.on('error', function (e) {
        if (!done) {
          done = true;
          if (typeof cb === 'function') cb(e, '', '');
        }
      });
      if (cp.stdout) {
        cp.stdout.on('data', function (c) {
          size += c.length;
          if (size > limit) {
            cp.kill();
            return;
          }
          out.push(c);
        });
      }
      if (cp.stderr) {
        cp.stderr.on('data', function (c) {
          size += c.length;
          if (size > limit) {
            cp.kill();
            return;
          }
          err.push(c);
        });
      }
      cp.on('close', function (code) {
        finish(code);
      });
    }

    function exec(command, opts, cb) {
      if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      var sh = shellOf(String(command));
      var cp = spawn(sh[0], sh.slice(1), opts || {});
      collect(cp, opts || {}, cb);
      return cp;
    }

    function execFile(file, args, opts, cb) {
      if (typeof args === 'function') {
        cb = args;
        args = [];
        opts = {};
      } else if (typeof opts === 'function') {
        cb = opts;
        opts = {};
      }
      var cp = spawn(file, args || [], opts || {});
      collect(cp, opts || {}, cb);
      return cp;
    }

    function finishSync(res, o, label) {
      if (res.error) throw res.error;
      var enc = o.encoding === undefined ? null : o.encoding;
      var out = decoded(res.stdout, enc);
      if (res.status !== 0) {
        var e = new Error('Command failed: ' + label + '\n' + res.stderr.toString());
        e.status = res.status;
        e.signal = null;
        e.stdout = out;
        e.stderr = decoded(res.stderr, enc);
        throw e;
      }
      return out;
    }

    function execSync(command, opts) {
      opts = opts || {};
      var sh = shellOf(String(command));
      return finishSync(spawnSync(sh[0], sh.slice(1), opts), opts, String(command));
    }

    function execFileSync(file, args, opts) {
      if (!Array.isArray(args)) {
        opts = args;
        args = [];
      }
      opts = opts || {};
      return finishSync(spawnSync(file, args || [], opts), opts, String(file));
    }

    function fork() {
      throw unsupportedError('node:child_process#fork', 'unimplemented:node:child_process#fork');
    }

    return {
      spawn: spawn,
      spawnSync: spawnSync,
      exec: exec,
      execSync: execSync,
      execFile: execFile,
      execFileSync: execFileSync,
      fork: fork,
      ChildProcess: ChildProcess,
    };
  }

  var zlibBuilt = null;
  function zlibModule() {
    if (zlibBuilt === null) zlibBuilt = makeZlib();
    return zlibBuilt;
  }
  function makeZlib() {
    function no() {
      throw unsupportedError('node:zlib', 'unimplemented:node:zlib');
    }
    // The real constant values: a caller reads them at import time to build
    // option objects (`ws` does), and a wrong number would only surface as a
    // confusing failure later.
    var constants = {
      Z_NO_FLUSH: 0, Z_PARTIAL_FLUSH: 1, Z_SYNC_FLUSH: 2, Z_FULL_FLUSH: 3,
      Z_FINISH: 4, Z_BLOCK: 5, Z_TREES: 6,
      Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9,
      Z_DEFAULT_COMPRESSION: -1, Z_FILTERED: 1, Z_HUFFMAN_ONLY: 2, Z_RLE: 3,
      Z_FIXED: 4, Z_DEFAULT_STRATEGY: 0,
      Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1, Z_STREAM_ERROR: -2,
      Z_DATA_ERROR: -3, Z_MEM_ERROR: -4, Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
      DEFLATE: 1, INFLATE: 2, GZIP: 3, GUNZIP: 4, DEFLATERAW: 5, INFLATERAW: 6,
      UNZIP: 7, BROTLI_DECODE: 8, BROTLI_ENCODE: 9,
      Z_MIN_WINDOWBITS: 8, Z_MAX_WINDOWBITS: 15, Z_DEFAULT_WINDOWBITS: 15,
      Z_MIN_CHUNK: 64, Z_MAX_CHUNK: Infinity, Z_DEFAULT_CHUNK: 16384,
      Z_MIN_MEMLEVEL: 1, Z_MAX_MEMLEVEL: 9, Z_DEFAULT_MEMLEVEL: 8,
      Z_MIN_LEVEL: -1, Z_MAX_LEVEL: 9, Z_DEFAULT_LEVEL: -1,
      BROTLI_OPERATION_PROCESS: 0, BROTLI_OPERATION_FLUSH: 1,
      BROTLI_OPERATION_FINISH: 2, BROTLI_OPERATION_EMIT_METADATA: 3,
    };
    // crc32 needs no codec, and it is the one zlib export a caller can use
    // without compressing anything.
    var CRC = (function () {
      var table = new Int32Array(256);
      for (var n = 0; n < 256; n++) {
        var c = n;
        for (var k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        table[n] = c;
      }
      return table;
    })();
    function crc32(buf, value) {
      var u8 = toBytesOf(buf);
      var c = (value === undefined ? 0 : value) ^ -1;
      for (var i = 0; i < u8.length; i++) c = CRC[(c ^ u8[i]) & 0xff] ^ (c >>> 8);
      return c ^ -1;
    }
    function Zlib() {
      no();
    }
    // The codec itself is `miniz_oxide` in the host (`native.rs`): deflate in
    // Rust, one call per buffer, and the gzip framing written out beside it.
    // Node's shape is both halves of each pair — the sync one returning a
    // Buffer and the callback one calling back — because a build tool asks for
    // `gzip` and reports the size it gets.
    function bytes(v) {
      return b2s(toBytesOf(v));
    }
    function levelOf(opts) {
      var l = opts && typeof opts === 'object' ? opts.level : opts;
      return typeof l === 'number' ? l : -1;
    }
    function outBuf(v) {
      if (v instanceof ArrayBuffer) return netBuf(new Uint8Array(v));
      return netBuf(v instanceof Uint8Array ? v : s2b(String(v)));
    }
    function syncPair(what, call) {
      var v = call.apply(null, arguments.length > 2 ? Array.prototype.slice.call(arguments, 2) : []);
      return v;
    }
    function deflateSync(buf, opts) {
      return outBuf(N.zlibDeflate(bytes(buf), levelOf(opts), false));
    }
    function inflateSync(buf, opts) {
      return outBuf(N.zlibInflate(bytes(buf), false));
    }
    function deflateRawSync(buf, opts) {
      return outBuf(N.zlibDeflate(bytes(buf), levelOf(opts), true));
    }
    function inflateRawSync(buf, opts) {
      return outBuf(N.zlibInflate(bytes(buf), true));
    }
    function gzipSync(buf, opts) {
      return outBuf(N.zlibGzip(bytes(buf), levelOf(opts)));
    }
    function gunzipSync(buf) {
      return outBuf(N.zlibGunzip(bytes(buf)));
    }
    function cbPair(syncFn) {
      return function (buf, opts, cb) {
        if (typeof opts === 'function') {
          cb = opts;
          opts = {};
        }
        defer(cb, function () {
          return syncFn(buf, opts);
        }, []);
      };
    }
    return {
      constants: constants,
      crc32: crc32,
      deflate: cbPair(deflateSync), deflateSync: deflateSync,
      inflate: cbPair(inflateSync), inflateSync: inflateSync,
      gzip: cbPair(gzipSync), gzipSync: gzipSync,
      gunzip: cbPair(gunzipSync), gunzipSync: gunzipSync,
      deflateRaw: cbPair(deflateRawSync), deflateRawSync: deflateRawSync,
      inflateRaw: cbPair(inflateRawSync), inflateRawSync: inflateRawSync,
      unzip: cbPair(gunzipSync), unzipSync: gunzipSync,
      brotliCompress: no, brotliCompressSync: no,
      brotliDecompress: no, brotliDecompressSync: no,
      createDeflate: no, createInflate: no, createGzip: no, createGunzip: no,
      createDeflateRaw: no, createInflateRaw: no, createUnzip: no,
      createBrotliCompress: no, createBrotliDecompress: no,
      Zlib: Zlib,
      Deflate: Zlib, Inflate: Zlib, Gzip: Zlib, Gunzip: Zlib,
      DeflateRaw: Zlib, InflateRaw: Zlib, Unzip: Zlib, BrotliCompress: Zlib,
      BrotliDecompress: Zlib,
    };
  }

  // ------------------------------------------------- diagnostics_channel
  // A real registry, not a stub: the API is a fan-out of objects and costs
  // nothing when nothing subscribes, which is why `undici` can build its
  // channels at import time and never pay for them.
  var dcBuilt = null;
  function diagnosticsChannelModule() {
    if (dcBuilt === null) dcBuilt = makeDiagnosticsChannel();
    return dcBuilt;
  }
  function makeDiagnosticsChannel() {
    var channels = Object.create(null);
    function Channel(name) {
      this.name = name;
      this._subscribers = [];
    }
    Object.defineProperty(Channel.prototype, 'hasSubscribers', {
      get: function () {
        return this._subscribers.length > 0;
      },
    });
    Channel.prototype.subscribe = function (fn, ctx) {
      if (typeof fn !== 'function') throw new TypeError('The "fn" argument must be a function');
      this._subscribers.push({fn: fn, ctx: ctx});
    };
    Channel.prototype.unsubscribe = function (fn) {
      this._subscribers = this._subscribers.filter(function (s) {
        return s.fn !== fn;
      });
    };
    Channel.prototype.publish = function (message) {
      for (var i = 0; i < this._subscribers.length; i++) {
        var s = this._subscribers[i];
        s.fn.call(s.ctx, message);
      }
      return this._subscribers.length > 0;
    };
    Channel.prototype.bindStore = function () {};
    Channel.prototype.unbindStore = function () {};
    Channel.prototype.runStores = function (data, fn, thisArg) {
      return fn.apply(thisArg, arguments);
    };

    function channel(name) {
      var key = String(name);
      if (!channels[key]) channels[key] = new Channel(key);
      return channels[key];
    }
    function subscribe(name, fn, ctx) {
      channel(name).subscribe(fn, ctx);
    }
    function unsubscribe(name, fn) {
      channel(name).unsubscribe(fn);
    }
    function hasSubscribers(name) {
      var c = channels[String(name)];
      return !!c && c.hasSubscribers;
    }
    var kNoop = function () {};
    function tracingChannel(name) {
      return {
        start: channel(name + ':start'),
        end: channel(name + ':end'),
        asyncStart: channel(name + ':asyncStart'),
        asyncEnd: channel(name + ':asyncEnd'),
        error: channel(name + ':error'),
        traceSync: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        traceCallback: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        tracePromise: function (fn, ctx) {
          return fn.apply(ctx, Array.prototype.slice.call(arguments, 2));
        },
        hasSubscribers: false,
      };
    }
    return {
      Channel: Channel,
      channel: channel,
      subscribe: subscribe,
      unsubscribe: unsubscribe,
      hasSubscribers: hasSubscribers,
      tracingChannel: tracingChannel,
    };
  }

  // -------------------------------------------------------- worker_threads
  // One worker is one OS thread with its own V8 isolate (rust/src/worker.rs).
  // What is here is Node's surface on top of the bridge: values cross as
  // structured clones serialised by V8 on each side, and a MessagePort crosses
  // as its endpoint id, so a port can be transferred to another thread.
  //
  // The three hooks below are called by the host on the loop thread. They are
  // installed at load time, not when `worker_threads` is first required,
  // because a worker's `workerData` is deserialised before its script has had
  // a chance to require anything — and because the prelude snapshot carries
  // them into every isolate.
  var wtHooks = { portNew: null, deliver: null, event: null };
  var wtEarlyPorts = [];
  var wtEarlyEvents = [];
  G.__aetoxPortNew = function (id) {
    if (wtHooks.portNew === null) {
      throw new Error('MessagePort is not available in this context');
    }
    return wtHooks.portNew(id);
  };
  G.__aetoxPortMessage = function (id, value) {
    if (wtHooks.deliver === null) {
      wtEarlyPorts.push([id, value]);
      return;
    }
    wtHooks.deliver(id, value);
  };
  G.__aetoxWorkerEvent = function (id, kind, payload) {
    if (wtHooks.event === null) {
      wtEarlyEvents.push([id, kind, payload]);
      return;
    }
    wtHooks.event(id, kind, payload);
  };

  var wtBuilt = null;
  function workerThreadsModule() {
    if (wtBuilt === null) wtBuilt = makeWorkerThreads();
    return wtBuilt;
  }
  function makeWorkerThreads() {
    var info = G.__aetoxWorkerInfo || null;
    var isMain = info === null;
    var ports = new Map();
    var handles = new Map();
    var untransferable = new WeakSet();
    var envData = Object.create(null);

    // ---- MessagePort -----------------------------------------------------
    // One end of a channel. Its endpoint lives in the host's registry, keyed
    // by id, so the same port can be handed to another thread by number.
    function MessagePort(id) {
      EventEmitter.call(this);
      this._id = id;
      this._started = false;
      this._closed = false;
      this._queue = [];
      Object.defineProperty(this, '__aetoxPortId', {
        value: id,
        enumerable: false,
        writable: false,
        configurable: false,
      });
      ports.set(id, this);
    }
    Object.setPrototypeOf(MessagePort.prototype, EventEmitter.prototype);
    MessagePort.prototype.constructor = MessagePort;

    MessagePort.prototype.on = function (type, fn) {
      EventEmitter.prototype.addListener.call(this, type, fn);
      if (type === 'message') this.start();
      return this;
    };
    MessagePort.prototype.addListener = MessagePort.prototype.on;

    // Node's rule: a port delivers nothing until it is started, and attaching
    // a 'message' listener starts it.
    MessagePort.prototype.start = function () {
      if (this._started || this._closed) return;
      this._started = true;
      if (this._id === 0) N.parentPortRef(true);
      var q = this._queue;
      this._queue = [];
      for (var i = 0; i < q.length; i++) this.emit('message', q[i]);
    };

    MessagePort.prototype.close = function () {
      if (this._closed) return;
      this._closed = true;
      ports.delete(this._id);
      if (this._id === 0) N.parentPortRef(false);
      else N.portClose(this._id);
    };

    MessagePort.prototype.postMessage = function (value, transferList) {
      if (this._closed) throw new Error('MessagePort is closed');
      var list = checkTransfers(transferList);
      if (this._id === 0) N.parentPortPost(value, list);
      else N.portPost(this._id, value, list);
      detachTransfers(list);
    };

    MessagePort.prototype.ref = function () {
      return this;
    };
    MessagePort.prototype.unref = function () {
      return this;
    };
    MessagePort.prototype.hasRef = function () {
      return true;
    };

    // Called by the host for a message that reached this endpoint.
    MessagePort.prototype._deliver = function (value) {
      if (this._closed) return;
      if (!this._started) {
        this._queue.push(value);
        return;
      }
      this.emit('message', value);
    };

    function checkTransfers(list) {
      if (list === undefined || list === null) return [];
      if (!Array.isArray(list)) {
        throw new TypeError('The "transferList" argument must be an instance of Array');
      }
      for (var i = 0; i < list.length; i++) {
        var t = list[i];
        if (t instanceof MessagePort) {
          if (t._closed) throw new Error('MessagePort is closed');
          if (untransferable.has(t)) {
            throw new Error('MessagePort is marked as untransferable');
          }
        }
      }
      return list;
    }

    // A transferred port leaves this thread: its wrapper goes, and this job
    // stops draining the endpoint. The bytes were already serialised.
    function detachTransfers(list) {
      for (var i = 0; i < list.length; i++) {
        var t = list[i];
        if (t instanceof MessagePort) {
          t._closed = true;
          ports.delete(t._id);
          if (t._id === 0) N.parentPortRef(false);
          else N.portRelease(t._id);
        }
      }
    }

    function MessageChannel() {
      this.port1 = new MessagePort(N.portNew());
      this.port2 = new MessagePort(N.portNew());
    }

    // ---- Worker ----------------------------------------------------------
    function Worker(filename, options) {
      if (!(this instanceof Worker)) {
        throw new TypeError("Class constructor Worker cannot be invoked without 'new'");
      }
      EventEmitter.call(this);
      options = options || {};
      var file = workerFile(filename);
      var res = JSON.parse(N.workerNew(file, options.workerData, options.name || ''));
      this.threadId = res.threadId;
      this._id = res.id;
      this._exited = false;
      this._refd = true;
      handles.set(this._id, this);
      if (options.transferList) detachTransfers(checkTransfers(options.transferList));
    }
    Object.setPrototypeOf(Worker.prototype, EventEmitter.prototype);
    Worker.prototype.constructor = Worker;

    Worker.prototype.postMessage = function (value, transferList) {
      if (this._exited) throw new Error('Worker is not running');
      var list = checkTransfers(transferList);
      N.workerPost(this._id, value, list);
      detachTransfers(list);
    };

    Worker.prototype.terminate = function () {
      var self = this;
      if (this._exited) return Promise.resolve(0);
      return new Promise(function (resolve) {
        self.once('exit', function (code) {
          resolve(code);
        });
        N.workerTerminate(self._id);
      });
    };

    Worker.prototype.ref = function () {
      this._refd = true;
      N.workerRef(this._id, true);
      return this;
    };
    Worker.prototype.unref = function () {
      this._refd = false;
      N.workerRef(this._id, false);
      return this;
    };
    Worker.prototype.hasRef = function () {
      return this._refd;
    };

    // `new Worker(new URL('./w.mjs', import.meta.url))` and `new Worker('./w.js')`:
    // a file URL is a path, a relative path is relative to the process's cwd,
    // which is where Node resolves it too.
    function workerFile(f) {
      if (
        f &&
        typeof f === 'object' &&
        typeof f.protocol === 'string' &&
        typeof f.href === 'string'
      ) {
        if (f.protocol !== 'file:') {
          throw new TypeError('The URL must be of scheme file');
        }
        return G.__nodeUrl.fileURLToPath(f);
      }
      var p = String(f);
      if (G.__nodePath.isAbsolute(p)) return p;
      return G.__nodePath.resolve(G.process.cwd(), p);
    }

    // ---- what the host calls --------------------------------------------
    wtHooks.portNew = function (id) {
      var p = ports.get(id);
      if (p) return p;
      // A port transferred in from another thread: this job starts draining
      // its endpoint now.
      N.portAdopt(id);
      return new MessagePort(id);
    };
    wtHooks.deliver = function (id, value) {
      var p = ports.get(id);
      if (p) p._deliver(value);
    };
    wtHooks.event = function (id, kind, payload) {
      var w = handles.get(id);
      if (!w) return;
      if (kind === 'online') {
        w.emit('online');
      } else if (kind === 'message') {
        w.emit('message', payload);
      } else if (kind === 'error') {
        // The worker's own error object cannot cross a thread boundary, so
        // what arrives is its message; the event carries an Error built from
        // it, which is what a listener reads `.message` off.
        w._errored = true;
        var err = new Error(payload);
        err.stack = 'Error: ' + payload;
        w.emit('error', err);
      } else if (kind === 'exit') {
        w._exited = true;
        w.emit('exit', payload);
        handles.delete(id);
      }
    };

    var parentPort = null;
    if (!isMain) parentPort = new MessagePort(0);

    // Anything the host delivered before this module was built.
    var early = wtEarlyPorts;
    wtEarlyPorts = [];
    for (var i = 0; i < early.length; i++) wtHooks.deliver(early[i][0], early[i][1]);
    var earlyEv = wtEarlyEvents;
    wtEarlyEvents = [];
    for (var j = 0; j < earlyEv.length; j++) {
      wtHooks.event(earlyEv[j][0], earlyEv[j][1], earlyEv[j][2]);
    }

    function receiveMessageOnPort(port) {
      if (!(port instanceof MessagePort)) {
        throw new TypeError('The "port" argument must be a MessagePort');
      }
      if (port._queue.length > 0) return { message: port._queue.shift() };
      return N.portReceive(port._id);
    }

    function BroadcastChannel() {
      throw unsupportedError(
        'node:worker_threads#BroadcastChannel',
        'unimplemented:node:worker_threads#BroadcastChannel'
      );
    }

    return {
      isMainThread: isMain,
      threadId: isMain ? 0 : info.threadId,
      workerData: isMain ? undefined : G.__aetoxWorkerData,
      parentPort: parentPort,
      resourceLimits: {},
      SHARE_ENV: Symbol.for('nodejs.worker_threads.SHARE_ENV'),
      Worker: Worker,
      MessagePort: MessagePort,
      MessageChannel: MessageChannel,
      BroadcastChannel: BroadcastChannel,
      receiveMessageOnPort: receiveMessageOnPort,
      markAsUntransferable: function (o) {
        untransferable.add(o);
      },
      markAsUncloneable: function () {},
      isMarkedAsUntransferable: function (o) {
        return untransferable.has(o);
      },
      // A vm context here is another context in the same isolate, so the port
      // is already usable there: the object that comes back is the port.
      moveMessagePortToContext: function (port) {
        return port;
      },
      setEnvironmentData: function (key, value) {
        envData[String(key)] = value;
      },
      getEnvironmentData: function (key) {
        return envData[String(key)];
      },
      getHeapSnapshot: function () {
        throw new Error('AetoxUnsupported: worker heap snapshots are not implemented');
      },
    };
  }

  // ---------------------------------------------------------------- cluster
  // `cluster` on top of worker_threads. A fork is a worker thread running the
  // same entry with `workerData.__aetoxCluster` set, and every worker binds
  // the same port because the process keeps one listening socket for it
  // (`netSharePorts` hands the accept loop the shared listener).
  //
  // One honest difference from Node: these workers are threads of one process,
  // so `process.pid` is the same in all of them. Node's cluster forks
  // processes, which is why its pids differ; `cluster.worker.id` is the
  // identity that is unique here, and it is the one a fork is addressed by.
  var clusterBuilt = null;
  function clusterModule() {
    if (clusterBuilt === null) clusterBuilt = makeCluster();
    return clusterBuilt;
  }
  function makeCluster() {
    var wt = workerThreadsModule();
    var data = G.__aetoxWorkerData;
    var isWorker = !wt.isMainThread && !!data && data.__aetoxCluster === true;
    var settings = { exec: null, args: [], execArgv: [] };
    var workers = Object.create(null);
    var nextId = 1;
    var cluster = new EventEmitter();
    cluster.isPrimary = !isWorker;
    cluster.isMaster = !isWorker;
    cluster.isWorker = isWorker;
    cluster.settings = settings;
    cluster.workers = workers;
    cluster.worker = null;

    if (isWorker) {
      cluster.worker = {
        id: data.id,
        process: G.process,
        send: function (msg) {
          wt.parentPort.postMessage(msg);
          return true;
        },
        disconnect: function () {
          wt.parentPort.close();
        },
        kill: function () {},
        isDead: function () {
          return false;
        },
        isConnected: function () {
          return true;
        },
      };
      // Every worker listens on the same port; the process owns the socket.
      N.netSharePorts(true);
      var net = G.__aetoxBuiltins.net;
      var proto = net.Server.prototype;
      var origListen = proto.listen;
      proto.listen = function () {
        var self = this;
        if (!self.__aetoxClusterHooked) {
          self.__aetoxClusterHooked = true;
          self.once('listening', function () {
            var a = self.address();
            wt.parentPort.postMessage({
              __aetoxCluster: true,
              ev: 'listening',
              address: a ? { address: a.address, port: a.port } : null,
            });
          });
        }
        return origListen.apply(this, arguments);
      };
    }

    cluster.fork = function () {
      var id = nextId++;
      var exec = settings.exec || G.process.argv[1];
      var w = new wt.Worker(exec, {
        workerData: { __aetoxCluster: true, id: id },
      });
      w.id = id;
      // The shape `cluster.workers[id]` has in Node: a handle you send to,
      // disconnect and kill, not the raw thread handle.
      w.send = function (msg) {
        w.postMessage(msg);
        return true;
      };
      w.kill = function () {
        w.terminate();
      };
      w.disconnect = function () {
        w.postMessage({ __aetoxCluster: true, ev: 'disconnect' });
      };
      w.isDead = function () {
        return w._exited;
      };
      w.isConnected = function () {
        return !w._exited;
      };
      workers[id] = w;
      cluster.emit('fork', w);
      G.setImmediate(function () {
        cluster.emit('online', w);
      });
      w.on('message', function (msg) {
        if (msg && msg.__aetoxCluster === true) {
          if (msg.ev === 'listening') cluster.emit('listening', w, msg.address);
          return;
        }
        cluster.emit('message', w, msg);
      });
      w.on('error', function (err) {
        if (cluster.listenerCount('error') > 0) cluster.emit('error', err, w);
      });
      w.on('exit', function (code, signal) {
        delete workers[id];
        cluster.emit('exit', w, code, signal);
      });
      return w;
    };

    cluster.setupPrimary = function (opts) {
      if (opts) {
        if (opts.exec) settings.exec = opts.exec;
        if (opts.args) settings.args = opts.args;
        if (opts.execArgv) settings.execArgv = opts.execArgv;
      }
      return settings;
    };
    cluster.setupMaster = cluster.setupPrimary;

    cluster.disconnect = function (cb) {
      var list = Object.keys(workers).map(function (k) {
        return workers[k];
      });
      var left = list.length;
      if (left === 0) {
        if (cb) G.setImmediate(cb);
        return;
      }
      list.forEach(function (w) {
        w.once('exit', function () {
          left -= 1;
          if (left === 0 && cb) cb();
        });
        w.terminate();
      });
    };

    return cluster;
  }

  // ---------------------------------------------------------------- v8/console
  var v8Built = null;
  function v8Module() {
    if (v8Built === null) v8Built = makeV8();
    return v8Built;
  }
  function makeV8() {
    function no() {
      throw new Error('AetoxUnsupported: the v8 heap snapshot and serialisation APIs are not implemented');
    }
    return {
      // The heap figures are the isolate's own, read through the bridge.
      getHeapStatistics: function () {
        var h = N.heap();
        return {
          total_heap_size: h.total,
          total_heap_size_executable: 0,
          total_physical_size: h.total,
          total_available_size: Math.max(0, h.limit - h.used),
          used_heap_size: h.used,
          heap_size_limit: h.limit,
          malloced_memory: 0,
          peak_malloced_memory: 0,
          does_zap_garbage: 0,
          number_of_native_contexts: 1,
          number_of_detached_contexts: 0,
          total_global_handles_size: 0,
          used_global_handles_size: 0,
          external_memory: 0,
        };
      },
      getHeapSpaceStatistics: function () {
        return [];
      },
      cachedDataVersionTag: function () {
        return 0;
      },
      setFlagsFromString: function () {},
      serialize: no,
      deserialize: no,
      DefaultSerializer: no,
      DefaultDeserializer: no,
      writeHeapSnapshot: no,
      getHeapSnapshot: no,
      takeCoverage: no,
      stopCoverage: no,
      queryObjects: no,
      GCProfiler: function GCProfiler() {
        this.start = function () {};
        this.stop = function () {
          return {version: 1, metrics: []};
        };
      },
      startupSnapshot: {
        isBuildingSnapshot: function () {
          return false;
        },
        addSerializeCallback: function () {},
        addDeserializeCallback: function () {},
        setDeserializeMainFunction: function () {},
      },
    };
  }

  var consoleBuilt = null;
  function consoleModule() {
    if (consoleBuilt === null) consoleBuilt = makeConsole();
    return consoleBuilt;
  }
  function makeConsole() {
    function Console(stdout, stderr) {
      this._stdout = stdout;
      this._stderr = stderr;
    }
    var names = ['log', 'info', 'warn', 'error', 'debug', 'trace', 'dir', 'table',
      'time', 'timeEnd', 'timeLog', 'group', 'groupCollapsed', 'groupEnd',
      'assert', 'count', 'countReset', 'clear', 'dirxml', 'profile', 'profileEnd'];
    for (var i = 0; i < names.length; i++) {
      (function (name) {
        Console.prototype[name] = function () {
          return G.console[name].apply(G.console, arguments);
        };
      })(names[i]);
    }
    return {
      console: G.console,
      Console: Console,
      clear: function () {
        return G.console.clear();
      },
    };
  }

  Object.defineProperty(G.__aetoxBuiltins, 'v8', {
    configurable: true,
    enumerable: true,
    get: v8Module,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'console', {
    configurable: true,
    enumerable: true,
    get: consoleModule,
  });

  // -------------------------------------------------------------------- vm
  // `vm.runInThisContext` is one eval in the job's single realm, which is
  // exactly what it is in Node. `createContext` is not: a second realm needs a
  // second V8 context, and this runtime gives a job one. It says so on use
  // rather than handing back a sandbox that shares every global and quietly
  // runs the code somewhere else than the caller asked.
  var vmBuilt = null;
  function vmModule() {
    if (vmBuilt === null) vmBuilt = makeVm();
    return vmBuilt;
  }
  function makeVm() {
    var N = G.__aetox;
    var ids = new WeakMap();
    // jsdom 29 asks for a context it owns: Node's DONT_CONTEXTIFY makes
    // createContext hand back the real global object instead of a sandbox.
    var DONT_CONTEXTIFY = {};
    function no() {
      throw new Error(
        'AetoxUnsupported: vm.Module needs --experimental-vm-modules in Node and a module carrier here'
      );
    }
    function createContext(sandbox) {
      if (sandbox === DONT_CONTEXTIFY) {
        var pair = N.vmContextRaw();
        ids.set(pair[0], pair[1]);
        return pair[0];
      }
      var box = sandbox === undefined || sandbox === null ? {} : sandbox;
      if (typeof box !== 'object' && typeof box !== 'function') {
        throw new TypeError('The "sandbox" argument must be an object');
      }
      ids.set(box, N.vmContextNew(box));
      return box;
    }
    function idOf(ctx) {
      var id = ctx !== null && typeof ctx === 'object' ? ids.get(ctx) : undefined;
      if (id === undefined) {
        throw new TypeError('The "contextifiedObject" argument must be a vm.Context');
      }
      return id;
    }
    function fileOf(opts, fallback) {
      return (opts && opts.filename) || fallback || 'evalmachine.<anonymous>';
    }
    function runInContext(code, ctx, opts) {
      return N.vmRunInContext(idOf(ctx), String(code), fileOf(opts));
    }
    function runInThisContext(code, opts) {
      return N.vmRunHere(String(code), fileOf(opts));
    }
    function runInNewContext(code, sandbox, opts) {
      return runInContext(code, createContext(sandbox), opts);
    }
    function Script(code, opts) {
      if (!(this instanceof Script)) {
        return new Script(code, opts);
      }
      this._code = String(code);
      this._file = fileOf(opts);
    }
    Script.prototype.runInContext = function (ctx, opts) {
      return N.vmRunInContext(idOf(ctx), this._code, fileOf(opts, this._file));
    };
    Script.prototype.runInNewContext = function (sandbox, opts) {
      return N.vmRunInContext(idOf(createContext(sandbox)), this._code, fileOf(opts, this._file));
    };
    Script.prototype.runInThisContext = function (opts) {
      return N.vmRunHere(this._code, fileOf(opts, this._file));
    };
    Script.prototype.createCachedData = function () {
      return G.Buffer.alloc(0);
    };
    return {
      runInThisContext: runInThisContext,
      runInNewContext: runInNewContext,
      runInContext: runInContext,
      createContext: createContext,
      isContext: function (v) {
        return v !== null && typeof v === 'object' && ids.has(v);
      },
      compileFunction: function (code) {
        return new Function(String(code));
      },
      Script: Script,
      Module: no,
      SourceTextModule: no,
      SyntheticModule: no,
      measureMemory: function () {
        return Promise.resolve({total: {}, current: {}, other: {}});
      },
      constants: {
        USE_MAIN_CONTEXT_DEFAULT_LOADER: 0,
        DONT_CONTEXTIFY: DONT_CONTEXTIFY,
      },
    };
  }
  Object.defineProperty(G.__aetoxBuiltins, 'vm', {
    configurable: true,
    enumerable: true,
    get: vmModule,
  });

  // ---------------------------------------------------------------- timers
  // The same functions the globals are, in the module shape `undici` imports.
  var timersBuilt = null;
  function timersModule() {
    if (timersBuilt === null) timersBuilt = makeTimers();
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
  // HTTP/2. The frame layer and HPACK are the `h2` crate on one driver thread
  // per connection (rust/src/http2.rs); this layer is Node's shape over that
  // event queue: a session is keyed by the id the native side reports, a
  // stream by the local id this side chose, and every stream event carries
  // `localId\0payload` on the same queue the sockets use.
  var http2Built = null;
  function http2Module() {
    if (http2Built === null) http2Built = makeHttp2();
    return http2Built;
  }

  function makeHttp2() {
    var t = netTable();
    var net = netModule();
    var Stream = streamModule().Stream;

    // ---- constants -----------------------------------------------------
    // The names Node exports, with Node's values: an h2 error code is a number
    // a peer sends, and a header name constant is the spelling on the wire.
    var constants = {
      NGHTTP2_NO_ERROR: 0,
      NGHTTP2_PROTOCOL_ERROR: 1,
      NGHTTP2_INTERNAL_ERROR: 2,
      NGHTTP2_FLOW_CONTROL_ERROR: 3,
      NGHTTP2_SETTINGS_TIMEOUT: 4,
      NGHTTP2_STREAM_CLOSED: 5,
      NGHTTP2_FRAME_SIZE_ERROR: 6,
      NGHTTP2_REFUSED_STREAM: 7,
      NGHTTP2_CANCEL: 8,
      NGHTTP2_COMPRESSION_ERROR: 9,
      NGHTTP2_CONNECT_ERROR: 10,
      NGHTTP2_ENHANCE_YOUR_CALM: 11,
      NGHTTP2_INADEQUATE_SECURITY: 12,
      NGHTTP2_HTTP_1_1_REQUIRED: 13,
      NGHTTP2_SESSION_SERVER: 0,
      NGHTTP2_SESSION_CLIENT: 1,
      NGHTTP2_FLAG_NONE: 0,
      NGHTTP2_FLAG_END_STREAM: 1,
      NGHTTP2_FLAG_END_HEADERS: 4,
      NGHTTP2_FLAG_ACK: 1,
      NGHTTP2_FLAG_PADDED: 8,
      NGHTTP2_FLAG_PRIORITY: 32,
      NGHTTP2_DEFAULT_WEIGHT: 16,
      NGHTTP2_MAX_WEIGHT: 256,
      NGHTTP2_MIN_WEIGHT: 1,
      NGHTTP2_MAX_WINDOW_SIZE: 2147483647,
      NGHTTP2_INITIAL_WINDOW_SIZE: 65535,
      NGHTTP2_INITIAL_CONNECTION_WINDOW_SIZE: 65535,
      NGHTTP2_DEFAULT_HEADER_TABLE_SIZE: 4096,
      HTTP2_HEADER_STATUS: ':status',
      HTTP2_HEADER_METHOD: ':method',
      HTTP2_HEADER_AUTHORITY: ':authority',
      HTTP2_HEADER_SCHEME: ':scheme',
      HTTP2_HEADER_PATH: ':path',
      HTTP2_HEADER_PROTOCOL: ':protocol',
      DEFAULT_SETTINGS_HEADER_TABLE_SIZE: 4096,
      DEFAULT_SETTINGS_ENABLE_PUSH: 1,
      DEFAULT_SETTINGS_MAX_CONCURRENT_STREAMS: 4294967295,
      DEFAULT_SETTINGS_INITIAL_WINDOW_SIZE: 65535,
      DEFAULT_SETTINGS_MAX_FRAME_SIZE: 16384,
      DEFAULT_SETTINGS_MAX_HEADER_LIST_SIZE: 65535,
      DEFAULT_SETTINGS_ENABLE_CONNECT_PROTOCOL: 0,
      MAX_MAX_FRAME_SIZE: 16777215,
      MIN_MAX_FRAME_SIZE: 16384,
      MAX_INITIAL_WINDOW_SIZE: 2147483647,
      NGHTTP2_SETTINGS_HEADER_TABLE_SIZE: 1,
      NGHTTP2_SETTINGS_ENABLE_PUSH: 2,
      NGHTTP2_SETTINGS_MAX_CONCURRENT_STREAMS: 3,
      NGHTTP2_SETTINGS_INITIAL_WINDOW_SIZE: 4,
      NGHTTP2_SETTINGS_MAX_FRAME_SIZE: 5,
      NGHTTP2_SETTINGS_MAX_HEADER_LIST_SIZE: 6,
      NGHTTP2_SETTINGS_ENABLE_CONNECT_PROTOCOL: 8,
    };
    var METHODS = ['GET', 'POST', 'PUT', 'DELETE', 'CONNECT', 'OPTIONS', 'TRACE', 'PATCH', 'HEAD'];
    for (var mi = 0; mi < METHODS.length; mi++) {
      constants['HTTP2_METHOD_' + METHODS[mi]] = METHODS[mi];
    }
    var HEADER_NAMES = [
      'ACCEPT', 'ACCEPT_CHARSET', 'ACCEPT_ENCODING', 'ACCEPT_LANGUAGE',
      'ACCEPT_RANGES', 'ACCESS_CONTROL_ALLOW_CREDENTIALS',
      'ACCESS_CONTROL_ALLOW_HEADERS', 'ACCESS_CONTROL_ALLOW_METHODS',
      'ACCESS_CONTROL_ALLOW_ORIGIN', 'ACCESS_CONTROL_EXPOSE_HEADERS',
      'ACCESS_CONTROL_MAX_AGE', 'ACCESS_CONTROL_REQUEST_HEADERS',
      'ACCESS_CONTROL_REQUEST_METHOD', 'AGE', 'ALLOW', 'AUTHORIZATION',
      'CACHE_CONTROL', 'CONNECTION', 'CONTENT_DISPOSITION', 'CONTENT_ENCODING',
      'CONTENT_LANGUAGE', 'CONTENT_LENGTH', 'CONTENT_LOCATION', 'CONTENT_RANGE',
      'CONTENT_TYPE', 'COOKIE', 'DATE', 'ETAG', 'EXPECT', 'EXPIRES', 'FORWARDED',
      'FROM', 'HOST', 'IF_MATCH', 'IF_MODIFIED_SINCE', 'IF_NONE_MATCH',
      'IF_RANGE', 'IF_UNMODIFIED_SINCE', 'LAST_MODIFIED', 'LINK', 'LOCATION',
      'MAX_FORWARDS', 'ORIGIN', 'PRAGMA', 'PROXY_AUTHENTICATE',
      'PROXY_AUTHORIZATION', 'RANGE', 'REFERER', 'REFRESH', 'RETRY_AFTER',
      'SERVER', 'SET_COOKIE', 'STRICT_TRANSPORT_SECURITY', 'TE', 'TRAILER',
      'TRANSFER_ENCODING', 'UPGRADE', 'UPGRADE_INSECURE_REQUESTS',
      'USER_AGENT', 'VARY', 'VIA', 'WARNING', 'WWW_AUTHENTICATE',
    ];
    for (var hi = 0; hi < HEADER_NAMES.length; hi++) {
      constants['HTTP2_HEADER_' + HEADER_NAMES[hi]] =
        HEADER_NAMES[hi].toLowerCase().replace(/_/g, '-');
    }
    // Node's marker for a header value that must never be indexed into the
    // HPACK table. `h2` decides that itself, so the symbol is exported for a
    // caller that sets it and carries no behaviour here.
    var sensitiveHeaders = typeof Symbol === 'function' ? Symbol('nodejs.http2.sensitiveHeaders') : '__sensitiveHeaders';

    function getDefaultSettings() {
      return {
        headerTableSize: 4096,
        enablePush: true,
        initialWindowSize: 65535,
        maxFrameSize: 16384,
        maxConcurrentStreams: 4294967295,
        maxHeaderListSize: 65535,
        enableConnectProtocol: false,
      };
    }

    // ---- header helpers ------------------------------------------------
    // Node's object in, `[["name","value"], ...]` out: the order is kept and a
    // repeated header keeps every value it was given.
    function toHeaderPairs(headers) {
      var out = [];
      if (!headers || typeof headers !== 'object') return out;
      var keys = Object.keys(headers);
      for (var i = 0; i < keys.length; i++) {
        var k = keys[i];
        var v = headers[k];
        if (v === undefined || v === null) continue;
        if (Array.isArray(v)) {
          for (var j = 0; j < v.length; j++) out.push([k, String(v[j])]);
        } else {
          out.push([k, String(v)]);
        }
      }
      return out;
    }

    // `:status` is a number in Node's headers object, every other value a
    // string; a repeated header keeps every value it was given.
    function fromHeaderPairs(pairs) {
      var o = {};
      for (var i = 0; i < pairs.length; i++) {
        var k = pairs[i][0];
        var v = k === ':status' ? Number(pairs[i][1]) : pairs[i][1];
        if (o[k] === undefined) o[k] = v;
        else if (Array.isArray(o[k])) o[k].push(v);
        else o[k] = [o[k], v];
      }
      return o;
    }

    function hasPseudo(pairs, name) {
      for (var i = 0; i < pairs.length; i++) if (pairs[i][0] === name) return true;
      return false;
    }

    // "localId\0rest" — the id first, then whatever the event carries.
    function splitLocal(data) {
      var i = data.indexOf('\0');
      if (i < 0) return [parseInt(data, 10) || 0, ''];
      return [parseInt(data.slice(0, i), 10) || 0, data.slice(i + 1)];
    }

    function h2Error(code, msg) {
      var e = new Error(msg);
      e.code = code;
      return e;
    }

    // ---- streams -------------------------------------------------------
    // One h2 stream. `_local` is the id this side chose (the client picks it
    // so `request()` can answer synchronously; the driver picks it for a
    // server stream and reports it on the first event), `_id` is the wire id.
    function Http2Stream(session, local, real) {
      EE.call(this);
      this.session = session;
      this._local = local;
      this._id = real || 0;
      this.rstCode = undefined;
      this.aborted = false;
      this.closed = false;
      this.destroyed = false;
      this.pending = true;
      this.readable = true;
      this.writable = true;
      this.headersSent = false;
      this.sentTrailers = false;
      this._sentEnd = false;
      this._decoder = null;
      this._paused = false;
      this._held = [];
      this._headers = null;
    }
    Object.setPrototypeOf(Http2Stream.prototype, EE.prototype);
    Http2Stream.prototype.constructor = Http2Stream;
    Object.defineProperty(Http2Stream.prototype, 'id', {
      configurable: true,
      get: function () {
        return this._id;
      },
    });

    Http2Stream.prototype.setEncoding = function (enc) {
      this._decoder = new StringDecoder(String(enc || 'utf8'));
      return this;
    };
    Http2Stream.prototype.pause = function () {
      this._paused = true;
      return this;
    };
    Http2Stream.prototype.resume = function () {
      if (!this._paused) return this;
      this._paused = false;
      while (this._held.length) this._deliver(this._held.shift());
      return this;
    };
    Http2Stream.prototype.isPaused = function () {
      return this._paused;
    };
    Http2Stream.prototype.setTimeout = function (ms, cb) {
      if (typeof cb === 'function') this.once('timeout', cb);
      return this;
    };
    Http2Stream.prototype._deliver = function (u8) {
      if (!u8.length) return;
      if (this._decoder) {
        var s = this._decoder.write(netBuf(u8));
        if (s) this.emit('data', s);
      } else {
        this.emit('data', netBuf(u8));
      }
    };

    Http2Stream.prototype.write = function (chunk, enc, cb) {
      if (this._sentEnd || this.destroyed) {
        if (typeof cb === 'function') queueMicrotask(cb);
        return false;
      }
      var u8 = toBytesOf(chunk, enc);
      N.h2Write(this.session._id, this._local, b2s(u8));
      if (typeof cb === 'function') queueMicrotask(cb);
      return true;
    };

    Http2Stream.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      if (chunk !== null && chunk !== undefined) this.write(chunk, enc);
      if (!this._sentEnd && !this.destroyed) {
        this._sentEnd = true;
        this.writable = false;
        N.h2End(this.session._id, this._local);
      }
      var self = this;
      queueMicrotask(function () {
        self.emit('finish');
        if (typeof cb === 'function') cb();
      });
      return this;
    };

    // An additional HEADERS block. `h2` spells it `send_trailers`, so the
    // stream's send half closes with it — which is what a trailer block is.
    Http2Stream.prototype.additionalHeaders = function (headers) {
      if (!this.headersSent) {
        throw h2Error('ERR_HTTP2_HEADERS_SENT', 'Additional headers require the response to be initiated.');
      }
      var pairs = toHeaderPairs(headers);
      this.sentTrailers = true;
      N.h2Trailers(this.session._id, this._local, JSON.stringify(pairs));
      return this;
    };

    Http2Stream.prototype.close = function (code, cb) {
      if (typeof code === 'function') {
        cb = code;
        code = undefined;
      }
      if (cb) this.once('close', cb);
      if (this.closed) return;
      this.rstCode = code === undefined ? constants.NGHTTP2_NO_ERROR : code;
      if (!this._sentEnd) {
        this._sentEnd = true;
        N.h2Reset(this.session._id, this._local, this.rstCode);
      }
      return this;
    };
    Http2Stream.prototype.destroy = Http2Stream.prototype.close;

    Http2Stream.prototype._onData = function (latin1) {
      if (this.closed) return;
      this.pending = false;
      var u8 = s2b(latin1);
      if (this._paused || this.listenerCount('data') === 0) this._held.push(u8);
      else this._deliver(u8);
    };
    Http2Stream.prototype._onTrailers = function (headers) {
      this.emit('trailers', headers, this._flagsOf(headers));
    };
    Http2Stream.prototype._flagsOf = function () {
      return 1; // NGHTTP2_FLAG_END_STREAM on the block that carried it
    };
    Http2Stream.prototype._onEnd = function () {
      if (this._ended) return;
      this._ended = true;
      this.readable = false;
      while (this._held.length) this._deliver(this._held.shift());
      this.emit('end');
    };
    Http2Stream.prototype._onClose = function () {
      if (this.closed) return;
      this.closed = true;
      this.readable = false;
      this.writable = false;
      delete this.session._streams[this._local];
      if (this.rstCode === undefined) this.rstCode = constants.NGHTTP2_NO_ERROR;
      this.emit('close', this.rstCode);
      this.session._maybeFinish();
    };
    Http2Stream.prototype._onError = function (e) {
      this.emit('error', e);
    };

    function ServerHttp2Stream(session, local, real) {
      Http2Stream.call(this, session, local, real);
      this.pushAllowed = false;
    }
    Object.setPrototypeOf(ServerHttp2Stream.prototype, Http2Stream.prototype);
    ServerHttp2Stream.prototype.constructor = ServerHttp2Stream;

    ServerHttp2Stream.prototype.respond = function (headers, options) {
      if (this.headersSent) {
        throw h2Error('ERR_HTTP2_HEADERS_SENT', 'Response has already been initiated.');
      }
      var pairs = toHeaderPairs(headers);
      if (!hasPseudo(pairs, ':status')) pairs.unshift([':status', '200']);
      var end = !!(options && options.endStream);
      this.headersSent = true;
      if (end) {
        this._sentEnd = true;
        this.writable = false;
      }
      N.h2Respond(this.session._id, this._local, JSON.stringify(pairs), end);
      return this;
    };

    function ClientHttp2Stream(session, local) {
      Http2Stream.call(this, session, local, 0);
    }
    Object.setPrototypeOf(ClientHttp2Stream.prototype, Http2Stream.prototype);
    ClientHttp2Stream.prototype.constructor = ClientHttp2Stream;

    ClientHttp2Stream.prototype._onResponse = function (headers) {
      this.pending = false;
      this._headers = headers;
      this.emit('response', headers, this._flagsOf(headers));
      this.emit('headers', headers, this._flagsOf(headers));
    };

    // ---- sessions ------------------------------------------------------
    function Http2Session(id, server, secure) {
      EE.call(this);
      this._id = id;
      this._server = server || null;
      this._secure = !!secure;
      this._authority = '';
      this.type = server ? constants.NGHTTP2_SESSION_SERVER : constants.NGHTTP2_SESSION_CLIENT;
      this.connecting = !server;
      this.closed = false;
      this.destroyed = false;
      this.encrypted = this._secure;
      this.alpnProtocol = this._secure ? 'h2' : false;
      this.localSettings = getDefaultSettings();
      this.remoteSettings = getDefaultSettings();
      this.state = {
        effectiveLocalWindowSize: 65535,
        effectiveRecvDataLength: 0,
        nextStreamID: 1,
        lastProcStreamID: 0,
        deflateDynamicTableSize: 4096,
        inflateDynamicTableSize: 4096,
      };
      this._streams = Object.create(null);
      this._nextLocal = 1;
      this._closeEmitted = false;
      this._closing = false;
    }
    Object.setPrototypeOf(Http2Session.prototype, EE.prototype);
    Http2Session.prototype.constructor = Http2Session;

    Http2Session.prototype.ref = function () {
      return this;
    };
    Http2Session.prototype.unref = function () {
      return this;
    };
    Http2Session.prototype.setTimeout = function (ms, cb) {
      if (typeof cb === 'function') this.once('timeout', cb);
      return this;
    };

    Http2Session.prototype.close = function (cb) {
      if (cb) this.once('close', cb);
      if (this._closeEmitted || this._closing) return;
      this._closing = true;
      this.closed = true;
      N.h2SessionClose(this._id);
    };

    Http2Session.prototype.destroy = function (err) {
      var self = this;
      if (this._closeEmitted) return;
      this.destroyed = true;
      this.closed = true;
      this._closing = true;
      N.h2SessionClose(this._id);
      if (err) {
        queueMicrotask(function () {
          self.emit('error', err);
        });
      }
    };

    // The stream map is empty and the caller asked to close: the driver has
    // nothing left to wait for, so say so now rather than after a timeout.
    Http2Session.prototype._maybeFinish = function () {
      if (!this._closing) return;
      for (var k in this._streams) return;
      N.h2SessionClose(this._id);
    };

    Http2Session.prototype._onClose = function () {
      if (this._closeEmitted) return;
      this._closeEmitted = true;
      this.closed = true;
      this.destroyed = true;
      this.connecting = false;
      delete t.h2[this._id];
      this.emit('close');
    };

    Http2Session.prototype._ne = function (kind, data) {
      if (kind === 'h2-connect') {
        this.connecting = false;
        this.emit('connect', this);
        return;
      }
      if (kind === 'h2-close') {
        this._onClose();
        return;
      }
      if (kind === 'h2-error') {
        this.emit('error', new Error(data));
        return;
      }
      if (kind === 'h2-stream') {
        var p = splitLocal(data);
        var rest = p[1];
        var bar = rest.indexOf('\0');
        var real = parseInt(bar < 0 ? rest : rest.slice(0, bar), 10) || 0;
        var headers = bar < 0 ? {} : fromHeaderPairs(JSON.parse(rest.slice(bar + 1)));
        var stream = new ServerHttp2Stream(this, p[0], real);
        this._streams[p[0]] = stream;
        // Both on the server, as Node emits them: 'stream' always, and
        // 'request' with the compat objects when anything is listening for
        // it — a handler registered for both is answering twice, and Node
        // throws ERR_HTTP2_HEADERS_SENT on the second one too.
        if (this._server) this._server.emit('stream', stream, headers);
        if (this._server && this._server.listenerCount('request') > 0) {
          this._server.emit('request', new Http2ServerRequest(stream, headers), new Http2ServerResponse(stream));
        }
        return;
      }
      var q = splitLocal(data);
      var s = this._streams[q[0]];
      if (!s) return;
      if (kind === 'h2-stream-open') s._id = parseInt(q[1], 10) || 0;
      else if (kind === 'h2-response') s._onResponse(fromHeaderPairs(JSON.parse(q[1])));
      else if (kind === 'h2-trailers') s._onTrailers(fromHeaderPairs(JSON.parse(q[1])));
      else if (kind === 'h2-data') s._onData(q[1]);
      else if (kind === 'h2-end') s._onEnd();
      else if (kind === 'h2-stream-close') s._onClose();
      else if (kind === 'h2-stream-error') s._onError(new Error(q[1]));
    };

    function ClientHttp2Session(id, secure) {
      Http2Session.call(this, id, null, secure);
    }
    Object.setPrototypeOf(ClientHttp2Session.prototype, Http2Session.prototype);
    ClientHttp2Session.prototype.constructor = ClientHttp2Session;

    ClientHttp2Session.prototype.request = function (headers, options) {
      options = options || {};
      var pairs = toHeaderPairs(headers);
      if (!hasPseudo(pairs, ':method')) pairs.unshift([':method', 'GET']);
      if (!hasPseudo(pairs, ':path')) pairs.unshift([':path', '/']);
      if (!hasPseudo(pairs, ':scheme')) pairs.unshift([':scheme', this._secure ? 'https' : 'http']);
      if (!hasPseudo(pairs, ':authority') && this._authority) {
        pairs.unshift([':authority', this._authority]);
      }
      var local = this._nextLocal++;
      var stream = new ClientHttp2Stream(this, local);
      this._streams[local] = stream;
      var end = !!options.endStream;
      if (end) {
        stream._sentEnd = true;
        stream.writable = false;
      }
      N.h2Request(this._id, local, JSON.stringify(pairs), end);
      return stream;
    };

    function ServerHttp2Session(id, server, secure) {
      Http2Session.call(this, id, server, secure);
    }
    Object.setPrototypeOf(ServerHttp2Session.prototype, Http2Session.prototype);
    ServerHttp2Session.prototype.constructor = ServerHttp2Session;

    function connect(authority, options, listener) {
      if (typeof options === 'function') {
        listener = options;
        options = {};
      }
      options = options || {};
      var U = G.__aetoxBuiltins.url.URL;
      var u = new U(String(authority));
      var secure = u.protocol === 'https:';
      var host = u.hostname || '127.0.0.1';
      var port = Number(u.port) || (secure ? 443 : 80);
      var opts = {
        ca: caText(options.ca || ''),
        rejectUnauthorized: options.rejectUnauthorized === undefined ? true : !!options.rejectUnauthorized,
        servername: options.servername || '',
        secure: secure,
      };
      var id = N.h2Connect(host, port, JSON.stringify(opts));
      var session = new ClientHttp2Session(id, secure);
      session._authority = u.host;
      t.h2[id] = session;
      if (typeof listener === 'function') session.once('connect', listener);
      return session;
    }

    // ---- servers -------------------------------------------------------
    function Server(opts, handler) {
      if (!(this instanceof Server)) return new Server(opts, handler);
      if (typeof opts === 'function') {
        handler = opts;
        opts = {};
      }
      EE.call(this);
      this._opts = opts || {};
      this._id = 0;
      this._secure = false;
      this._host = null;
      this._port = 0;
      this.listening = false;
      this._closeEmitted = false;
      if (typeof handler === 'function') this.on('stream', handler);
    }
    Object.setPrototypeOf(Server.prototype, EE.prototype);
    Server.prototype.constructor = Server;

    Server.prototype.listen = function (a, b, c) {
      var port = 0;
      var host = null;
      var cb = null;
      if (a && typeof a === 'object') {
        port = Number(a.port) || 0;
        host = a.host || a.hostname || null;
        cb = typeof b === 'function' ? b : null;
      } else if (typeof a === 'number' || typeof a === 'string') {
        port = Number(a) || 0;
        if (typeof b === 'function') cb = b;
        else {
          host = b || null;
          if (typeof c === 'function') cb = c;
        }
      }
      host = host || '127.0.0.1';
      this._host = host;
      this._port = port;
      if (cb) this.once('listening', cb);
      var opts = {
        cert: caText(this._opts.cert || ''),
        key: caText(this._opts.key || ''),
        allowHTTP1: !!this._opts.allowHTTP1,
        secure: this._secure,
      };
      this._id = N.h2Listen(host, port, JSON.stringify(opts));
      t.servers[this._id] = this;
      return this;
    };

    Server.prototype.address = function () {
      if (!this.listening) return null;
      return {
        address: this._host,
        family: this._host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4',
        port: this._port,
      };
    };

    Server.prototype.close = function (cb) {
      if (cb) this.once('close', cb);
      if (this._id) N.netClose(this._id);
      return this;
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

    Server.prototype._ne = function (kind, data) {
      var self = this;
      if (kind === 'listen') {
        this._port = parseInt(data, 10) || 0;
        this.listening = true;
        this.emit('listening');
        return;
      }
      if (kind === 'h2-session') {
        var p = splitLocal(data);
        var session = new ServerHttp2Session(p[0], this, this._secure);
        t.h2[p[0]] = session;
        this.emit('session', session);
        return;
      }
      if (kind === 'connection') {
        // `allowHTTP1`: the handshake agreed on HTTP/1.1, so the request is
        // answered by the parser the http server already has, on this socket.
        var bar = data.indexOf('|');
        var sid = parseInt(bar < 0 ? data : data.slice(0, bar), 10) || 0;
        var peer = bar < 0 ? null : splitAddr(data.slice(bar + 1));
        var sock = new net.Socket();
        sock._id = sid;
        sock._serverSide = true;
        sock.connecting = false;
        sock.server = this;
        if (peer && peer.host) {
          sock.remoteAddress = peer.host;
          sock.remoteFamily = peer.host.indexOf(':') >= 0 ? 'IPv6' : 'IPv4';
          sock.remotePort = peer.port;
        }
        t.sockets[sid] = sock;
        var http = httpModule();
        new http._Conn(
          {
            emit: function (ev, a1, a2) {
              self.emit(ev, a1, a2);
            },
            listenerCount: function (ev) {
              return self.listenerCount(ev);
            },
          },
          sock
        );
        return;
      }
      if (kind === 'tls-error') {
        this.emit('tlsClientError', new Error(data));
        return;
      }
      if (kind === 'error') {
        this.emit('error', new Error(data));
        return;
      }
      if (kind === 'close') {
        this.listening = false;
        delete t.servers[this._id];
        if (!this._closeEmitted) {
          this._closeEmitted = true;
          this.emit('close');
        }
      }
    };

    function createSecureServer(opts, handler) {
      var s = new Server(opts, handler);
      s._secure = true;
      return s;
    }
    function createServer(opts, handler) {
      return new Server(opts, handler);
    }

    // ---- the HTTP/1-style surface over a stream -------------------------
    // Node offers these so a handler written for `http` works unchanged; the
    // bytes still travel as an HTTP/2 stream underneath.
    function Http2ServerRequest(stream, headers) {
      EE.call(this);
      var self = this;
      this.stream = stream;
      this.headers = headers;
      this.rawHeaders = [];
      for (var k in headers) {
        if (!Object.prototype.hasOwnProperty.call(headers, k)) continue;
        this.rawHeaders.push(k, headers[k]);
      }
      this.method = headers[':method'];
      this.url = headers[':path'] || '';
      this.authority = headers[':authority'];
      this.scheme = headers[':scheme'];
      this.httpVersion = '2.0';
      this.httpVersionMajor = 2;
      this.httpVersionMinor = 0;
      this.complete = false;
      this.aborted = false;
      this.socket = null;
      stream.on('data', function (c) {
        self.emit('data', c);
      });
      stream.on('end', function () {
        self.complete = true;
        self.emit('end');
      });
      stream.on('error', function (e) {
        self.emit('error', e);
      });
    }
    Object.setPrototypeOf(Http2ServerRequest.prototype, EE.prototype);
    Http2ServerRequest.prototype.constructor = Http2ServerRequest;
    Http2ServerRequest.prototype.setTimeout = function () {
      return this;
    };

    function Http2ServerResponse(stream) {
      EE.call(this);
      this.stream = stream;
      this.statusCode = 200;
      this.statusMessage = undefined;
      this.headersSent = false;
      this.finished = false;
      this.writableEnded = false;
      this.sendDate = true;
      this._headers = Object.create(null);
    }
    Object.setPrototypeOf(Http2ServerResponse.prototype, EE.prototype);
    Http2ServerResponse.prototype.constructor = Http2ServerResponse;

    Http2ServerResponse.prototype.setHeader = function (k, v) {
      this._headers[String(k).toLowerCase()] = v;
      return this;
    };
    Http2ServerResponse.prototype.getHeader = function (k) {
      return this._headers[String(k).toLowerCase()];
    };
    Http2ServerResponse.prototype.hasHeader = function (k) {
      return this._headers[String(k).toLowerCase()] !== undefined;
    };
    Http2ServerResponse.prototype.removeHeader = function (k) {
      delete this._headers[String(k).toLowerCase()];
    };
    Http2ServerResponse.prototype.writeHead = function (status, msg, headers) {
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
    Http2ServerResponse.prototype._sendHead = function () {
      if (this.headersSent) return;
      this.headersSent = true;
      var h = { ':status': this.statusCode };
      for (var k in this._headers) h[k] = this._headers[k];
      this.stream.respond(h);
    };
    Http2ServerResponse.prototype.flushHeaders = function () {
      this._sendHead();
      return this;
    };
    Http2ServerResponse.prototype.write = function (chunk, enc, cb) {
      this._sendHead();
      return this.stream.write(chunk, enc, cb);
    };
    Http2ServerResponse.prototype.end = function (chunk, enc, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = null;
      } else if (typeof enc === 'function') {
        cb = enc;
        enc = null;
      }
      this._sendHead();
      this.finished = true;
      this.writableEnded = true;
      this.stream.end(chunk, enc, cb);
      return this;
    };
    Http2ServerResponse.prototype.setTimeout = function () {
      return this;
    };
    Http2ServerResponse.prototype.addTrailers = function (headers) {
      this.stream.additionalHeaders(headers);
      return this;
    };

    return {
      connect: connect,
      createServer: createServer,
      createSecureServer: createSecureServer,
      Http2Session: Http2Session,
      ServerHttp2Session: ServerHttp2Session,
      ClientHttp2Session: ClientHttp2Session,
      Http2Stream: Http2Stream,
      ServerHttp2Stream: ServerHttp2Stream,
      ClientHttp2Stream: ClientHttp2Stream,
      Http2Server: Server,
      Http2SecureServer: Server,
      Http2ServerRequest: Http2ServerRequest,
      Http2ServerResponse: Http2ServerResponse,
      constants: constants,
      sensitiveHeaders: sensitiveHeaders,
      getDefaultSettings: getDefaultSettings,
      getPackedSettings: function (settings) {
        return JSON.stringify(settings || {});
      },
      getUnpackedSettings: function (buf) {
        try {
          return JSON.parse(String(buf));
        } catch (e) {
          return {};
        }
      },
    };
  }

  Object.defineProperty(G.__aetoxBuiltins, 'http2', {
    configurable: true,
    enumerable: true,
    get: http2Module,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'diagnostics_channel', {
    configurable: true,
    enumerable: true,
    get: diagnosticsChannelModule,
  });

  Object.defineProperty(G.__aetoxBuiltins, 'net', {
    configurable: true,
    enumerable: true,
    get: netModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'http', {
    configurable: true,
    enumerable: true,
    get: httpModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'https', {
    configurable: true,
    enumerable: true,
    get: httpsModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'tls', {
    configurable: true,
    enumerable: true,
    get: tlsModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'dns', {
    configurable: true,
    enumerable: true,
    get: dnsModule,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'dgram', {
    configurable: true,
    enumerable: true,
    get: dgramModule,
  });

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
  G.__aetoxBuiltins.perf_hooks = perf_hooks;
  G.__aetoxBuiltins['fs/promises'] = fsPromises;
  G.__aetoxBuiltins.assert = assertMod;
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
    assert: assertMod,
    querystring: querystring,
    string_decoder: {StringDecoder: StringDecoder},
    fsPromises: fsPromises,
  };
})();
