  // --------------------------------------------- Node's own files, and their floor
  // `nodeLib` holds the modules of `js/node-lib/`, each a function not yet run;
  // `nodeRequire` runs one on first use. What those files expect of Node's inside is
  // here, on what this runtime already has.
  var nodeLib = Object.create(null);
  var nodeLibMade = Object.create(null);
  function nodeRequire(name) {
    var made = nodeLibMade[name];
    if (made) return made.exports;
    var own = nodeInside[name];
    if (!nodeLib[name]) {
      if (own) return (nodeLibMade[name] = { exports: own() }).exports;
      var pub = G.__aetoxBuiltins[name];
      if (pub === undefined) throw new Error('node-lib: no module ' + name);
      return pub;
    }
    made = nodeLibMade[name] = { exports: {} };
    nodeLib[name](made.exports, nodeAside[name] || nodeRequire, made, G.process, nodePrimordials(), nodeBinding);
    return made.exports;
  }

  // `primordials`: the language's own functions, a method taking its `this` first.
  // The name says which: `ArrayPrototypePush`, `ObjectKeys`, `SafeSet`.
  var primordialsMade = null;
  function nodePrimordials() {
    if (primordialsMade) return primordialsMade;
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var lower = function (s) {
      return s.charAt(0).toLowerCase() + s.slice(1);
    };
    var TypedArray = Object.getPrototypeOf(Uint8Array);
    var bound = { Promise: 1 };
    var bases = Object.getOwnPropertyNames(G)
      .concat(['TypedArray'])
      .filter(function (n) {
        return /^[A-Z]/.test(n);
      })
      .sort(function (a, b) {
        return b.length - a.length;
      });
    function over(it) {
      return it[Symbol.iterator]();
    }
    var special = {
      globalThis: G,
      uncurryThis: uncurry,
      hardenRegExp: function (re) {
        return re;
      },
      SafeStringIterator: over,
      SafeArrayIterator: over,
      SafeSetIterator: over,
      SafeMapIterator: over,
      SafePromiseAllReturnVoid: function (list, fn) {
        return Promise.all(fn ? Array.prototype.map.call(list, fn) : list).then(function () {});
      },
      SafePromisePrototypeFinally: uncurry(Promise.prototype.finally),
      ArrayPrototypeSymbolIterator: uncurry(Array.prototype[Symbol.iterator]),
      TypedArray: TypedArray,
      TypedArrayPrototype: TypedArray.prototype,
      AsyncIteratorPrototype: Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype),
    };
    function find(name) {
      if (special[name]) return special[name];
      if (/^[a-z]/.test(name)) return G[name];
      if (/Apply$/.test(name) && name !== 'ReflectApply') {
        var plain = find(name.slice(0, -5));
        if (name.indexOf('Prototype') < 0) {
          return function (list) {
            return plain.apply(undefined, list);
          };
        }
        return function (self, list) {
          return plain.apply(undefined, [self].concat(list));
        };
      }
      if (name.indexOf('Safe') === 0) return G[name.slice(4)];
      if (/^[A-Z]/.test(name) && G[name] !== undefined) return G[name];
      for (var i = 0; i < bases.length; i++) {
        var b = bases[i];
        if (name.indexOf(b) !== 0) continue;
        var of = b === 'TypedArray' ? TypedArray : G[b];
        var rest = name.slice(b.length);
        if (rest.indexOf('Prototype') === 0) {
          rest = rest.slice(9);
          if (!rest) return of.prototype;
          var key = rest.indexOf('Symbol') === 0 ? Symbol[lower(rest.slice(6))] : lower(rest);
          var d = Object.getOwnPropertyDescriptor(of.prototype, key);
          if (d && typeof d.value === 'function') return uncurry(d.value);
          // A getter: `TypedArrayPrototypeGetLength`.
          if (rest.indexOf('Get') === 0) {
            rest = rest.slice(3);
            d = Object.getOwnPropertyDescriptor(of.prototype, rest.indexOf('Symbol') === 0 ? Symbol[lower(rest.slice(6))] : lower(rest));
            if (d && d.get) return uncurry(d.get);
          }
          continue;
        }
        var v = of[lower(rest)];
        if (v === undefined) v = of[rest];
        if (v !== undefined) return bound[b] && typeof v === 'function' ? v.bind(of) : v;
      }
      return undefined;
    }
    primordialsMade = new Proxy(Object.create(null), {
      get: function (t, k) {
        if (typeof k !== 'string') return undefined;
        if (!(k in t)) {
          t[k] = find(k);
          if (t[k] === undefined) throw new Error('node-lib: no primordial ' + k);
        }
        return t[k];
      },
    });
    return primordialsMade;
  }

  function nodeInspect(v, opts) {
    return nodeRequire('internal/util/inspect').inspect(v, opts);
  }

  // ---- internal/errors ----
  function shown(v) {
    if (v === null || v === undefined) return '' + v;
    if (typeof v === 'function') return 'function ' + (v.name || '');
    if (typeof v === 'object') {
      if (v.constructor && v.constructor.name) return 'an instance of ' + v.constructor.name;
      return nodeInspect(v, { depth: -1 });
    }
    var s = nodeInspect(v, { colors: false });
    if (s.length > 28) s = s.slice(0, 25) + '...';
    return 'type ' + typeof v + ' (' + s + ')';
  }
  function listed(words, join) {
    if (words.length < 3) return words.join(' ' + join + ' ');
    return words.slice(0, -1).join(', ') + ', ' + join + ' ' + words[words.length - 1];
  }
  var KIND_NAMES = ['string', 'function', 'number', 'object', 'Function', 'Object', 'boolean', 'bigint', 'symbol'];
  function argTypeText(name, expected, actual) {
    name = String(name);
    if (!Array.isArray(expected)) expected = [expected];
    var text = 'The ' + (/ argument$/.test(name) ? name : '"' + name + '" ' + (name.indexOf('.') >= 0 ? 'property' : 'argument'));
    text += ' must be ';
    var types = [];
    var instances = [];
    var other = [];
    expected.forEach(function (e) {
      if (KIND_NAMES.indexOf(e) >= 0) types.push(e.toLowerCase());
      else if (/^([A-Z][a-z0-9]*)+$/.test(e)) instances.push(e);
      else other.push(e);
    });
    if (instances.length && types.indexOf('object') >= 0) {
      types.splice(types.indexOf('object'), 1);
      instances.push('Object');
    }
    var said = [];
    if (types.length) said.push((types.length > 1 ? 'one of type ' : 'of type ') + listed(types, 'or'));
    if (instances.length) said.push('an instance of ' + listed(instances, 'or'));
    if (other.length > 1) said.push('one of ' + listed(other, 'or'));
    else if (other.length) said.push((other[0].toLowerCase() !== other[0] ? 'an ' : '') + other[0]);
    return text + said.join(' or ') + '. Received ' + shown(actual);
  }
  function grouped(v) {
    return typeof v === 'number' && Number.isInteger(v) && Math.abs(v) > 4294967296
      ? String(v).replace(/\B(?=(\d{3})+(?!\d))/g, '_')
      : nodeInspect(v);
  }
  var NODE_ERRORS = {
    ERR_AMBIGUOUS_ARGUMENT: [TypeError, function (name, m) { return 'The "' + name + '" argument is ambiguous. ' + m; }],
    ERR_BUFFER_OUT_OF_BOUNDS: [RangeError, function (name) {
      return name ? '"' + name + '" is outside of buffer bounds' : 'Attempt to access memory outside buffer bounds';
    }],
    ERR_CONSOLE_WRITABLE_STREAM: [TypeError, function (n) { return 'Console expects a writable stream instance for ' + n; }],
    ERR_CONSTRUCT_CALL_REQUIRED: [TypeError, function (n) { return 'Class constructor ' + n + " cannot be invoked without `new`"; }],
    ERR_INCOMPATIBLE_OPTION_PAIR: [TypeError, function (a, b) { return 'Option "' + a + '" cannot be used in combination with option "' + b + '"'; }],
    ERR_INVALID_BUFFER_SIZE: [RangeError, function (n) { return 'Buffer size must be a multiple of ' + n; }],
    ERR_INVALID_URI: [URIError, 'URI malformed'],
    ERR_UNAVAILABLE_DURING_EXIT: [Error, 'Cannot call function in process exit handler'],
    ERR_UNHANDLED_ERROR: [Error, function (e) { return e === undefined ? 'Unhandled error.' : 'Unhandled error. (' + e + ')'; }],
    ERR_FEATURE_UNAVAILABLE_ON_PLATFORM: [TypeError, function (n) { return 'The feature ' + n + ' is unavailable on the current platform'; }],
    ERR_ILLEGAL_CONSTRUCTOR: [TypeError, 'Illegal constructor'],
    ERR_INVALID_ARG_TYPE: [TypeError, argTypeText],
    ERR_INVALID_ARG_VALUE: [TypeError, function (name, value, reason) {
      var s = nodeInspect(value);
      if (s.length > 128) s = s.slice(0, 128) + '...';
      return 'The ' + (name.indexOf('.') >= 0 ? 'property' : 'argument') + " '" + name + "' " + (reason || 'is invalid') + '. Received ' + s;
    }],
    ERR_INVALID_RETURN_VALUE: [TypeError, function (input, name, value) {
      return 'Expected ' + input + ' to be returned from the "' + name + '" function but got ' + shown(value) + '.';
    }],
    ERR_INVALID_STATE: [Error, function (m) { return 'Invalid state: ' + m; }],
    ERR_INVALID_THIS: [TypeError, function (t) { return 'Value of "this" must be of type ' + t; }],
    ERR_METHOD_NOT_IMPLEMENTED: [Error, function (m) { return 'The ' + m + ' method is not implemented'; }],
    ERR_MISSING_ARGS: [TypeError, function () {
      var a = Array.prototype.map.call(arguments, function (x) {
        return Array.isArray(x) ? x.map(function (y) { return '"' + y + '"'; }).join(' or ') : '"' + x + '"';
      });
      return 'The ' + listed(a, 'and') + ' argument' + (a.length > 1 ? 's' : '') + ' must be specified';
    }],
    ERR_MULTIPLE_CALLBACK: [Error, 'Callback called multiple times'],
    ERR_OUT_OF_RANGE: [RangeError, function (name, range, value) {
      return 'The value of "' + name + '" is out of range. It must be ' + range + '. Received ' + grouped(value);
    }],
    ERR_STREAM_ALREADY_FINISHED: [Error, function (n) { return 'Cannot call ' + n + ' after a stream was finished'; }],
    ERR_STREAM_CANNOT_PIPE: [Error, 'Cannot pipe, not readable'],
    ERR_STREAM_DESTROYED: [Error, function (n) { return 'Cannot call ' + n + ' after a stream was destroyed'; }],
    ERR_STREAM_NULL_VALUES: [TypeError, 'May not write null values to stream'],
    ERR_STREAM_PREMATURE_CLOSE: [Error, 'Premature close'],
    ERR_STREAM_PUSH_AFTER_EOF: [Error, 'stream.push() after EOF'],
    ERR_STREAM_UNSHIFT_AFTER_END_EVENT: [Error, 'stream.unshift() after end event'],
    ERR_STREAM_WRITE_AFTER_END: [Error, 'write after end'],
    ERR_SYSTEM_ERROR: [Error, function (m) { return 'A system error occurred: ' + m; }],
    ERR_UNKNOWN_ENCODING: [TypeError, function (e) { return 'Unknown encoding: ' + e; }],
  };
  var nodeErrors = null;
  function nodeErrorsModule() {
    if (nodeErrors) return nodeErrors;
    var codes = {};
    Object.keys(NODE_ERRORS).forEach(function (code) {
      var Base = NODE_ERRORS[code][0];
      var text = NODE_ERRORS[code][1];
      codes[code] = function NodeError() {
        var e = new Base(typeof text === 'function' ? text.apply(null, arguments) : text);
        // The stack's first line says the code, the error's name does not.
        Object.defineProperty(e, 'name', { value: Base.name + ' [' + code + ']', configurable: true });
        if (Error.captureStackTrace) Error.captureStackTrace(e, NodeError);
        void e.stack;
        delete e.name;
        e.code = code;
        Object.defineProperty(e, 'toString', {
          value: function () {
            return this.name + ' [' + code + ']: ' + this.message;
          },
          enumerable: false,
          writable: true,
          configurable: true,
        });
        return e;
      };
      codes[code].HideStackFramesError = codes[code];
    });
    class AbortError extends Error {
      constructor(message, options) {
        if (options !== undefined && typeof options !== 'object') {
          throw new codes.ERR_INVALID_ARG_TYPE('options', 'Object', options);
        }
        super(message === undefined ? 'The operation was aborted' : message, options);
        this.code = 'ABORT_ERR';
        this.name = 'AbortError';
      }
    }
    nodeErrors = {
      codes: codes,
      AbortError: AbortError,
      aggregateTwoErrors: function (inner, outer) {
        if (!inner || !outer || inner === outer) return inner || outer;
        if (Array.isArray(outer.errors)) {
          outer.errors.push(inner);
          return outer;
        }
        var e = new AggregateError([outer, inner], outer.message);
        e.code = outer.code;
        return e;
      },
      hideStackFrames: function (fn) {
        return fn;
      },
      genericNodeError: function (message, props) {
        return Object.assign(new Error(message), props);
      },
      isErrorStackTraceLimitWritable: function () {
        var d = Object.getOwnPropertyDescriptor(Error, 'stackTraceLimit');
        return d ? d.writable !== false : Object.isExtensible(Error);
      },
      isStackOverflowError: function (e) {
        return !!e && e.name === 'RangeError' && e.message === 'Maximum call stack size exceeded';
      },
      kEnhanceStackBeforeInspector: Symbol('kEnhanceStackBeforeInspector'),
    };
    return nodeErrors;
  }

  // ---- internal/validators ----
  function nodeValidators() {
    var codes = nodeErrorsModule().codes;
    function kind(type) {
      return function (value, name) {
        if (typeof value !== type) throw new codes.ERR_INVALID_ARG_TYPE(name, type, value);
      };
    }
    function ranged(name, value, min, max) {
      var text = (min !== undefined ? '>= ' + min : '') + (min !== undefined && max !== undefined ? ' && ' : '') + (max !== undefined ? '<= ' + max : '');
      return new codes.ERR_OUT_OF_RANGE(name, text, value);
    }
    return {
      kValidateObjectNone: 0,
      kValidateObjectAllowNullable: 1,
      kValidateObjectAllowArray: 2,
      kValidateObjectAllowFunction: 4,
      validateNumber: function (value, name, min, max) {
        if (typeof value !== 'number') throw new codes.ERR_INVALID_ARG_TYPE(name, 'number', value);
        if (value < min || value > max || ((min !== undefined || max !== undefined) && value !== value)) throw ranged(name, value, min, max);
      },
      validateUint32: function (value, name, positive) {
        if (typeof value !== 'number') throw new codes.ERR_INVALID_ARG_TYPE(name, 'number', value);
        if (!Number.isInteger(value)) throw new codes.ERR_OUT_OF_RANGE(name, 'an integer', value);
        var min = positive ? 1 : 0;
        if (value < min || value > 4294967295) throw ranged(name, value, min, 4294967295);
      },
      validateOneOf: function (value, name, words) {
        if (words.indexOf(value) >= 0) return;
        var said = words.map(function (v) {
          return typeof v === 'string' ? "'" + v + "'" : String(v);
        });
        throw new codes.ERR_INVALID_ARG_VALUE(name, value, 'must be one of: ' + said.join(', '));
      },
      validateArray: function (value, name, least) {
        if (!Array.isArray(value)) throw new codes.ERR_INVALID_ARG_TYPE(name, 'Array', value);
        if (value.length < (least || 0)) throw new codes.ERR_INVALID_ARG_VALUE(name, value, 'must be longer than ' + least);
      },
      validateBuffer: function (value, name) {
        if (!ArrayBuffer.isView(value)) {
          throw new codes.ERR_INVALID_ARG_TYPE(name || 'buffer', ['Buffer', 'TypedArray', 'DataView'], value);
        }
      },
      validateFunction: kind('function'),
      validateBoolean: kind('boolean'),
      validateString: kind('string'),
      validateObject: function (value, name, allow) {
        allow = allow || 0;
        if (value === null ? !(allow & 1) : Array.isArray(value) ? !(allow & 2) : typeof value !== 'object' && !((allow & 4) && typeof value === 'function')) {
          throw new codes.ERR_INVALID_ARG_TYPE(name, 'Object', value);
        }
      },
      validateAbortSignal: function (signal, name) {
        if (signal !== undefined && (signal === null || typeof signal !== 'object' || !('aborted' in signal))) {
          throw new codes.ERR_INVALID_ARG_TYPE(name, 'AbortSignal', signal);
        }
      },
      validateInteger: function (value, name, min, max) {
        if (min === undefined) min = Number.MIN_SAFE_INTEGER;
        if (max === undefined) max = Number.MAX_SAFE_INTEGER;
        if (typeof value !== 'number') throw new codes.ERR_INVALID_ARG_TYPE(name, 'number', value);
        if (!Number.isInteger(value)) throw new codes.ERR_OUT_OF_RANGE(name, 'an integer', value);
        if (value < min || value > max) throw new codes.ERR_OUT_OF_RANGE(name, '>= ' + min + ' && <= ' + max, value);
      },
      validateThisInternalField: function (object, field, name) {
        if (object === null || typeof object !== 'object' || !(field in object)) throw new codes.ERR_INVALID_THIS(name);
      },
    };
  }

  // ---- internal/webstreams/adapters ----
  // Between Node's streams and the web's, over the public face of both.
  function nodeWebAdapters() {
    var S = nodeRequire('stream');
    var eos = nodeRequire('internal/streams/end-of-stream');
    var AbortError = nodeErrorsModule().AbortError;
    function early(err) {
      return err && err.code === 'ERR_STREAM_PREMATURE_CLOSE' ? new AbortError(undefined, { cause: err }) : err;
    }
    function readableToWeb(r, opts) {
      if (S.isDestroyed(r) || !S.isReadable(r)) {
        return new G.ReadableStream({
          start: function (c) {
            c.close();
          },
        });
      }
      var objects = r.readableObjectMode;
      var over = false;
      return new G.ReadableStream(
        {
          start: function (c) {
            r.pause();
            eos(r, { writable: false }, function (err) {
              if (over) return;
              over = true;
              if (err) c.error(early(err));
              else c.close();
            });
            r.on('data', function (chunk) {
              if (over) return;
              if (!objects && G.Buffer.isBuffer(chunk)) chunk = new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
              c.enqueue(chunk);
              if (c.desiredSize <= 0) r.pause();
            });
            r.pause();
          },
          pull: function () {
            r.resume();
          },
          cancel: function (reason) {
            over = true;
            S.destroy(r, reason);
          },
        },
        (opts && opts.strategy) || { highWaterMark: objects ? r.readableHighWaterMark : 1 }
      );
    }
    function reads(web) {
      var reader = web.getReader();
      var over = false;
      return {
        read: function () {
          var self = this;
          reader.read().then(
            function (got) {
              if (got.done) {
                over = true;
                self.push(null);
              } else self.push(got.value);
            },
            function (e) {
              over = true;
              S.destroy(self, e);
            }
          );
        },
        stop: function (err, then) {
          if (over) return then();
          over = true;
          Promise.resolve(reader.cancel(err)).then(then, then);
        },
      };
    }
    function writes(web) {
      var writer = web.getWriter();
      var over = false;
      return {
        write: function (chunk, enc, cb) {
          Promise.resolve(writer.ready)
            .then(function () {
              return writer.write(chunk);
            })
            .then(function () {
              cb();
            }, cb);
        },
        final: function (cb) {
          over = true;
          Promise.resolve(writer.close()).then(function () {
            cb();
          }, cb);
        },
        stop: function (err, then) {
          if (over) return then();
          over = true;
          Promise.resolve(err ? writer.abort(err) : writer.close()).then(then, then);
        },
      };
    }
    function writableToWeb(w) {
      var drained = null;
      w.on('drain', function () {
        if (drained) drained();
        drained = null;
      });
      return new G.WritableStream(
        {
          start: function (c) {
            eos(w, { readable: false }, function (err) {
              if (err) c.error(early(err));
            });
          },
          write: function (chunk) {
            if (w.writableNeedDrain || !w.write(chunk)) {
              return new Promise(function (go) {
                drained = go;
              });
            }
          },
          abort: function (reason) {
            S.destroy(w, reason);
          },
          close: function () {
            return new Promise(function (ok, no) {
              eos(w, { readable: false }, function (err) {
                if (err) no(err);
                else ok();
              });
              w.end();
            });
          },
        },
        { highWaterMark: w.writableObjectMode ? w.writableHighWaterMark : 1 }
      );
    }
    return {
      newReadableStreamFromStreamReadable: readableToWeb,
      newWritableStreamFromStreamWritable: writableToWeb,
      newStreamReadableFromReadableStream: function (web, opts) {
        var side = reads(web);
        return new S.Readable(
          Object.assign({}, opts, {
            read: side.read,
            destroy: function (err, cb) {
              side.stop(err, function () {
                cb(err);
              });
            },
          })
        );
      },
      newStreamWritableFromWritableStream: function (web, opts) {
        var side = writes(web);
        return new S.Writable(
          Object.assign({}, opts, {
            write: side.write,
            final: side.final,
            destroy: function (err, cb) {
              side.stop(err, function () {
                cb(err);
              });
            },
          })
        );
      },
      newReadableWritablePairFromDuplex: function (d) {
        return { readable: readableToWeb(d), writable: writableToWeb(d) };
      },
      newStreamDuplexFromReadableWritablePair: function (pair, opts) {
        var r = reads(pair.readable);
        var w = writes(pair.writable);
        return new S.Duplex(
          Object.assign({}, opts, {
            read: r.read,
            write: w.write,
            final: w.final,
            destroy: function (err, cb) {
              r.stop(err, function () {
                w.stop(err, function () {
                  cb(err);
                });
              });
            },
          })
        );
      },
    };
  }

  // A `FileHandle` as `fs`'s streams hold one: counted, and heard when it closes.
  var kRef = Symbol('kRef');
  var kUnref = Symbol('kUnref');
  function nodeFileHandles() {
    var FileHandle = G.__aetoxBuiltins.fs.FileHandle;
    var P = FileHandle.prototype;
    P[kRef] = P[kUnref] = function () {};
    if (!P.on) {
      var close = P.close;
      P.on = function (name, fn) {
        if (name === 'close') (this._closers || (this._closers = [])).push(fn);
        return this;
      };
      P.close = function () {
        var told = this._closers || [];
        this._closers = [];
        return close.call(this).then(function () {
          for (var i = 0; i < told.length; i++) told[i]();
        });
      };
    }
    return { FileHandle: FileHandle, kRef: kRef, kUnref: kUnref };
  }

  // ---- internal/util/types ----
  // V8's own word on what a value is: true of one from another realm, and not
  // fooled by a name.
  var KINDS = {};
  var KIND_LIST = [
    'asyncFunction', 'generatorFunction', 'arrayBuffer', 'sharedArrayBuffer', 'argumentsObject', 'dataView', 'external', 'map',
    'mapIterator', 'moduleNamespaceObject', 'nativeError', 'promise', 'set', 'setIterator', 'weakMap', 'weakSet', 'regExp', 'date',
    'typedArray', 'stringObject', 'numberObject', 'booleanObject', 'bigIntObject', 'symbolObject', 'proxy', 'generatorObject',
  ];
  KIND_LIST.forEach(function (name, i) {
    KINDS[name] = 1 << i;
  });
  function nodeTypes() {
    var out = {};
    function test(bits) {
      return function (v) {
        return v !== null && (typeof v === 'object' || typeof v === 'function') && (N.valueKinds(v) & bits) !== 0;
      };
    }
    KIND_LIST.forEach(function (name) {
      out['is' + name.charAt(0).toUpperCase() + name.slice(1)] = test(KINDS[name]);
    });
    out.isAnyArrayBuffer = test(KINDS.arrayBuffer | KINDS.sharedArrayBuffer);
    out.isBoxedPrimitive = test(KINDS.stringObject | KINDS.numberObject | KINDS.booleanObject | KINDS.bigIntObject | KINDS.symbolObject);
    out.isArrayBufferView = ArrayBuffer.isView;
    out.isKeyObject = function (v) {
      var C = G.__aetoxBuiltins.crypto.KeyObject;
      return !!C && v instanceof C;
    };
    out.isCryptoKey = function (v) {
      return !!G.CryptoKey && v instanceof G.CryptoKey;
    };
    var tag = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag).get;
    [
      'Uint8Array', 'Uint8ClampedArray', 'Uint16Array', 'Uint32Array', 'Int8Array', 'Int16Array', 'Int32Array', 'Float16Array',
      'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array',
    ].forEach(function (name) {
      out['is' + name] = function (v) {
        return tag.call(v) === name;
      };
    });
    return out;
  }

  // ---- console.time ----
  function nodeTimes() {
    function said(ms) {
      if (ms >= 3600000) return (ms / 3600000).toFixed(3) + 'h';
      if (ms >= 60000) return (ms / 60000).toFixed(3) + 'm';
      if (ms >= 1000) return (ms / 1000).toFixed(3) + 's';
      return Number(ms.toFixed(3)) + 'ms';
    }
    function missing(name, label) {
      G.process.emitWarning("No such label '" + label + "' for " + name);
    }
    function log(own, write, name, label, data) {
      var at = own.get(label);
      if (at === undefined) {
        missing(name, label);
        return false;
      }
      var line = said(N.perf() - at);
      write(label, line, data);
      return true;
    }
    return {
      kNone: 0,
      time: function (own, kind, name, label) {
        label = label === undefined ? 'default' : String(label);
        if (own.has(label)) return G.process.emitWarning("Label '" + label + "' already exists for " + name);
        own.set(label, N.perf());
      },
      timeLog: function (own, kind, write, name, label, category, data) {
        log(own, write, name, label === undefined ? 'default' : String(label), data);
      },
      timeEnd: function (own, kind, write, name, label) {
        label = label === undefined ? 'default' : String(label);
        if (log(own, write, name, label)) own.delete(label);
      },
    };
  }

  // ---- internalBinding ----
  var ENCODING_VALUES = { ascii: 0, utf8: 1, base64: 2, utf16le: 3, latin1: 4, hex: 5, buffer: 6, base64url: 7 };
  var ENCODING_NAMES = Object.keys(ENCODING_VALUES);
  var nodeBindings = Object.create(null);
  function nodeBinding(name) {
    return nodeBindings[name] || (nodeBindings[name] = nodeBindingOf[name]());
  }
  var nodeBindingOf = {
    config: function () {
      return { hasIntl: true };
    },
    trace_events: function () {
      return { trace: function () {} };
    },
    inspector: function () {
      return { console: {} };
    },
    icu: function () {
      return {
        // Columns: what sits on another letter takes none, as Thai vowels above and
        // below do; an ideograph or an emoji takes two.
        getStringWidth: function (text) {
          var w = 0;
          for (var ch of text) {
            var c = ch.codePointAt(0);
            if (c < 32 || (c >= 127 && c < 160) || (c >= 768 && /[\p{Mn}\p{Me}\p{Cf}]/u.test(ch))) continue;
            w += c >= 4352 && (c <= 4447 || (c >= 11904 && c <= 42191 && c !== 12351) || (c >= 43360 && c <= 43391) || (c >= 44032 && c <= 55203) ||
              (c >= 63744 && c <= 64255) || (c >= 65072 && c <= 65135) || (c >= 65281 && c <= 65376) || (c >= 65504 && c <= 65510) ||
              /\p{Emoji_Presentation}/u.test(ch) || (c >= 131072 && c <= 262141)) ? 2 : 1;
          }
          return w;
        },
        icuErrName: function () {
          return 'U_ILLEGAL_ARGUMENT_ERROR';
        },
        transcode: function (source, from, to) {
          var B = G.Buffer;
          var text = B.from(source.buffer, source.byteOffset, source.byteLength).toString(from);
          if (to === 'latin1' || to === 'binary' || to === 'ascii') {
            var most = to === 'ascii' ? 127 : 255;
            text = Array.from(text, function (ch) {
              return ch.codePointAt(0) > most ? '?' : ch;
            }).join('');
          }
          return B.from(text, to);
        },
      };
    },
    util: function () {
      return {
        constants: { ALL_PROPERTIES: 0, ONLY_ENUMERABLE: 2, SKIP_SYMBOLS: 16, kPending: 0, kFulfilled: 1, kRejected: 2 },
        privateSymbols: { untransferable_object_private_symbol: Symbol('untransferable') },
        getOwnNonIndexProperties: N.ownNonIndex,
        getPromiseDetails: N.promiseDetails,
        getProxyDetails: function (v, whole) {
          if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return undefined;
          var d = N.proxyDetails(v);
          return d === undefined ? undefined : whole === undefined || whole ? d : d[0];
        },
        previewEntries: function (v, both) {
          if (v === null || typeof v !== 'object') return undefined;
          var d = N.previewEntries(v);
          return d === undefined ? undefined : both ? d : d[0];
        },
        getConstructorName: N.constructorName,
        getExternalValue: function () {
          return 0n;
        },
        // `new Buffer()` is told off only outside node_modules, and here nowhere.
        isInsideNodeModules: function () {
          return true;
        },
      };
    },
    buffer: nodeBufferBinding,
  };

  // The work under `Buffer`: text to bytes and back, search, compare. The host does
  // what has to look at every byte.
  function nodeBufferBinding() {
    var codes = nodeErrorsModule().codes;
    // The three words the host reads bytes by. It takes an ArrayBuffer only.
    function part(v) {
      if (v.buffer instanceof ArrayBuffer) return [v.buffer, v.byteOffset, v.byteLength];
      var copy = new Uint8Array(v.byteLength);
      copy.set(new Uint8Array(v.buffer, v.byteOffset, v.byteLength));
      return [copy.buffer, 0, copy.byteLength];
    }
    function bytesOf(v) {
      return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    }
    function hexOf(s) {
      var out = new Uint8Array(s.length >> 1);
      for (var i = 0; i < out.length; i++) {
        var a = nibble(s.charCodeAt(i * 2));
        var b = nibble(s.charCodeAt(i * 2 + 1));
        if (a < 0 || b < 0) return out.subarray(0, i);
        out[i] = (a << 4) | b;
      }
      return out;
    }
    function nibble(c) {
      return c >= 48 && c <= 57 ? c - 48 : c >= 97 && c <= 102 ? c - 87 : c >= 65 && c <= 70 ? c - 55 : -1;
    }
    var SIX = null;
    // Node's reading of base64: both alphabets, what is neither is skipped, and `=`
    // is the end.
    function base64Of(s) {
      if (Uint8Array.fromBase64) {
        try {
          return Uint8Array.fromBase64(s, { lastChunkHandling: 'loose' });
        } catch (e) {
          /* the patient way */
        }
      }
      if (!SIX) {
        SIX = new Int8Array(128).fill(-1);
        for (var k = 0; k < 64; k++) SIX['ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'.charCodeAt(k)] = k;
        SIX[45] = 62;
        SIX[95] = 63;
      }
      var out = new Uint8Array(((s.length * 3) >> 2) + 3);
      var n = 0;
      var held = 0;
      var bits = 0;
      for (var i = 0; i < s.length; i++) {
        var c = s.charCodeAt(i);
        if (c === 61) break;
        var v = c < 128 ? SIX[c] : -1;
        if (v < 0) continue;
        held = ((held << 6) | v) & 0xffffff;
        bits += 6;
        if (bits >= 8) {
          bits -= 8;
          out[n++] = (held >> bits) & 255;
        }
      }
      return out.subarray(0, n);
    }
    function utf16Of(s) {
      var out = new Uint8Array(s.length * 2);
      for (var i = 0; i < s.length; i++) {
        var c = s.charCodeAt(i);
        out[i * 2] = c;
        out[i * 2 + 1] = c >> 8;
      }
      return out;
    }
    function encode(s, enc) {
      switch (enc) {
        case 'utf8': return new Uint8Array(N.utf8Encode(s));
        case 'utf16le': return utf16Of(s);
        case 'latin1':
        case 'ascii': return new Uint8Array(N.latin1Encode(s));
        case 'hex': return hexOf(s);
        default: return base64Of(s);
      }
    }
    // Puts the bytes at `offset`, no more than `length`, and no half of a character.
    function put(buf, s, offset, length, enc) {
      if (typeof s !== 'string') throw new codes.ERR_INVALID_ARG_TYPE('argument', 'string', s);
      if (offset === undefined) offset = 0;
      if (offset > buf.byteLength) throw new codes.ERR_BUFFER_OUT_OF_BOUNDS('offset');
      var room = buf.byteLength - offset;
      if (length === undefined || length > room) length = room;
      if (length <= 0 || s.length === 0) return 0;
      // The start of a long text is enough for a small room.
      if (enc !== 'base64' && enc !== 'base64url' && s.length > length * 2 + 2) s = s.slice(0, length * 2 + 2);
      var bytes = encode(s, enc);
      var n = Math.min(bytes.length, length);
      if (enc === 'utf8') while (n > 0 && n < bytes.length && (bytes[n] & 0xc0) === 0x80) n--;
      else if (enc === 'utf16le') n -= n % 2;
      bytesOf(buf).set(n === bytes.length ? bytes : bytes.subarray(0, n), offset);
      return n;
    }
    function writes(enc) {
      return function (s, offset, length) {
        return put(this, s, offset, length, enc);
      };
    }
    function writesTo(enc) {
      return function (buf, s, offset, length) {
        return put(buf, s, offset, length, enc);
      };
    }
    function slices(read) {
      return function (start, end) {
        var size = this.byteLength;
        start = start === undefined ? 0 : Math.trunc(start) || 0;
        end = end === undefined ? size : Math.trunc(end) || 0;
        if (end < start) end = start;
        if (start < 0 || start > size || end > size) throw new codes.ERR_OUT_OF_RANGE('Index', 'inside the buffer', end);
        if (start === end) return '';
        return read(new Uint8Array(this.buffer, this.byteOffset + start, end - start));
      };
    }
    function latin1(u8) {
      var p = part(u8);
      return N.latin1Decode(p[0], p[1], p[2]);
    }
    function utf16(u8) {
      var out = '';
      var n = u8.length >> 1;
      var units = new Uint16Array(n);
      new Uint8Array(units.buffer).set(u8.subarray(0, n * 2));
      for (var i = 0; i < n; i += 8192) out += String.fromCharCode.apply(null, units.subarray(i, i + 8192));
      return out;
    }
    // Where a search starts, by node's rule for an offset past either end.
    function startOf(size, offset, needle, forward) {
      if (offset < 0) {
        if (offset + size >= 0) return size + offset;
        return forward || needle === 0 ? 0 : -1;
      }
      if (offset + needle <= size) return offset;
      if (needle === 0) return size;
      return forward ? -1 : size - 1;
    }
    function find(buf, needle, offset, enc, forward) {
      var size = buf.byteLength;
      var at = startOf(size, offset, needle.byteLength, forward);
      if (needle.byteLength === 0) return at;
      if (size === 0 || at < 0 || (forward && needle.byteLength + at > size) || needle.byteLength > size) return -1;
      var step = enc === ENCODING_VALUES.utf16le ? 2 : 1;
      if (step === 2 && (size < 2 || needle.byteLength < 2)) return -1;
      var a = part(buf);
      var b = part(needle);
      return N.bytesFind(a[0], a[1], a[2], b[0], b[1], b[2], at, forward, step);
    }
    function compare(a, b) {
      var x = part(a);
      var y = part(b);
      return N.bytesCompare(x[0], x[1], x[2], y[0], y[1], y[2]);
    }
    function swaps(size) {
      return function (buf) {
        var u8 = bytesOf(buf);
        for (var i = 0; i + size <= u8.length; i += size) u8.subarray(i, i + size).reverse();
        return buf;
      };
    }
    return {
      kMaxLength: 9007199254740991,
      kStringMaxLength: 536870888,
      atob: G.atob,
      btoa: G.btoa,
      byteLengthUtf8: N.utf8Length,
      compare: compare,
      compareOffset: function (source, target, targetStart, sourceStart, targetLength, sourceLength) {
        if (sourceStart > source.byteLength) throw new codes.ERR_OUT_OF_RANGE('sourceStart', '<= ' + source.byteLength, sourceStart);
        if (targetStart > target.byteLength) throw new codes.ERR_OUT_OF_RANGE('targetStart', '<= ' + target.byteLength, targetStart);
        var a = bytesOf(source).subarray(sourceStart, sourceStart + sourceLength);
        var b = bytesOf(target).subarray(targetStart, targetStart + targetLength);
        return compare(a, b);
      },
      copy: function (source, target, targetStart, sourceStart, n) {
        bytesOf(target).set(new Uint8Array(source.buffer, source.byteOffset + sourceStart, n), targetStart);
      },
      fill: function (buf, value, offset, end, enc) {
        if (offset < 0 || end > buf.byteLength) return -2;
        if (offset >= end) return;
        var u8 = bytesOf(buf).subarray(offset, end);
        var bytes;
        if (typeof value === 'string') bytes = encode(value, nodeRequire('internal/util').normalizeEncoding(enc) || 'utf8');
        else if (ArrayBuffer.isView(value)) bytes = bytesOf(value).slice();
        else {
          u8.fill(value & 255);
          return;
        }
        if (bytes.length === 0) return -1;
        var n = Math.min(bytes.length, u8.length);
        u8.set(bytes.subarray(0, n));
        while (n < u8.length) {
          u8.copyWithin(n, 0, Math.min(n, u8.length - n));
          n *= 2;
        }
      },
      isAscii: function (v) {
        var u8 = v.buffer ? bytesOf(v) : new Uint8Array(v);
        for (var i = 0; i < u8.length; i++) if (u8[i] > 127) return false;
        return true;
      },
      isUtf8: function (v) {
        try {
          new G.TextDecoder('utf-8', { fatal: true }).decode(v);
          return true;
        } catch (e) {
          return false;
        }
      },
      indexOfString: function (buf, s, offset, enc, forward) {
        return find(buf, encode(s, ENCODING_NAMES[enc]), offset, enc, forward);
      },
      indexOfBuffer: find,
      indexOfNumber: function (buf, n, offset, forward) {
        return find(buf, Uint8Array.of(n & 255), offset, 1, forward);
      },
      swap16: swaps(2),
      swap32: swaps(4),
      swap64: swaps(8),
      asciiSlice: slices(function (u8) {
        return latin1(
          u8.map(function (b) {
            return b & 127;
          })
        );
      }),
      latin1Slice: slices(latin1),
      utf8Slice: slices(function (u8) {
        var p = part(u8);
        return N.decodeUtf8(p[0], p[1], p[2]);
      }),
      ucs2Slice: slices(utf16),
      hexSlice: slices(function (u8) {
        return u8.toHex ? u8.toHex() : G.__aetoxHex.encode(u8);
      }),
      base64Slice: slices(function (u8) {
        return u8.toBase64 ? u8.toBase64() : G.__aetoxB64.encode(u8);
      }),
      base64urlSlice: slices(function (u8) {
        if (u8.toBase64) return u8.toBase64({ alphabet: 'base64url', omitPadding: true });
        return G.__aetoxB64.encode(u8).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
      }),
      base64Write: writes('base64'),
      base64urlWrite: writes('base64url'),
      hexWrite: writes('hex'),
      ucs2Write: writes('utf16le'),
      asciiWriteStatic: writesTo('latin1'),
      latin1WriteStatic: writesTo('latin1'),
      utf8WriteStatic: writesTo('utf8'),
      createUnsafeArrayBuffer: function (n) {
        return new ArrayBuffer(n);
      },
    };
  }

  // What a file is given in place of `nodeRequire`: `events` is wanted at load, and
  // the text of a value only in its error messages.
  var nodeAside = {
    events: function (name) {
      if (name !== 'internal/util/inspect') return nodeRequire(name);
      return {
        inspect: function (v, opts) {
          return nodeInspect(v, opts);
        },
        identicalSequenceRange: function (a, b) {
          return nodeRequire(name).identicalSequenceRange(a, b);
        },
      };
    },
  };
  nodeAside.buffer = nodeAside.events;

  var kEmptyObject = Object.freeze(Object.create(null));
  var nodeInside = {
    'internal/errors': nodeErrorsModule,
    'internal/validators': nodeValidators,
    'internal/webstreams/adapters': nodeWebAdapters,
    'internal/fs/promises': nodeFileHandles,
    'internal/util': function () {
      return {
        kEmptyObject: kEmptyObject,
        customInspectSymbol: Symbol.for('nodejs.util.inspect.custom'),
        kIsEncodingSymbol: Symbol('kIsEncoding'),
        encodingsMap: ENCODING_VALUES,
        normalizeEncoding: function (enc) {
          if (enc === undefined || enc === null || enc === '') return 'utf8';
          return DECODER_NAMES[typeof enc === 'string' ? enc.toLowerCase() : enc];
        },
        get isWindows() {
          return jobPlatform() === 'win32';
        },
        get isMacOS() {
          return jobPlatform() === 'darwin';
        },
        isError: function (e) {
          return !!(e !== null && typeof e === 'object' && N.valueKinds(e) & KINDS.nativeError) || e instanceof Error;
        },
        join: function (list, by) {
          return list.join(by);
        },
        removeColors: function (s) {
          return s.replace(/\u001b\[\d\d?m/g, '');
        },
        spliceOne: function (list, i) {
          for (; i + 1 < list.length; i++) list[i] = list[i + 1];
          list.pop();
        },
        setOwnProperty: function (to, key, value) {
          Object.defineProperty(to, key, { configurable: true, enumerable: true, value: value, writable: true });
        },
        getLazy: function (make) {
          var made;
          var done = false;
          return function () {
            if (!done) {
              made = make();
              done = true;
            }
            return made;
          };
        },
        lazyDOMException: function (message, name) {
          return new G.DOMException(message, name);
        },
        emitExperimentalWarning: function () {},
        defineLazyProperties: function (to, from, names) {
          names.forEach(function (key) {
            Object.defineProperty(to, key, {
              configurable: true,
              enumerable: true,
              get: function () {
                return nodeRequire(from)[key];
              },
              set: function (v) {
                Object.defineProperty(to, key, { configurable: true, enumerable: true, value: v, writable: true });
              },
            });
          });
        },
        SymbolDispose: Symbol.dispose,
        SymbolAsyncDispose: Symbol.asyncDispose,
        promisify: { custom: Symbol.for('nodejs.util.promisify.custom') },
        once: function (fn) {
          var called = false;
          return function () {
            if (called) return undefined;
            called = true;
            return fn.apply(this, arguments);
          };
        },
        deprecate: function (fn) {
          return fn;
        },
      };
    },
    'internal/util/debuglog': function () {
      return Object.assign(nodeTimes(), {
        debuglog: function () {
          return function () {};
        },
      });
    },
    'internal/util/types': nodeTypes,
    'internal/options': function () {
      return {
        getOptionValue: function () {
          return undefined;
        },
      };
    },
    'internal/bootstrap/realm': function () {
      return {
        BuiltinModule: {
          exists: function (name) {
            return !!nodeLib[name] || builtinList.indexOf(name) >= 0;
          },
        },
      };
    },
    'internal/errors/error_source': function () {
      return {
        // The text of the failed `assert(...)`: read from the source by its line.
        getErrorSourceExpression: function () {
          return undefined;
        },
      };
    },
    'internal/util/colors': function () {
      return {
        blue: '', green: '', white: '', yellow: '', red: '', gray: '', clear: '', reset: '', hasColors: false,
        shouldColorize: function () {
          return false;
        },
        refresh: function () {},
      };
    },
    'internal/crypto/util': function () {
      return {};
    },
    'internal/events/symbols': function () {
      return { kFirstEventParam: Symbol('kFirstEventParam') };
    },
    'internal/deps/minimatch/index': function () {
      return {};
    },
    'internal/readline/callbacks': function () {
      return { cursorTo: function () {}, clearScreenDown: function () {} };
    },
    'internal/v8/startup_snapshot': function () {
      return {
        namespace: {
          addSerializeCallback: function () {},
          isBuildingSnapshot: function () {
            return false;
          },
        },
      };
    },
    'internal/file': function () {
      return { File: G.File };
    },
    'internal/blob': function () {
      return {
        Blob: G.Blob,
        resolveObjectURL: function (id) {
          return G.__aetoxObjectUrl ? G.__aetoxObjectUrl(id) : undefined;
        },
        isBlob: function (v) {
          return !!G.Blob && v instanceof G.Blob;
        },
      };
    },
    'internal/encoding': function () {
      return { TextDecoder: G.TextDecoder };
    },
    'internal/abort_controller': function () {
      return { AbortController: G.AbortController, AbortSignal: G.AbortSignal };
    },
    'internal/event_target': function () {
      var kEvents = Symbol('kEvents');
      if (G.EventTarget && !(kEvents in G.EventTarget.prototype)) {
        Object.defineProperty(G.EventTarget.prototype, kEvents, {
          value: { get: function () { return undefined; } },
        });
      }
      return {
        kEvents: kEvents,
        kMaxEventTargetListeners: Symbol('kMaxEventTargetListeners'),
        kMaxEventTargetListenersWarned: Symbol('kMaxEventTargetListenersWarned'),
        kWeakHandler: Symbol('kWeak'),
        kResistStopPropagation: Symbol('kResistStopPropagation'),
        isEventTarget: function (v) {
          return !!G.EventTarget && v instanceof G.EventTarget;
        },
      };
    },
    'internal/process/task_queues': function () {
      return { queueMicrotask: G.queueMicrotask };
    },
    'internal/assert': function () {
      return function (ok, message) {
        if (!ok) throw new Error(message || 'assertion failed');
      };
    },
    'internal/url': function () {
      return {
        isURL: function (v) {
          return !!(v && v.href && v.protocol && v.auth === undefined && v.path === undefined);
        },
        toPathIfFileURL: function (v) {
          return v !== null && typeof v === 'object' && v.href && v.protocol ? G.__aetoxBuiltins.url.fileURLToPath(v) : v;
        },
      };
    },
    'internal/fs/utils': function () {
      var codes = nodeErrorsModule().codes;
      return {
        copyObject: function (source) {
          var out = {};
          for (var k in source) out[k] = source[k];
          return out;
        },
        getOptions: function (options, otherwise) {
          if (options === null || options === undefined || typeof options === 'function') return otherwise || kEmptyObject;
          if (typeof options === 'string') options = { encoding: options };
          else if (typeof options !== 'object') {
            throw new codes.ERR_INVALID_ARG_TYPE('options', ['string', 'Object'], options);
          }
          if (options.encoding && options.encoding !== 'buffer' && !G.Buffer.isEncoding(options.encoding)) {
            throw new codes.ERR_INVALID_ARG_VALUE('encoding', options.encoding, 'is invalid encoding');
          }
          if (options.signal !== undefined) nodeRequire('internal/validators').validateAbortSignal(options.signal, 'options.signal');
          return options;
        },
        getValidatedFd: function (fd, name) {
          if (Object.is(fd, -0)) return 0;
          nodeRequire('internal/validators').validateInteger(fd, name || 'fd', 0, 2147483647);
          return fd;
        },
        validatePath: function (path, name) {
          name = name || 'path';
          if (typeof path !== 'string' && !(path instanceof Uint8Array)) {
            throw new codes.ERR_INVALID_ARG_TYPE(name, ['string', 'Buffer', 'URL'], path);
          }
          if (typeof path === 'string' ? path.indexOf('\0') >= 0 : path.indexOf(0) >= 0) {
            throw new codes.ERR_INVALID_ARG_VALUE(name, path, 'must be a string, Uint8Array, or URL without null bytes');
          }
        },
      };
    },
  };

