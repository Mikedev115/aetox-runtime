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

  // ---- the rest of Node's util surface -------------------------------------
  //
  // Node's `node:util` answers forty-nine names and this runtime answered
  // nineteen. What the thirty added here are:
  //
  //   * real, and computed from what the runtime already knows — the type
  //     predicates, `parseEnv`, `MIMEType`/`MIMEParams`, `diff`, `parseEnv`;
  //   * the libuv error table, which is a table of numbers and belongs with the
  //     runtime rather than with libuv we do not link;
  //   * the `_`-prefixed internals Node's fs and net call to build the error a
  //     caller sees, which packages that wrap fs also call.
  //
  // `getCallSites` is answered from V8's own frames when they are reachable and
  // from the stack text when they are not, so the fields Node documents
  // (`functionName`, `scriptName`, `lineNumber`, `columnNumber`) are the same
  // names with the same numbers.

  function utilIsBuffer(v) {
    return !!(G.Buffer && typeof G.Buffer.isBuffer === 'function' && G.Buffer.isBuffer(v));
  }

  function utilIsError(v) {
    return v instanceof Error || Object.prototype.toString.call(v) === '[object Error]';
  }

  function utilIsPrimitive(v) {
    return v === null || (typeof v !== 'object' && typeof v !== 'function');
  }

  // libuv's error numbers and their text, the pair Node's `getSystemErrorMap`
  // is made of. The numbers are libuv's `uv_errno_t` (negative, the same on
  // every platform) and the text is `uv_strerror`'s, taken from Node 22.23.2's
  // map on Windows 11 x64. A code that is not in the table answers undefined,
  // which is what Node answers for a code it does not know.
  var UTIL_ERRNO = {
    "-4095": ["EOF", "end of file"], "-4094": ["UNKNOWN", "unknown error"],
    "-4093": ["E2BIG", "argument list too long"],
    "-4092": ["EACCES", "permission denied"],
    "-4091": ["EADDRINUSE", "address already in use"],
    "-4090": ["EADDRNOTAVAIL", "address not available"],
    "-4089": ["EAFNOSUPPORT", "address family not supported"],
    "-4088": ["EAGAIN", "resource temporarily unavailable"],
    "-4084": ["EALREADY", "connection already in progress"],
    "-4083": ["EBADF", "bad file descriptor"],
    "-4082": ["EBUSY", "resource busy or locked"],
    "-4081": ["ECANCELED", "operation canceled"],
    "-4080": ["ECHARSET", "invalid Unicode character"],
    "-4079": ["ECONNABORTED", "software caused connection abort"],
    "-4078": ["ECONNREFUSED", "connection refused"],
    "-4077": ["ECONNRESET", "connection reset by peer"],
    "-4076": ["EDESTADDRREQ", "destination address required"],
    "-4075": ["EEXIST", "file already exists"],
    "-4074": ["EFAULT", "bad address in system call argument"],
    "-4073": ["EHOSTUNREACH", "host is unreachable"],
    "-4072": ["EINTR", "interrupted system call"],
    "-4071": ["EINVAL", "invalid argument"], "-4070": ["EIO", "i/o error"],
    "-4069": ["EISCONN", "socket is already connected"],
    "-4068": ["EISDIR", "illegal operation on a directory"],
    "-4067": ["ELOOP", "too many symbolic links encountered"],
    "-4066": ["EMFILE", "too many open files"],
    "-4065": ["EMSGSIZE", "message too long"],
    "-4064": ["ENAMETOOLONG", "name too long"],
    "-4063": ["ENETDOWN", "network is down"],
    "-4062": ["ENETUNREACH", "network is unreachable"],
    "-4061": ["ENFILE", "file table overflow"],
    "-4060": ["ENOBUFS", "no buffer space available"],
    "-4059": ["ENODEV", "no such device"],
    "-4058": ["ENOENT", "no such file or directory"],
    "-4057": ["ENOMEM", "not enough memory"],
    "-4056": ["ENONET", "machine is not on the network"],
    "-4055": ["ENOSPC", "no space left on device"],
    "-4054": ["ENOSYS", "function not implemented"],
    "-4053": ["ENOTCONN", "socket is not connected"],
    "-4052": ["ENOTDIR", "not a directory"],
    "-4051": ["ENOTEMPTY", "directory not empty"],
    "-4050": ["ENOTSOCK", "socket operation on non-socket"],
    "-4049": ["ENOTSUP", "operation not supported on socket"],
    "-4048": ["EPERM", "operation not permitted"],
    "-4047": ["EPIPE", "broken pipe"], "-4046": ["EPROTO", "protocol error"],
    "-4045": ["EPROTONOSUPPORT", "protocol not supported"],
    "-4044": ["EPROTOTYPE", "protocol wrong type for socket"],
    "-4043": ["EROFS", "read-only file system"],
    "-4042": ["ESHUTDOWN", "cannot send after transport endpoint shutdown"],
    "-4041": ["ESPIPE", "invalid seek"], "-4040": ["ESRCH", "no such process"],
    "-4039": ["ETIMEDOUT", "connection timed out"],
    "-4038": ["ETXTBSY", "text file is busy"],
    "-4037": ["EXDEV", "cross-device link not permitted"],
    "-4036": ["EFBIG", "file too large"],
    "-4035": ["ENOPROTOOPT", "protocol not available"],
    "-4034": ["ERANGE", "result too large"],
    "-4033": ["ENXIO", "no such device or address"],
    "-4032": ["EMLINK", "too many links"], "-4031": ["EHOSTDOWN", "host is down"],
    "-4030": ["EREMOTEIO", "remote I/O error"],
    "-4029": ["ENOTTY", "inappropriate ioctl for device"],
    "-4028": ["EFTYPE", "inappropriate file type or format"],
    "-4027": ["EILSEQ", "illegal byte sequence"],
    "-4026": ["EOVERFLOW", "value too large for defined data type"],
    "-4025": ["ESOCKTNOSUPPORT", "socket type not supported"],
    "-4024": ["ENODATA", "no data available"],
    "-4023": ["EUNATCH", "protocol driver not attached"],
    "-4022": ["ENOEXEC", "exec format error"],
    "-3014": ["EAI_PROTOCOL", "resolved protocol is unknown"],
    "-3013": ["EAI_BADHINTS", "invalid value for hints"],
    "-3011": ["EAI_SOCKTYPE", "socket type not supported"],
    "-3010": ["EAI_SERVICE", "service not available for socket type"],
    "-3009": ["EAI_OVERFLOW", "argument buffer overflow"],
    "-3008": ["EAI_NONAME", "unknown node or service"],
    "-3007": ["EAI_NODATA", "no address"], "-3006": ["EAI_MEMORY", "out of memory"],
    "-3005": ["EAI_FAMILY", "ai_family not supported"],
    "-3004": ["EAI_FAIL", "permanent failure"],
    "-3003": ["EAI_CANCELED", "request canceled"],
    "-3002": ["EAI_BADFLAGS", "bad ai_flags value"],
    "-3001": ["EAI_AGAIN", "temporary failure"],
    "-3000": ["EAI_ADDRFAMILY", "address family not supported"],
  };

  function utilSystemErrorName(code) {
    var row = UTIL_ERRNO[code];
    return row ? row[0] : null;
  }

  function utilSystemErrorMessage(code) {
    var row = UTIL_ERRNO[code];
    return row ? row[1] : null;
  }

  // `_errnoException(err, syscall, original)` and its host/port sibling are how
  // Node's fs and net turn a libuv failure into the Error a caller inspects:
  // the number in `errno`, the name in `code`, the call in `syscall`, and the
  // address and port when there is one.
  function utilCheckErrno(code) {
    if (!Number.isInteger(code) || code >= 0) {
      var e = new RangeError(
        'The value of "err" is out of range. It must be a negative integer. Received ' +
          String(code)
      );
      e.code = 'ERR_OUT_OF_RANGE';
      throw e;
    }
  }

  function utilErrnoName(code) {
    // Node names a number it has no text for `Unknown system error N` rather
    // than leaving `code` empty, and that string is what a caller prints.
    var name = utilSystemErrorName(code);
    return name === null ? 'Unknown system error ' + code : name;
  }

  function utilErrnoException(err, syscall, original) {
    if (typeof err !== 'number') {
      var bad = new TypeError(
        'The "err" argument must be of type number. Received type ' + typeof err
      );
      bad.code = 'ERR_INVALID_ARG_TYPE';
      throw bad;
    }
    var name = utilErrnoName(err);
    var text = syscall + ' ' + name + (original === undefined ? '' : ' ' + original);
    var e = new Error(text);
    e.errno = err;
    e.code = name;
    e.syscall = syscall;
    return e;
  }

  function utilExceptionWithHostPort(err, syscall, address, port) {
    if (typeof err !== 'number') {
      var bad = new TypeError(
        'The "err" argument must be of type number. Received type ' + typeof err
      );
      bad.code = 'ERR_INVALID_ARG_TYPE';
      throw bad;
    }
    var name = utilErrnoName(err);
    var where = port ? address + ':' + port : String(address);
    var e = new Error(syscall + ' ' + name + ' ' + where);
    e.errno = err;
    e.code = name;
    e.syscall = syscall;
    if (address !== undefined) e.address = String(address);
    if (port !== undefined) e.port = port;
    return e;
  }

  // The deprecated `util.debug`/`util.log`: one line to stderr, `log` with the
  // wall clock in front of it. Node marks both deprecated and they print all
  // the same.
  function utilDebug() {
    var text = utilFormat(Array.prototype.slice.call(arguments));
    N.eprint(text + '\n');
  }

  function utilLog() {
    var d = new Date();
    var hh = String(d.getHours());
    var mm = String(d.getMinutes());
    var ss = String(d.getSeconds());
    var text = utilFormat(Array.prototype.slice.call(arguments));
    N.eprint(
      (hh.length < 2 ? '0' + hh : hh) +
        ':' +
        (mm.length < 2 ? '0' + mm : mm) +
        ':' +
        (ss.length < 2 ? '0' + ss : ss) +
        ' - ' +
        text +
        '\n'
    );
  }

  // Node's `util.diff(actual, expected)` is the string diff `assert` prints: a
  // list of `[change, text]`, 0 for text both sides have, 1 for text only
  // `actual` has, -1 for text only `expected` has. Equal strings answer `[]`.
  //
  // The chunking is per code unit, which is what Node's own answers for a
  // one-line pair; where a longer run is common Node groups it and this does
  // not, so a caller that reassembles the 0/1/-1 parts gets the same two
  // strings but not necessarily the same number of pieces.
  function utilDiff(actual, expected) {
    if (typeof actual !== 'string') {
      throw new TypeError(
        'The "actual[0]" argument must be of type string. Received type ' +
          (actual === null ? 'null' : typeof actual)
      );
    }
    if (typeof expected !== 'string') {
      throw new TypeError('The "expected[0]" argument must be of type string.');
    }
    if (actual === expected) return [];
    var a = actual;
    var b = expected;
    var la = a.length;
    var lb = b.length;
    // Longest common subsequence, bottom-up: the table decides which side a
    // difference is charged to.
    var table = [];
    var i;
    var j;
    for (i = 0; i <= la; i++) {
      table.push(new Array(lb + 1).fill(0));
    }
    for (i = la - 1; i >= 0; i--) {
      for (j = lb - 1; j >= 0; j--) {
        table[i][j] =
          a.charCodeAt(i) === b.charCodeAt(j)
            ? table[i + 1][j + 1] + 1
            : Math.max(table[i + 1][j], table[i][j + 1]);
      }
    }
    var out = [];
    i = 0;
    j = 0;
    while (i < la || j < lb) {
      if (i < la && j < lb && a.charCodeAt(i) === b.charCodeAt(j)) {
        out.push([0, a[i]]);
        i++;
        j++;
      } else if (j >= lb || (i < la && table[i + 1][j] > table[i][j + 1])) {
        out.push([1, a[i]]);
        i++;
      } else if (i >= la || table[i][j + 1] > table[i + 1][j]) {
        out.push([-1, b[j]]);
        j++;
      } else {
        // A replacement: the caller's text first, then what it replaced it
        // with, which is the order Node's diff prints.
        out.push([1, a[i]]);
        out.push([-1, b[j]]);
        i++;
        j++;
      }
    }
    return out;
  }

  // A frame of the current stack, in the shape `util.getCallSites` documents.
  // V8 hands CallSite objects to `Error.prepareStackTrace`; where that hook is
  // not available the stack text is parsed, which loses `scriptId` and the
  // column of a frame without one.
  //
  // `boundary` is the public function the caller came through: dropping it (and
  // this one) with `Error.captureStackTrace` is what makes frame 0 the caller's
  // own frame, which is what Node's numbering means.
  function utilCallSitesAt(frameCount, boundary) {
    var limit = frameCount === undefined ? 10 : Number(frameCount);
    if (!(limit >= 1 && limit <= 200)) {
      throw new RangeError(
        'The value of "frameCount" is out of range. It must be >= 1 && <= 200. Received ' +
          String(frameCount)
      );
    }
    var out = [];
    var saved = Error.prepareStackTrace;
    var frames = null;
    try {
      Error.prepareStackTrace = function (err, callsites) {
        return callsites;
      };
      var holder = new Error();
      if (typeof Error.captureStackTrace === 'function') {
        Error.captureStackTrace(holder, boundary);
      }
      var raw = holder.stack;
      if (Array.isArray(raw)) frames = raw;
    } catch (e) {
      frames = null;
    } finally {
      Error.prepareStackTrace = saved;
    }
    if (frames) {
      for (var i = 0; i < frames.length && out.length < limit; i++) {
        var f = frames[i];
        var column = Number(f.getColumnNumber() || 0);
        out.push({
          functionName: String(f.getFunctionName() || ''),
          scriptName: String(f.getFileName() || ''),
          lineNumber: Number(f.getLineNumber() || 0),
          columnNumber: column,
          column: column,
        });
      }
      return out;
    }
    // No CallSite objects: the stack text, which names this function and the
    // one the caller came through on its first two lines.
    var lines = String(new Error().stack || '').split('\n');
    for (var k = 3; k < lines.length && out.length < limit; k++) {
      var m = /^\s*at\s+(.*?)\s+\((.*?):(\d+):(\d+)\)\s*$/.exec(lines[k]);
      if (!m) {
        m = /^\s*at\s+(.*?):(\d+):(\d+)\s*$/.exec(lines[k]);
        if (!m) continue;
        out.push({
          functionName: '',
          scriptName: m[1],
          lineNumber: Number(m[2]),
          columnNumber: Number(m[3]),
          column: Number(m[3]),
        });
        continue;
      }
      out.push({
        functionName: m[1],
        scriptName: m[2],
        lineNumber: Number(m[3]),
        columnNumber: Number(m[4]),
        column: Number(m[4]),
      });
    }
    return out;
  }

  function utilGetCallSites(frameCount) {
    return utilCallSitesAt(frameCount, utilGetCallSites);
  }

  function utilGetCallSite(frameCount) {
    return utilCallSitesAt(frameCount === undefined ? 1 : frameCount, utilGetCallSite);
  }

  // `util.parseEnv` reads `.env` text the way `--env-file` does: `export`
  // allowed, `#` comments on their own line, single-quoted values literal,
  // double-quoted values with the C escapes, unquoted values trimmed with a
  // `#` after whitespace ending them.
  function utilParseEnv(content) {
    var out = {};
    var lines = String(content).replace(/\r\n/g, '\n').split('\n');
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i];
      if (!line.trim() || /^\s*#/.test(line)) continue;
      var eq = line.indexOf('=');
      if (eq < 0) continue;
      var key = line.slice(0, eq).trim();
      if (key.slice(0, 7) === 'export ') key = key.slice(7).trim();
      if (!key) continue;
      var rest = line.slice(eq + 1);
      // Leading whitespace is not part of an unquoted value.
      rest = rest.replace(/^\s+/, '');
      var value;
      if (rest[0] === "'") {
        var close = rest.indexOf("'", 1);
        value = close < 0 ? rest.slice(1) : rest.slice(1, close);
      } else if (rest[0] === '"') {
        var end = -1;
        for (var q = 1; q < rest.length; q++) {
          if (rest[q] === '\\') {
            q++;
            continue;
          }
          if (rest[q] === '"') {
            end = q;
            break;
          }
        }
        var body = end < 0 ? rest.slice(1) : rest.slice(1, end);
        value = body.replace(/\\(.)/g, function (all, ch) {
          if (ch === 'n') return '\n';
          if (ch === 'r') return '\r';
          if (ch === 't') return '\t';
          if (ch === '\\') return '\\';
          if (ch === '"') return '"';
          return all;
        });
      } else {
        var hash = rest.search(/\s#/);
        value = (hash < 0 ? rest : rest.slice(0, hash)).replace(/\s+$/, '');
      }
      out[key] = value;
    }
    return out;
  }

  // WHATWG MIME, as `util.MIMEType`/`util.MIMEParams` publish it: a
  // Content-Type header parsed into `type`, `subtype`, `essence` and a
  // parameter map. The grammar is the HTML standard's, which is what a server
  // or a package reading `Content-Type` expects to be able to trust.
  function UtilMimeParams() {
    this._map = new Map();
  }
  UtilMimeParams.prototype['delete'] = function (name) {
    this._map['delete'](String(name));
  };
  UtilMimeParams.prototype.get = function (name) {
    var v = this._map.get(String(name));
    return v === undefined ? null : v;
  };
  UtilMimeParams.prototype.has = function (name) {
    return this._map.has(String(name));
  };
  UtilMimeParams.prototype.set = function (name, value) {
    this._map.set(String(name), String(value));
  };
  UtilMimeParams.prototype.entries = function () {
    return this._map.entries();
  };
  UtilMimeParams.prototype.keys = function () {
    return this._map.keys();
  };
  UtilMimeParams.prototype.values = function () {
    return this._map.values();
  };
  UtilMimeParams.prototype[Symbol.iterator] = function () {
    return this._map.entries();
  };
  UtilMimeParams.prototype.toString = function () {
    var parts = [];
    this._map.forEach(function (value, name) {
      parts.push(name + '=' + value);
    });
    return parts.join(';');
  };
  UtilMimeParams.prototype.toJSON = function () {
    return this.toString();
  };

  function utilMimeFail(input) {
    var e = new TypeError(
      'Failed to parse "' + String(input) + '" as MIME type'
    );
    e.code = 'ERR_INVALID_MIME_SYNTAX';
    return e;
  }

  function UtilMimeType(input) {
    var s = String(input).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, '');
    var m = /^([!#$%&'*+.^_`|~0-9A-Za-z-]+)\/([!#$%&'*+.^_`|~0-9A-Za-z-]+)[\t\n\r ]*(.*)$/.exec(
      s
    );
    if (!m) throw utilMimeFail(input);
    this._type = m[1].toLowerCase();
    this._subtype = m[2].toLowerCase();
    this._params = new UtilMimeParams();
    var rest = m[3];
    var re =
      /;[ \t\n\r]*([!#$%&'*+.^_`|~0-9A-Za-z-]+)=("(?:[^"\\]|\\.)*"|[!#$%&'*+.^_`|~0-9A-Za-z-]*)/g;
    var seen = null;
    while ((seen = re.exec(rest))) {
      var name = seen[1].toLowerCase();
      var raw = seen[2];
      if (raw[0] === '"') raw = raw.slice(1, -1).replace(/\\(.)/g, '$1');
      if (!this._params.has(name)) this._params.set(name, raw);
    }
    if (rest.replace(re, '').replace(/[\t\n\r ;]/g, '') !== '') {
      throw utilMimeFail(input);
    }
  }
  Object.defineProperties(UtilMimeType.prototype, {
    type: {
      get: function () {
        return this._type;
      },
      enumerable: true,
    },
    subtype: {
      get: function () {
        return this._subtype;
      },
      enumerable: true,
    },
    essence: {
      get: function () {
        return this._type + '/' + this._subtype;
      },
      enumerable: true,
    },
    params: {
      get: function () {
        return this._params;
      },
      enumerable: true,
    },
  });
  UtilMimeType.prototype.toString = function () {
    var out = this.essence;
    var extra = this._params.toString();
    return extra ? out + ';' + extra : out;
  };
  UtilMimeType.prototype.toJSON = function () {
    return this.toString();
  };

  // `transferableAbortSignal` marks a signal as transferable and answers the
  // same signal; `transferableAbortController` builds one already marked. The
  // mark is what a Worker postMessage looks for; the signal itself is the
  // ordinary one.
  var UTIL_TRANSFERABLE = Symbol.for('nodejs.transferable');
  function utilTransferableAbortSignal(signal) {
    if (!signal || typeof signal !== 'object') {
      throw new TypeError('The "signal" argument must be an instance of AbortSignal');
    }
    try {
      Object.defineProperty(signal, UTIL_TRANSFERABLE, {value: true, configurable: true});
    } catch (e) {
      /* a frozen signal keeps answering; only the mark is refused */
    }
    return signal;
  }

  function utilTransferableAbortController() {
    var controller = new AbortController();
    utilTransferableAbortSignal(controller.signal);
    return controller;
  }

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
    // libuv numbers are negative; a name for one is what Node answers, and a
    // number that is not one of libuv's still gets a printable name rather
    // than an empty string. A non-negative argument is out of range, as in
    // Node.
    getSystemErrorName: function (code) {
      utilCheckErrno(code);
      return utilErrnoName(code);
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

    // The `util.is*` predicates. Deprecated in Node 4 and still imported by
    // everything written before it: each is one `typeof`, and each answers
    // what Node's answers.
    isBoolean: function (v) {
      return typeof v === 'boolean';
    },
    isBuffer: utilIsBuffer,
    isDate: function (v) {
      return v instanceof Date;
    },
    isError: utilIsError,
    isFunction: function (v) {
      return typeof v === 'function';
    },
    isNull: function (v) {
      return v === null;
    },
    isNullOrUndefined: function (v) {
      return v === null || v === undefined;
    },
    isNumber: function (v) {
      return typeof v === 'number';
    },
    isObject: function (v) {
      return v !== null && typeof v === 'object';
    },
    isPrimitive: utilIsPrimitive,
    isRegExp: function (v) {
      return v instanceof RegExp;
    },
    isString: function (v) {
      return typeof v === 'string';
    },
    isSymbol: function (v) {
      return typeof v === 'symbol';
    },
    isUndefined: function (v) {
      return v === undefined;
    },

    // What Node's fs and net build their errors with. A package that wraps fs
    // (`graceful-fs`, `fs-extra`) calls these to re-shape an error it caught.
    _errnoException: utilErrnoException,
    _exceptionWithHostPort: utilExceptionWithHostPort,
    // `_extend(target, source)` is the shallow copy Node's own stream and
    // http used before spread existed: own enumerable keys, source wins.
    _extend: function (target, source) {
      if (source && typeof source === 'object') {
        var keys = Object.keys(source);
        for (var i = 0; i < keys.length; i++) target[keys[i]] = source[keys[i]];
      }
      return target;
    },

    debug: utilDebug,
    log: utilLog,
    diff: utilDiff,
    parseEnv: utilParseEnv,
    getCallSite: utilGetCallSite,
    getCallSites: utilGetCallSites,
    // libuv's error table in the shape Node publishes it: number -> [name,
    // text]. One map for the process, as in Node.
    getSystemErrorMap: (function () {
      var map = null;
      return function () {
        if (map !== null) return map;
        map = new Map();
        var codes = Object.keys(UTIL_ERRNO);
        for (var i = 0; i < codes.length; i++) {
          var row = UTIL_ERRNO[codes[i]];
          map.set(Number(codes[i]), [row[0], row[1]]);
        }
        return map;
      };
    })(),
    getSystemErrorMessage: function (code) {
      utilCheckErrno(code);
      var text = utilSystemErrorMessage(code);
      return text === null ? 'Unknown system error ' + code : text;
    },
    // `setTraceSigInt(true)` makes Node print a stack on SIGINT. A job has no
    // SIGINT handler to trace, so the switch is kept and changes nothing.
    setTraceSigInt: function () {},
    transferableAbortController: utilTransferableAbortController,
    transferableAbortSignal: utilTransferableAbortSignal,
    MIMEType: UtilMimeType,
    MIMEParams: UtilMimeParams,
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

