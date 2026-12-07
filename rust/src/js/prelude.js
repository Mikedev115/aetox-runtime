// Aetox runtime prelude — the Node/web surface over the native bridge.
// Installed as a classic script into the job's context before any module runs.
(function () {
  'use strict';
  var N = globalThis.__aetox;
  var G = globalThis;

  // ---------------------------------------------------------------- inspect
  var IDENT = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

  function quote(s) {
    var out = "'";
    for (var i = 0; i < s.length; i++) {
      var c = s[i];
      var code = s.charCodeAt(i);
      if (c === "'") out += "\\'";
      else if (c === '\\') out += '\\\\';
      else if (c === '\n') out += '\\n';
      else if (c === '\r') out += '\\r';
      else if (c === '\t') out += '\\t';
      else if (code < 0x20) out += '\\x' + code.toString(16).padStart(2, '0');
      else out += c;
    }
    return out + "'";
  }

  function isBufferLike(v) {
    return typeof Buffer !== 'undefined' && v instanceof Buffer;
  }

  function inspect(value, depth, seen) {
    if (depth === undefined) depth = 0;
    if (seen === undefined) seen = [];
    var t = typeof value;
    if (t === 'string') return depth === 0 ? value : quote(value);
    if (t === 'number') return Object.is(value, -0) ? '-0' : String(value);
    if (t === 'bigint') return String(value) + 'n';
    if (t === 'boolean' || t === 'undefined') return String(value);
    if (t === 'symbol') return String(value);
    if (t === 'function') {
      var nm = value.name;
      var src = Function.prototype.toString.call(value);
      if (/^class[\s{]/.test(src)) return nm ? '[class ' + nm + ']' : '[class (anonymous)]';
      return nm ? '[Function: ' + nm + ']' : '[Function (anonymous)]';
    }
    if (value === null) return 'null';
    var idx = seen.indexOf(value);
    if (idx >= 0) return '[Circular *' + (idx + 1) + ']';
    if (depth > 2) {
      if (Array.isArray(value)) return '[Array]';
      if (isBufferLike(value)) return '<Buffer>';
      return '[Object]';
    }
    seen = seen.concat([value]);
    var i;
    if (Array.isArray(value)) {
      if (value.length === 0) return '[]';
      var parts = [];
      var max = Math.min(value.length, 100);
      for (i = 0; i < max; i++) {
        parts.push(i in value ? inspect(value[i], depth + 1, seen) : '<empty item>');
      }
      if (value.length > max) parts.push('... ' + (value.length - max) + ' more items');
      return '[ ' + parts.join(', ') + ' ]';
    }
    if (isBufferLike(value)) {
      if (value.length === 0) return '<Buffer >';
      var hex = [];
      var n = Math.min(value.length, 50);
      for (i = 0; i < n; i++) hex.push((value[i] < 16 ? '0' : '') + value[i].toString(16));
      var tail = value.length > n ? ' ... ' + (value.length - n) + ' more bytes' : '';
      return '<Buffer ' + hex.join(' ') + tail + '>';
    }
    if (value instanceof Date) return isNaN(value.getTime()) ? 'Invalid Date' : value.toISOString();
    if (value instanceof RegExp) return String(value);
    if (value instanceof Error) return value.stack || (value.name + ': ' + value.message);
    if (value instanceof Map) {
      if (value.size === 0) return 'Map(0) {}';
      var mp = [];
      value.forEach(function (v, k) {
        mp.push(inspect(k, depth + 1, seen) + ' => ' + inspect(v, depth + 1, seen));
      });
      return 'Map(' + value.size + ') { ' + mp.join(', ') + ' }';
    }
    if (value instanceof Set) {
      if (value.size === 0) return 'Set(0) {}';
      var sp = [];
      value.forEach(function (v) {
        sp.push(inspect(v, depth + 1, seen));
      });
      return 'Set(' + value.size + ') { ' + sp.join(', ') + ' }';
    }
    if (ArrayBuffer.isView(value) && !isBufferLike(value)) {
      var tn = value.constructor ? value.constructor.name : 'TypedArray';
      var body = [];
      for (i = 0; i < value.length; i++) body.push(String(value[i]));
      return tn + '(' + value.length + ') [ ' + body.join(', ') + ' ]';
    }
    if (value instanceof ArrayBuffer) return 'ArrayBuffer { byteLength: ' + value.byteLength + ' }';
    var keys = Object.keys(value);
    var proto = Object.getPrototypeOf(value);
    var ctor = proto && proto.constructor && proto.constructor.name;
    var prefix = '';
    if (ctor && ctor !== 'Object') prefix = ctor + ' ';
    if (keys.length === 0) {
      return prefix ? prefix + '{}' : '{}';
    }
    var kv = [];
    for (i = 0; i < keys.length; i++) {
      var k = keys[i];
      var label = IDENT.test(k) ? k : quote(k);
      kv.push(label + ': ' + inspect(value[k], depth + 1, seen));
    }
    return prefix + '{ ' + kv.join(', ') + ' }';
  }

  // ---------------------------------------------------------------- format
  function format(args) {
    if (args.length === 0) return '';
    var first = args[0];
    if (typeof first !== 'string') {
      var p0 = [];
      for (var i = 0; i < args.length; i++) p0.push(inspect(args[i]));
      return p0.join(' ');
    }
    var out = '';
    var ai = 1;
    for (var j = 0; j < first.length; j++) {
      var c = first[j];
      if (c === '%' && j + 1 < first.length) {
        var d = first[j + 1];
        if (d === '%') {
          out += '%';
          j++;
          continue;
        }
        if ('sdifjoOc'.indexOf(d) >= 0 && ai < args.length) {
          var a = args[ai++];
          if (d === 's') out += typeof a === 'string' ? a : inspect(a);
          else if (d === 'd' || d === 'i') out += String(typeof a === 'bigint' ? a : Number(a));
          else if (d === 'f') out += String(parseFloat(a));
          else if (d === 'j') {
            try {
              out += JSON.stringify(a);
            } catch (e) {
              out += '[Circular]';
            }
          } else if (d === 'c') {
            /* css */
          } else out += inspect(a, 0);
          j++;
          continue;
        }
      }
      out += c;
    }
    for (; ai < args.length; ai++) {
      out += ' ' + (typeof args[ai] === 'string' ? args[ai] : inspect(args[ai]));
    }
    return out;
  }

  function emit(fn, text) {
    fn(text);
  }

  var console_ = {
    log: function () {
      emit(N.print, format(arguments));
    },
    info: function () {
      emit(N.print, format(arguments));
    },
    debug: function () {
      emit(N.print, format(arguments));
    },
    warn: function () {
      emit(N.eprint, format(arguments));
    },
    error: function () {
      emit(N.eprint, format(arguments));
    },
    trace: function () {
      var e = new Error(format(arguments));
      var lines = String(e.stack || '').split('\n');
      lines.shift();
      emit(N.eprint, 'Trace' + (arguments.length ? ': ' + format(arguments) : '') + lines.join('\n'));
    },
    dir: function (v) {
      emit(N.print, inspect(v));
    },
    assert: function (cond) {
      if (!cond) {
        var rest = Array.prototype.slice.call(arguments, 1);
        emit(N.eprint, 'Assertion failed' + (rest.length ? ': ' + format(rest) : ''));
      }
    },
    time: function () {},
    timeEnd: function () {},
    group: function () {
      emit(N.print, format(arguments));
    },
    groupEnd: function () {},
    table: function (v) {
      emit(N.print, inspect(v));
    },
    count: function () {},
  };
  G.console = console_;

  // ------------------------------------------------------------ text codecs
  function TextEncoderShim() {}
  TextEncoderShim.prototype.encoding = 'utf-8';
  TextEncoderShim.prototype.encode = function (s) {
    s = s === undefined ? '' : String(s);
    var bytes = [];
    for (var i = 0; i < s.length; i++) {
      var cp = s.codePointAt(i);
      if (cp > 0xffff) i++;
      if (cp < 0x80) bytes.push(cp);
      else if (cp < 0x800) bytes.push(0xc0 | (cp >> 6), 0x80 | (cp & 63));
      else if (cp < 0x10000)
        bytes.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 63), 0x80 | (cp & 63));
      else
        bytes.push(
          0xf0 | (cp >> 18),
          0x80 | ((cp >> 12) & 63),
          0x80 | ((cp >> 6) & 63),
          0x80 | (cp & 63)
        );
    }
    return new Uint8Array(bytes);
  };
  G.TextEncoder = TextEncoderShim;

  function decodeUtf8(buf) {
    var out = '';
    var i = 0;
    while (i < buf.length) {
      var b = buf[i++];
      var cp;
      if (b < 0x80) cp = b;
      else if (b < 0xe0) cp = ((b & 31) << 6) | (buf[i++] & 63);
      else if (b < 0xf0) cp = ((b & 15) << 12) | ((buf[i++] & 63) << 6) | (buf[i++] & 63);
      else
        cp =
          ((b & 7) << 18) |
          ((buf[i++] & 63) << 12) |
          ((buf[i++] & 63) << 6) |
          (buf[i++] & 63);
      out += String.fromCodePoint(cp);
    }
    return out;
  }

  function TextDecoderShim(enc) {
    this.encoding = (enc || 'utf-8').toLowerCase();
  }
  TextDecoderShim.prototype.decode = function (buf) {
    if (buf === undefined || buf === null) return '';
    var u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength);
    if (this.encoding === 'utf-8' || this.encoding === 'utf8') return decodeUtf8(u8);
    if (this.encoding === 'hex') {
      var h = '';
      for (var i = 0; i < u8.length; i++) h += (u8[i] < 16 ? '0' : '') + u8[i].toString(16);
      return h;
    }
    return decodeUtf8(u8);
  };
  G.TextDecoder = TextDecoderShim;

  // ---------------------------------------------------------------- base64
  var B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  function b64encode(u8) {
    var out = '';
    for (var i = 0; i < u8.length; i += 3) {
      var b0 = u8[i];
      var b1 = i + 1 < u8.length ? u8[i + 1] : 0;
      var b2 = i + 2 < u8.length ? u8[i + 2] : 0;
      out += B64[b0 >> 2];
      out += B64[((b0 & 3) << 4) | (b1 >> 4)];
      out += i + 1 < u8.length ? B64[((b1 & 15) << 2) | (b2 >> 6)] : '=';
      out += i + 2 < u8.length ? B64[b2 & 63] : '=';
    }
    return out;
  }
  function b64decode(s) {
    s = String(s).replace(/[^A-Za-z0-9+/=]/g, '');
    var out = [];
    for (var i = 0; i < s.length; i += 4) {
      var c0 = B64.indexOf(s[i]);
      var c1 = B64.indexOf(s[i + 1]);
      var c2 = s[i + 2] === '=' ? -1 : B64.indexOf(s[i + 2]);
      var c3 = s[i + 3] === '=' ? -1 : B64.indexOf(s[i + 3]);
      out.push((c0 << 2) | (c1 >> 4));
      if (c2 >= 0) out.push(((c1 & 15) << 4) | (c2 >> 2));
      if (c3 >= 0) out.push(((c2 & 3) << 6) | c3);
    }
    return new Uint8Array(out);
  }

  function latin1Encode(s) {
    var u8 = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) u8[i] = s.charCodeAt(i) & 0xff;
    return u8;
  }
  function latin1Decode(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]);
    return s;
  }
  function hexEncode(u8) {
    var h = '';
    for (var i = 0; i < u8.length; i++) h += (u8[i] < 16 ? '0' : '') + u8[i].toString(16);
    return h;
  }
  function hexDecode(s) {
    var u8 = new Uint8Array(s.length >> 1);
    for (var i = 0; i < u8.length; i++) u8[i] = parseInt(s.substr(i * 2, 2), 16);
    return u8;
  }

  G.atob = function (s) {
    return latin1Decode(b64decode(s));
  };
  G.btoa = function (s) {
    return b64encode(latin1Encode(String(s)));
  };

  var utf8Encoder = new TextEncoderShim();
  function toBytes(v, enc) {
    if (typeof v === 'string') {
      var e = (enc || 'utf8').toLowerCase();
      if (e === 'utf8' || e === 'utf-8') return utf8Encoder.encode(v);
      if (e === 'hex') return hexDecode(v);
      if (e === 'base64') return b64decode(v);
      if (e === 'latin1' || e === 'binary') return latin1Encode(v);
      if (e === 'ascii') return latin1Encode(v);
      throw new TypeError('Unknown encoding: ' + enc);
    }
    return new Uint8Array(v.buffer || v, v.byteOffset || 0, v.byteLength);
  }

  // ---------------------------------------------------------------- Buffer
  var BufferCtor = function Buffer(arg, enc, len) {
    return Buffer.from(arg, enc);
  };
  G.Buffer = BufferCtor;
  BufferCtor.__aetoxBuffer = true;

  BufferCtor.prototype = Object.create(Uint8Array.prototype);
  Object.defineProperty(BufferCtor.prototype, 'constructor', {
    value: BufferCtor,
    writable: true,
    configurable: true,
  });

  BufferCtor.alloc = function (n, fill, enc) {
    var u8 = BufferCtor.allocUnsafe(n);
    if (fill !== undefined && fill !== 0 && fill !== '') {
      if (typeof fill === 'string') {
        var fb = toBytes(fill, enc);
        for (var i = 0; i < u8.length; i++) u8[i] = fb[i % fb.length];
      } else {
        u8.fill(fill);
      }
    }
    return u8;
  };
  BufferCtor.allocUnsafe = function (n) {
    var ab = new ArrayBuffer(n);
    var u8 = new Uint8Array(ab);
    Object.setPrototypeOf(u8, BufferCtor.prototype);
    return u8;
  };
  BufferCtor.from = function (v, enc, len) {
    if (typeof v === 'string') return setBuf(toBytes(v, enc));
    if (v instanceof ArrayBuffer) return setBuf(new Uint8Array(v));
    if (ArrayBuffer.isView(v)) {
      var off = v.byteOffset || 0;
      var ln = v.byteLength;
      var copy = new Uint8Array(ln);
      copy.set(new Uint8Array(v.buffer, off, ln));
      return setBuf(copy);
    }
    if (Array.isArray(v)) {
      if (typeof enc === 'string') {
        var out = '';
        for (var i = 0; i < v.length; i++) out += String.fromCharCode(v[i] & 0xff);
        return setBuf(toBytes(out, enc));
      }
      var u8 = new Uint8Array(v.length);
      for (var j = 0; j < v.length; j++) u8[j] = v[j] & 0xff;
      return setBuf(u8);
    }
    if (v && typeof v === 'object') {
      var ks = Object.keys(v);
      var arr = new Uint8Array(ks.length);
      for (var k = 0; k < ks.length; k++) arr[k] = v[ks[k]] & 0xff;
      return setBuf(arr);
    }
    throw new TypeError('The first argument must be of type string or an instance of Buffer, ArrayBuffer, or Array or an Array-like Object.');
  };
  function setBuf(u8) {
    if (u8 instanceof BufferCtor) return u8;
    Object.setPrototypeOf(u8, BufferCtor.prototype);
    return u8;
  }
  BufferCtor.isBuffer = function (v) {
    return v instanceof BufferCtor;
  };
  BufferCtor.byteLength = function (v, enc) {
    if (typeof v !== 'string') return v.byteLength;
    return toBytes(v, enc).length;
  };
  BufferCtor.concat = function (list, total) {
    if (!list || list.length === 0) return BufferCtor.allocUnsafe(0);
    if (total === undefined) {
      total = 0;
      for (var i = 0; i < list.length; i++) total += list[i].length;
    }
    var out = BufferCtor.allocUnsafe(total);
    var at = 0;
    for (var j = 0; j < list.length; j++) {
      var src = list[j];
      var take = Math.min(src.length, total - at);
      out.set(src.subarray ? src.subarray(0, take) : src.slice(0, take), at);
      at += take;
      if (at >= total) break;
    }
    return out;
  };

  Object.defineProperty(BufferCtor.prototype, 'length', {
    get: function () {
      return this.byteLength;
    },
    configurable: true,
  });

  BufferCtor.prototype.toString = function (enc, start, end) {
    var u8 = this;
    if (start !== undefined || end !== undefined) {
      u8 = u8.subarray(start || 0, end === undefined ? u8.length : end);
    }
    var e = (enc || 'utf8').toLowerCase();
    if (e === 'utf8' || e === 'utf-8') return decodeUtf8(u8);
    if (e === 'hex') return hexEncode(u8);
    if (e === 'base64') return b64encode(u8);
    if (e === 'latin1' || e === 'binary') return latin1Decode(u8);
    if (e === 'ascii') return latin1Decode(u8);
    if (e === 'base64url')
      return b64encode(u8).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    throw new TypeError('Unknown encoding: ' + enc);
  };
  BufferCtor.prototype.slice = function (start, end) {
    return setBuf(this.subarray(start, end));
  };
  BufferCtor.prototype.subarray = function (start, end) {
    return setBuf(Uint8Array.prototype.subarray.call(this, start, end));
  };
  BufferCtor.prototype.equals = function (other) {
    if (this.length !== other.length) return false;
    for (var i = 0; i < this.length; i++) if (this[i] !== other[i]) return false;
    return true;
  };
  BufferCtor.prototype.toJSON = function () {
    return { type: 'Buffer', data: Array.prototype.slice.call(this) };
  };
  BufferCtor.prototype.write = function (s, off, len, enc) {
    var bytes = toBytes(s, typeof off === 'string' ? off : enc);
    var at = typeof off === 'number' ? off : 0;
    var max = typeof len === 'number' ? len : bytes.length;
    var n = Math.min(bytes.length, max, this.length - at);
    for (var i = 0; i < n; i++) this[at + i] = bytes[i];
    return n;
  };

  globalThis.__aetoxInspect = inspect;
  globalThis.__aetoxFormat = format;
  globalThis.__aetoxToBytes = toBytes;
  globalThis.__aetoxB64 = { encode: b64encode, decode: b64decode };
  globalThis.__aetoxDecodeUtf8 = decodeUtf8;
  globalThis.__aetoxHex = { encode: hexEncode, decode: hexDecode };
  globalThis.__aetoxSetBuf = setBuf;
})();

// ---------------------------------------------------------------- part two
(function () {
  'use strict';
  var N = globalThis.__aetox;
  var G = globalThis;

  // -------------------------------------------------------------- process
  // What is read here has to survive being read once for a whole process. A
  // startup snapshot runs this file once and restores the result into every job
  // after it, so a value read at load time is the snapshot's job frozen into
  // all the later ones. argv, the env grant and the job's clock are the job's
  // and are answered at the moment they are asked for, from the bridge, which
  // always speaks for the job that is running. The two machine facts (the
  // versions, the platform) cannot change between jobs and are kept.
  var versions = JSON.parse(N.versionsJson());
  var exitCode = 0;

  // ---- platform
  var platformName = null;
  function jobPlatform() {
    if (platformName === null) platformName = String(N.platform());
    return platformName;
  }
  G.__aetoxPlatform = jobPlatform;

  // ---- argv
  // The array is what JSON.parse made of the text the bridge answered, and it
  // is handed back unchanged while the bridge keeps answering with that text:
  // `process.argv === process.argv` is Node's behaviour, and a job that pushes
  // onto its argv keeps what it pushed. The bridge decides, so an array
  // restored from a snapshot that belongs to another job is replaced on the
  // first read instead of served — argv[1] is the entry, so two jobs never
  // agree on it.
  var argvRaw = null;
  var argvArr = null;
  function jobArgv() {
    var raw = N.argvJson();
    if (argvArr === null || raw !== argvRaw) {
      argvRaw = raw;
      argvArr = JSON.parse(raw);
      if (!Array.isArray(argvArr)) argvArr = [];
    }
    return argvArr;
  }

  // ---- env
  // One proxy for the isolate's life (Node hands back the same object on every
  // read) over one target the traps read. The target is refilled when the job
  // changes — the bridge's grant list, its argv or its cwd — and dropped by
  // __aetoxResetJob, which the host calls at the start of every job. A write
  // the job makes to process.env lives in the target and survives every read;
  // it does not survive into the next job, which is what Node does too.
  var envTarget = {};
  var envAll = false;
  var envGranted = [];
  var envStamp = null;
  function envRefresh() {
    var keys = N.envKeys();
    var names = Array.isArray(keys) ? keys : [];
    var stamp = N.argvJson() + '\u0000' + N.cwd() + '\u0000' + names.join('\u0000');
    if (stamp === envStamp) return;
    var fresh = {};
    var all = false;
    for (var i = 0; i < names.length; i++) {
      // A trailing '*' is the grant that allows any name; a name the host does
      // not hold then reads as undefined, which is what Node returns.
      if (names[i] === '*') {
        all = true;
        continue;
      }
      fresh[names[i]] = N.envGet(names[i]);
    }
    var had = Object.keys(envTarget);
    for (var h = 0; h < had.length; h++) delete envTarget[had[h]];
    var now = Object.keys(fresh);
    for (var n = 0; n < now.length; n++) envTarget[now[n]] = fresh[now[n]];
    // The refusal says which names the job was granted: "denied" alone leaves
    // the reader guessing which line of the grant to add.
    envGranted = now;
    envAll = all;
    envStamp = stamp;
  }
  var envProxy = new Proxy(envTarget, {
    get: function (t, k) {
      if (typeof k !== 'string') return t[k];
      if (Object.prototype.hasOwnProperty.call(t, k)) return t[k];
      if (envAll) return undefined;
      throw new Error(
        'denied: env ' +
          k +
          (envGranted.length
            ? ' (allowed: ' + envGranted.join(', ') + ')'
            : ' (allowed: nothing — no env grant)')
      );
    },
    has: function (t, k) {
      if (typeof k !== 'string') return false;
      if (envAll) return true;
      return Object.prototype.hasOwnProperty.call(t, k);
    },
    set: function (t, k, v) {
      if (typeof k === 'string') t[k] = String(v);
      return true;
    },
    deleteProperty: function (t, k) {
      delete t[k];
      return true;
    },
    ownKeys: function (t) {
      return Reflect.ownKeys(t);
    },
    getOwnPropertyDescriptor: function (t, k) {
      return Object.getOwnPropertyDescriptor(t, k);
    },
  });

  function jobEnv() {
    envRefresh();
    return envProxy;
  }

  // The host calls this at the start of every job: everything that belongs to
  // one job and could otherwise be served from the snapshot is dropped here.
  G.__aetoxResetJob = function () {
    envStamp = null;
    argvRaw = null;
    argvArr = null;
  };

  var stdout = {
    write: function (s) {
      N.print(String(s));
      return true;
    },
    isTTY: false,
    columns: 80,
  };
  var stderr = {
    write: function (s) {
      N.eprint(String(s));
      return true;
    },
    isTTY: false,
    columns: 80,
  };

  var processObj = {
    get argv() {
      return jobArgv();
    },
    get argv0() {
      return jobArgv()[0];
    },
    get env() {
      return jobEnv();
    },
    exit: function (code) {
      var c = code === undefined ? (exitCode || 0) : Number(code) | 0;
      N.exit(c);
    },
    cwd: function () {
      return N.cwd();
    },
    chdir: function () {
      throw new Error('AetoxUnsupported: process.chdir is not implemented');
    },
    get platform() {
      return jobPlatform();
    },
    arch: 'x64',
    // A job is not given extra flags and has no crash reporter. Both exist
    // because packages read them while loading — rollup asks for
    // process.report, typescript for process.execArgv — and the guard that
    // should stop a permission is the wrong tool for a missing stub.
    execArgv: [],
    // typescript reads this while loading; a job is not record-replaying.
    recordreplay: undefined,
    report: {
      directory: '',
      compact: false,
      getReport: function () {
        return {header: {event: 'report', processId: 1}, javascriptStack: {}};
      },
      writeReport: function () {
        return '';
      },
    },
    pid: 1,
    ppid: 0,
    version: 'v' + versions.node,
    versions: versions,
    exitCode: 0,
    stdout: stdout,
    stderr: stderr,
    stdin: { isTTY: false, on: function () {}, resume: function () {}, pause: function () {} },
    nextTick: function (fn) {
      var args = Array.prototype.slice.call(arguments, 1);
      queueMicrotask(function () {
        fn.apply(null, args);
      });
    },
    hrtime: (function () {
      var f = function (prev) {
        var ns = Math.round(N.perf() * 1e6);
        var s = Math.floor(ns / 1e9);
        var r = ns % 1e9;
        if (prev) {
          s -= prev[0];
          r -= prev[1];
          if (r < 0) {
            s -= 1;
            r += 1e9;
          }
        }
        return [s, r];
      };
      f.bigint = function () {
        return BigInt(Math.round(N.perf() * 1e6));
      };
      return f;
    })(),
    uptime: function () {
      return N.perf() / 1000;
    },
    memoryUsage: function () {
      var h = N.heap();
      return {
        rss: h.used + 20 * 1024 * 1024,
        heapTotal: h.total,
        heapUsed: h.used,
        external: 0,
        arrayBuffers: 0,
      };
    },
    on: function () {
      return processObj;
    },
    once: function () {
      return processObj;
    },
    off: function () {
      return processObj;
    },
    emit: function () {
      return false;
    },
    emitWarning: function (w) {
      N.eprint('(node) ' + String(w));
    },
    kill: function () {
      throw new Error('AetoxUnsupported: process.kill is not implemented');
    },
    umask: function () {
      return 0o22;
    },
    // Node defines this as undefined and browserify-era code tests it before
    // choosing a shim; the guard around process would otherwise throw on it,
    // which is how the TypeScript compiler stopped.
    browser: undefined,
    release: { name: 'node' },
    title: 'aetox-rt',
    features: {},
  };
  Object.defineProperty(processObj, 'exitCode', {
    get: function () {
      return exitCode;
    },
    set: function (v) {
      exitCode = Number(v) | 0;
    },
  });
  G.process = processObj;
  G.global = G;

  G.performance = {
    now: function () {
      return N.perf();
    },
    // The job's clock starts where the job says it does (a fixed clock_ms
    // under a deterministic block), so this is read when it is asked for.
    get timeOrigin() {
      return N.now();
    },
  };

  // --------------------------------------------------------------- timers
  var timers = new Map();
  var handles = new Map();
  var nextId = 1;

  function mkHandle(id) {
    var h = {
      __aetoxTimer: id,
      ref: function () {
        return h;
      },
      unref: function () {
        return h;
      },
      hasRef: function () {
        return true;
      },
      refresh: function () {
        return h;
      },
      [Symbol.toPrimitive]: function () {
        return id;
      },
    };
    return h;
  }
  function addTimer(fn, ms, args, repeat) {
    var id = nextId++;
    N.timerAdd(id, Math.max(0, Number(ms) || 0), !!repeat);
    timers.set(id, { fn: fn, args: args, repeat: repeat });
    var h = mkHandle(id);
    handles.set(id, h);
    return h;
  }
  function clearTimer(h) {
    var id = typeof h === 'object' && h ? h.__aetoxTimer : h;
    if (id === undefined || id === null) return;
    if (timers.has(id)) {
      timers.delete(id);
      handles.delete(id);
      N.timerClear(id);
    }
  }

  G.setTimeout = function (fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), false);
  };
  G.setInterval = function (fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), true);
  };
  G.setImmediate = function (fn) {
    return addTimer(fn, 0, Array.prototype.slice.call(arguments, 1), false);
  };
  G.clearTimeout = clearTimer;
  G.clearInterval = clearTimer;
  G.clearImmediate = clearTimer;
  G.queueMicrotask =
    G.queueMicrotask ||
    function (fn) {
      Promise.resolve().then(fn);
    };

  G.__aetoxTimerFire = function (id) {
    var t = timers.get(id);
    if (!t) return;
    if (!t.repeat) {
      timers.delete(id);
      handles.delete(id);
    }
    t.fn.apply(undefined, t.args);
  };
  G.__aetoxTimerCount = function () {
    return timers.size;
  };

  // ----------------------------------------------------------------- path
  function normParts(p) {
    var abs = p.charAt(0) === '/';
    var parts = p.split('/');
    var out = [];
    for (var i = 0; i < parts.length; i++) {
      var s = parts[i];
      if (s === '' || s === '.') continue;
      if (s === '..') {
        if (out.length && out[out.length - 1] !== '..') out.pop();
        else if (!abs) out.push('..');
        continue;
      }
      out.push(s);
    }
    var r = out.join('/');
    if (abs) return '/' + r;
    return r === '' ? '.' : r;
  }

  var path = {
    sep: '/',
    delimiter: ':',
    join: function () {
      var parts = [];
      for (var i = 0; i < arguments.length; i++) {
        if (arguments[i] === '') continue;
        parts.push(String(arguments[i]));
      }
      if (parts.length === 0) return '.';
      return normParts(parts.join('/'));
    },
    resolve: function () {
      var resolved = '';
      var abs = false;
      for (var i = arguments.length - 1; i >= 0; i--) {
        var p = String(arguments[i]);
        if (p === '') continue;
        resolved = resolved ? p + '/' + resolved : p;
        if (p.charAt(0) === '/') {
          abs = true;
          break;
        }
      }
      if (!resolved) resolved = N.cwd();
      if (resolved.charAt(0) !== '/') resolved = N.cwd() + '/' + resolved;
      var r = normParts(resolved);
      void abs;
      return r;
    },
    dirname: function (p) {
      p = String(p);
      if (p === '') return '.';
      var abs = p.charAt(0) === '/';
      var trimmed = p.replace(/\/+$/, '');
      if (trimmed === '') return abs ? '/' : '.';
      var i = trimmed.lastIndexOf('/');
      if (i < 0) return '.';
      if (i === 0) return '/';
      var d = trimmed.slice(0, i);
      return d === '' ? '/' : d;
    },
    basename: function (p, ext) {
      p = String(p).replace(/\/+$/, '');
      if (p === '') return '';
      var b = p.slice(p.lastIndexOf('/') + 1);
      if (ext && b.length > ext.length && b.endsWith(ext)) return b.slice(0, b.length - ext.length);
      if (ext && b === ext) return b;
      return b;
    },
    extname: function (p) {
      var b = path.basename(p);
      var i = b.lastIndexOf('.');
      if (i <= 0) return '';
      return b.slice(i);
    },
    isAbsolute: function (p) {
      return String(p).charAt(0) === '/';
    },
    normalize: function (p) {
      return normParts(String(p));
    },
    relative: function (from, to) {
      var f = path.resolve(from).split('/').filter(Boolean);
      var t = path.resolve(to).split('/').filter(Boolean);
      var i = 0;
      while (i < f.length && i < t.length && f[i] === t[i]) i++;
      var up = [];
      for (var j = i; j < f.length; j++) up.push('..');
      return up.concat(t.slice(i)).join('/');
    },
    parse: function (p) {
      var dir = path.dirname(p);
      var base = path.basename(p);
      var ext = path.extname(p);
      return { root: String(p).charAt(0) === '/' ? '/' : '', dir: dir, base: base, ext: ext, name: base.slice(0, base.length - ext.length) };
    },
    toNamespacedPath: function (p) {
      return p;
    },
  };
  path.posix = path;
  path.win32 = path;

  // ------------------------------------------------------------------- fs
  var StatProto = {
    isFile: function () {
      return this.__t === 'file';
    },
    isDirectory: function () {
      return this.__t === 'dir';
    },
    isSymbolicLink: function () {
      return false;
    },
    isBlockDevice: function () {
      return false;
    },
    isCharacterDevice: function () {
      return false;
    },
    isFIFO: function () {
      return false;
    },
    isSocket: function () {
      return false;
    },
  };
  function mkStat(o) {
    var s = {
      size: o.size,
      mode: o.mode,
      mtimeMs: o.mtime,
      atimeMs: o.mtime,
      ctimeMs: o.mtime,
      birthtimeMs: o.mtime,
      mtime: new Date(o.mtime),
      atime: new Date(o.mtime),
      ctime: new Date(o.mtime),
      birthtime: new Date(o.mtime),
      __t: o.type,
    };
    Object.setPrototypeOf(s, StatProto);
    return s;
  }

  // Node takes a path, a Buffer or a file: URL wherever it takes a filename.
  // `String(url)` is not a path: it is 'file:///D:/x', and the host turns
  // that into 'D:x'. A SvelteKit config that reads `new URL('./x', import.meta.url)`
  // lands here, so every fs entry goes through this first.
  function toPath(p) {
    if (p && typeof p === 'object') {
      if (typeof p.href === 'string' && p.href.indexOf('file:') === 0) return url.fileURLToPath(p);
      if (isBufferLike(p)) return p.toString();
    }
    return String(p);
  }
  // nodecompat.js is a second script with its own scope: a path rule that
  // lived only here would be re-typed there, and the two would drift.
  G.__aetoxToPath = toPath;

  // The one shape for "this runtime does not have that": a name that exists so
  // the import resolves, and an error that names it when it is called.
  function unsupportedFn(what) {
    return function () {
      throw new Error('AetoxUnsupported: ' + what + ' is not implemented');
    };
  }

  var fs = {
    readFileSync: function (p, enc) {
      var ab = N.readFile(toPath(p));
      var u8 = new Uint8Array(ab);
      if (enc) {
        var e = typeof enc === 'string' ? enc : enc.encoding;
        return globalThis.__aetoxSetBuf(u8).toString(e);
      }
      return globalThis.__aetoxSetBuf(u8);
    },
    writeFileSync: function (p, data, enc) {
      var u8 = globalThis.__aetoxToBytes(data, typeof enc === 'string' ? enc : enc && enc.encoding);
      N.writeFile(toPath(p), latin1(u8));
    },
    appendFileSync: function (p, data, enc) {
      var u8 = globalThis.__aetoxToBytes(data, typeof enc === 'string' ? enc : enc && enc.encoding);
      N.appendFile(toPath(p), latin1(u8));
    },
    existsSync: function (p) {
      return N.exists(toPath(p));
    },
    readdirSync: function (p, opts) {
      var list = JSON.parse(N.readdir(toPath(p)));
      if (opts && (opts.withFileTypes === true)) {
        return list.map(function (n) {
          return { name: n, isFile: function () { return true; }, isDirectory: function () { return false; } };
        });
      }
      return list;
    },
    statSync: function (p) {
      return mkStat(JSON.parse(N.stat(toPath(p))));
    },
    lstatSync: function (p) {
      return mkStat(JSON.parse(N.stat(toPath(p))));
    },
    mkdirSync: function (p, opts) {
      N.mkdir(toPath(p), !!(opts && opts.recursive));
      return opts && opts.recursive ? toPath(p) : undefined;
    },
    rmSync: function (p, opts) {
      N.rm(toPath(p), !!(opts && opts.recursive), !!(opts && opts.force));
    },
    unlinkSync: function (p) {
      N.rm(toPath(p), false, false);
    },
    renameSync: function (a, b) {
      N.rename(toPath(a), toPath(b));
    },
    constants: { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 },
  };
  function latin1(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]);
    return s;
  }
  fs.realpathSync = function (p) {
    return toPath(p);
  };
  // Every name Node's `fs` has and this one does not. They exist because a
  // package graph says `import { openSync } from 'node:fs'` at load time, and
  // a module that cannot resolve that import is a module that never runs —
  // while a function that throws when it is called is a sentence the caller
  // can act on. `nodecompat.js` fills in the async half afterwards.
  [
    'openSync', 'open', 'readSync', 'read', 'writeSync', 'write', 'closeSync',
    'close', 'fstatSync', 'fstat', 'fsyncSync', 'fsync', 'fdatasyncSync',
    'ftruncateSync', 'truncateSync', 'truncate', 'createReadStream',
    'createWriteStream', 'watch', 'watchFile', 'unwatchFile', 'chmodSync',
    'chmod', 'chownSync', 'chown', 'lchownSync', 'lchown', 'lchmodSync',
    'lchmod', 'linkSync', 'link', 'symlinkSync', 'symlink', 'mkdtempSync',
    'mkdtemp', 'cpSync', 'cp', 'opendirSync', 'opendir', 'utimesSync', 'utimes',
    'lutimesSync', 'lutimes', 'futimesSync', 'rmdirSync', 'rmdir', 'readvSync',
    'readv', 'writevSync', 'writev', 'statfsSync', 'statfs', 'futimes',
  ].forEach(function (k) {
    if (fs[k] === undefined) fs[k] = unsupportedFn('fs.' + k);
  });
  fs.promises = undefined;
  delete fs.promises;

  // ------------------------------------------------------------------ url
  function URLShim(input, base) {
    var href = String(input);
    if (base !== undefined) href = new URLShim(base).__resolve(href);
    var m = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(\/\/)?([^/?#]*)?([^?#]*)(\?[^#]*)?(#.*)?$/.exec(href);
    if (!m) throw new TypeError('Invalid URL: ' + href);
    this.protocol = m[1].toLowerCase();
    this.host = m[3] || '';
    var hostname = this.host;
    var port = '';
    var idx = hostname.lastIndexOf(':');
    if (idx > 0 && hostname.indexOf(']') < idx) {
      port = hostname.slice(idx + 1);
      hostname = hostname.slice(0, idx);
    }
    this.hostname = hostname;
    this.port = port;
    this.pathname = m[4] || '/';
    this.search = m[5] || '';
    this.hash = m[6] || '';
    this.username = '';
    this.password = '';
    this.origin = m[2] ? this.protocol + '//' + this.host : 'null';
    var self = this;
    var params = null;
    this.searchParams = {
      get: function (k) {
        if (!params) params = parseSearch(self.search);
        var v = params.get(k);
        return v === null ? null : v;
      },
      has: function (k) {
        if (!params) params = parseSearch(self.search);
        return params.has(k);
      },
      set: function (k, v) {
        if (!params) params = parseSearch(self.search);
        params.set(k, v);
        self.search = buildSearch(params);
      },
      append: function (k, v) {
        if (!params) params = parseSearch(self.search);
        params.append(k, v);
        self.search = buildSearch(params);
      },
      toString: function () {
        return self.search.replace(/^\?/, '');
      },
      [Symbol.iterator]: function () {
        if (!params) params = parseSearch(self.search);
        return params.entries();
      },
    };
  }
  function parseSearch(s) {
    var m = new Map();
    var q = s.replace(/^\?/, '');
    if (!q) return m;
    var parts = q.split('&');
    for (var i = 0; i < parts.length; i++) {
      if (!parts[i]) continue;
      var kv = parts[i].split('=');
      var k = decodeURIComponent(kv[0].replace(/\+/g, ' '));
      var v = kv.length > 1 ? decodeURIComponent(kv.slice(1).join('=').replace(/\+/g, ' ')) : '';
      if (!m.has(k)) m.set(k, v);
    }
    return m;
  }
  function buildSearch(m) {
    var out = [];
    m.forEach(function (v, k) {
      out.push(encodeURIComponent(k) + '=' + encodeURIComponent(v));
    });
    return out.length ? '?' + out.join('&') : '';
  }
  Object.defineProperty(URLShim.prototype, 'href', {
    get: function () {
      return (
        this.protocol + '//' + this.host + this.pathname + this.search + this.hash
      );
    },
    set: function (v) {
      var u = new URLShim(v);
      this.protocol = u.protocol;
      this.host = u.host;
      this.hostname = u.hostname;
      this.port = u.port;
      this.pathname = u.pathname;
      this.search = u.search;
      this.hash = u.hash;
      this.origin = u.origin;
    },
    configurable: true,
  });
  URLShim.prototype.toString = function () {
    return this.href;
  };
  URLShim.prototype.toJSON = function () {
    return this.href;
  };
  URLShim.prototype.__resolve = function (rel) {
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(rel)) return rel;
    var baseHref = this.href;
    if (rel.charAt(0) === '/') return this.protocol + '//' + this.host + rel;
    if (rel.charAt(0) === '?') return this.protocol + '//' + this.host + this.pathname + rel;
    if (rel.charAt(0) === '#') return baseHref.split('#')[0] + rel;
    var dir = this.pathname.slice(0, this.pathname.lastIndexOf('/') + 1);
    return this.protocol + '//' + this.host + normParts(dir + rel.split(/[?#]/)[0]);
  };
  G.URL = URLShim;
  G.URLSearchParams = function (init) {
    var m = parseSearch(String(init || ''));
    return {
      get: function (k) {
        return m.has(k) ? m.get(k) : null;
      },
      has: function (k) {
        return m.has(k);
      },
      set: function (k, v) {
        m.set(k, v);
      },
      append: function (k, v) {
        m.set(k, v);
      },
      toString: function () {
        return buildSearch(m).replace(/^\?/, '');
      },
    };
  };

  // ------------------------------------------------- events, abort, exceptions
  // The DOM's event core without a DOM. Node has carried these as globals since
  // v16, and Svelte's rune modules are built on them: a store that signals a
  // change is an EventTarget subclass, so a module that never touches a document
  // still needs this to load at all. Listeners run in registration order, a
  // once listener is removed before it runs, and an error thrown by one listener
  // is rethrown after the rest have run — the platform's shape, not a shortcut.
  function AetoxEvent(type, init) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Event': 1 argument required");
    init = init || {};
    this.type = String(type);
    this.bubbles = !!init.bubbles;
    this.cancelable = !!init.cancelable;
    this.composed = !!init.composed;
    this.target = null;
    this.currentTarget = null;
    this.defaultPrevented = false;
    this.eventPhase = 0;
    this.isTrusted = false;
    this.timeStamp = N.now();
    this._stop = false;
    this._stopNow = false;
  }
  AetoxEvent.NONE = 0;
  AetoxEvent.CAPTURING_PHASE = 1;
  AetoxEvent.AT_TARGET = 2;
  AetoxEvent.BUBBLING_PHASE = 3;
  AetoxEvent.prototype.preventDefault = function () {
    if (this.cancelable) this.defaultPrevented = true;
  };
  AetoxEvent.prototype.stopPropagation = function () {
    this._stop = true;
  };
  AetoxEvent.prototype.stopImmediatePropagation = function () {
    this._stop = true;
    this._stopNow = true;
  };
  AetoxEvent.prototype.composedPath = function () {
    return this.currentTarget ? [this.currentTarget] : [];
  };

  function AetoxCustomEvent(type, init) {
    AetoxEvent.call(this, type, init);
    this.detail = init && init.detail !== undefined ? init.detail : null;
  }
  AetoxCustomEvent.prototype = Object.create(AetoxEvent.prototype);
  AetoxCustomEvent.prototype.constructor = AetoxCustomEvent;

  function listeners(self) {
    return self._l || (self._l = Object.create(null));
  }

  function AetoxEventTarget() {}
  AetoxEventTarget.prototype.addEventListener = function (type, cb, opts) {
    if (cb == null) return;
    var o = typeof opts === 'boolean' ? {capture: opts} : opts || {};
    var signal = o.signal;
    if (signal && signal.aborted) return;
    var list = listeners(this)[String(type)] || (listeners(this)[String(type)] = []);
    var capture = !!o.capture;
    for (var i = 0; i < list.length; i++) {
      if (list[i].cb === cb && list[i].capture === capture) return;
    }
    list.push({cb: cb, capture: capture, once: !!o.once});
    if (signal) {
      var self = this;
      signal.addEventListener('abort', function () {
        self.removeEventListener(type, cb, {capture: capture});
      }, {once: true});
    }
  };
  AetoxEventTarget.prototype.removeEventListener = function (type, cb, opts) {
    var all = this._l;
    var list = all && all[String(type)];
    if (!list) return;
    var capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
    for (var i = 0; i < list.length; i++) {
      if (list[i].cb === cb && list[i].capture === capture) {
        list.splice(i, 1);
        return;
      }
    }
  };
  AetoxEventTarget.prototype.dispatchEvent = function (ev) {
    if (!(ev instanceof AetoxEvent)) {
      throw new TypeError("Failed to execute 'dispatchEvent': parameter 1 is not of type 'Event'.");
    }
    // A snapshot, so a listener that adds or removes one cannot change the set
    // that this dispatch was given.
    var list = (this._l && this._l[ev.type] ? this._l[ev.type] : []).slice();
    ev.target = this;
    ev.currentTarget = this;
    ev.eventPhase = 2;
    var thrown = null;
    for (var i = 0; i < list.length; i++) {
      var e = list[i];
      if (e.once) this.removeEventListener(ev.type, e.cb, {capture: e.capture});
      try {
        if (typeof e.cb === 'function') e.cb.call(this, ev);
        else if (e.cb && typeof e.cb.handleEvent === 'function') e.cb.handleEvent(ev);
      } catch (err) {
        if (!thrown) thrown = err;
      }
      if (ev._stopNow) break;
    }
    ev.eventPhase = 0;
    ev.currentTarget = null;
    if (thrown) throw thrown;
    return !ev.defaultPrevented;
  };

  function AetoxDOMException(message, name) {
    this.message = message === undefined ? '' : String(message);
    this.name = name === undefined ? 'Error' : String(name);
    if (Error.captureStackTrace) Error.captureStackTrace(this, AetoxDOMException);
  }
  AetoxDOMException.prototype = Object.create(Error.prototype);
  AetoxDOMException.prototype.constructor = AetoxDOMException;
  AetoxDOMException.prototype.toString = function () {
    return this.name + ': ' + this.message;
  };

  function AetoxAbortSignal() {
    this.aborted = false;
    this.reason = undefined;
    this.onabort = null;
    this._l = Object.create(null);
  }
  AetoxAbortSignal.prototype = Object.create(AetoxEventTarget.prototype);
  AetoxAbortSignal.prototype.constructor = AetoxAbortSignal;
  AetoxAbortSignal.prototype.throwIfAborted = function () {
    if (this.aborted) throw this.reason;
  };
  // One place sets aborted, so a signal made by abort() and one made by a
  // controller's abort() cannot disagree about what the reason is.
  function fireAbort(signal, reason) {
    if (signal.aborted) return;
    signal.aborted = true;
    signal.reason = reason === undefined ? new AetoxDOMException('This operation was aborted', 'AbortError') : reason;
    var ev = new AetoxEvent('abort');
    if (typeof signal.onabort === 'function') signal.onabort(ev);
    signal.dispatchEvent(ev);
  }
  AetoxAbortSignal.abort = function (reason) {
    var s = new AetoxAbortSignal();
    fireAbort(s, reason);
    return s;
  };
  AetoxAbortSignal.timeout = function (ms) {
    var s = new AetoxAbortSignal();
    setTimeout(function () {
      fireAbort(s, new AetoxDOMException('The operation was aborted due to timeout', 'TimeoutError'));
    }, ms);
    return s;
  };

  function AetoxAbortController() {
    this.signal = new AetoxAbortSignal();
  }
  AetoxAbortController.prototype.abort = function (reason) {
    fireAbort(this.signal, reason);
  };

  G.Event = AetoxEvent;
  G.CustomEvent = AetoxCustomEvent;
  G.EventTarget = AetoxEventTarget;
  G.DOMException = AetoxDOMException;
  G.AbortSignal = AetoxAbortSignal;
  G.AbortController = AetoxAbortController;

  var url = {
    URL: URLShim,
    URLSearchParams: G.URLSearchParams,
    // The shape `http.request` takes from a URL, which is what a client builds
    // a request out of. Real, because it is pure mapping and every field is
    // already on the URL object.
    urlToHttpOptions: function (u) {
      var o = {
        protocol: u.protocol,
        hostname: u.hostname,
        hash: u.hash,
        search: u.search,
        pathname: u.pathname,
        path: (u.pathname || '/') + (u.search || ''),
        href: u.href,
      };
      if (u.port !== undefined && u.port !== '') o.port = u.port;
      if (u.username) o.auth = u.username + (u.password ? ':' + u.password : '');
      return o;
    },
    domainToASCII: function (d) {
      return String(d);
    },
    domainToUnicode: function (d) {
      return String(d);
    },
    resolve: unsupportedFn('url.resolve'),
    parse: unsupportedFn('url.parse'),
    fileURLToPath: function (u) {
      var s = typeof u === 'string' ? u : u.href;
      if (s.indexOf('file://') !== 0) throw new TypeError('The URL must be of scheme file');
      var rest = s.slice('file://'.length);
      var hash = rest.indexOf('#');
      if (hash >= 0) rest = rest.slice(0, hash);
      var q = rest.indexOf('?');
      if (q >= 0) rest = rest.slice(0, q);
      var host = '';
      if (rest.charAt(0) !== '/') {
        var slash = rest.indexOf('/');
        if (slash < 0) {
          host = rest;
          rest = '/';
        } else {
          host = rest.slice(0, slash);
          rest = rest.slice(slash);
        }
      }
      if (host && host !== 'localhost') return '//' + host + decodeURIComponent(rest);
      var path = decodeURIComponent(rest);
      if (jobPlatform() === 'win32') {
        if (/^\/[A-Za-z]:/.test(path)) path = path.slice(1);
        return path.replace(/\//g, '\\');
      }
      return path;
    },
    pathToFileURL: function (p) {
      var s = String(p);
      var win = jobPlatform() === 'win32';
      if (win) s = s.replace(/\\/g, '/');
      if (s.charAt(0) !== '/') s = '/' + s;
      var enc = s.split('/').map(function (seg) {
        return encodeURIComponent(seg).replace(/%2F/g, '/').replace(/%3A/g, ':');
      }).join('/');
      return new URLShim('file://' + enc);
    },
    format: function (u) {
      return typeof u === 'string' ? u : u.href;
    },
  };

  // --------------------------------------------------------------- crypto
  function randBytes(n) {
    return globalThis.__aetoxSetBuf(new Uint8Array(N.randBytes(n)));
  }
  var crypto = {
    randomUUID: function () {
      var b = randBytes(16);
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      var h = globalThis.__aetoxHex.encode(b);
      return h.slice(0, 8) + '-' + h.slice(8, 12) + '-' + h.slice(12, 16) + '-' + h.slice(16, 20) + '-' + h.slice(20);
    },
    getRandomValues: function (arr) {
      var n = arr.byteLength;
      var src = new Uint8Array(N.randBytes(n));
      var dst = new Uint8Array(arr.buffer, arr.byteOffset, n);
      dst.set(src);
      return arr;
    },
    randomBytes: function (n, cb) {
      var b = randBytes(n);
      if (typeof cb === 'function') {
        queueMicrotask(function () {
          cb(null, b);
        });
        return undefined;
      }
      return b;
    },
    randomInt: function (min, max) {
      if (max === undefined) {
        max = min;
        min = 0;
      }
      var r = N.rand();
      return min + Math.floor(r * (max - min));
    },
    createHash: function () {
      throw new Error('AetoxUnsupported: crypto.createHash is not implemented');
    },
    randomFillSync: function (buf, offset, size) {
      var view = new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength);
      var start = offset || 0;
      var len = size === undefined ? view.length - start : size;
      var src = new Uint8Array(N.randBytes(len));
      view.set(src, start);
      return buf;
    },
    // The inventories answer what this runtime can actually do. There is no
    // codec and no cipher here, so the lists are empty rather than a copy of
    // Node's: a caller that checks for a name gets the truth and can fall back.
    getHashes: function () {
      return [];
    },
    getCiphers: function () {
      return [];
    },
    getCurves: function () {
      return [];
    },
    webcrypto: null,
  };
  // Every other name Node's `crypto` has. A package reads them at import time
  // (`const { createHash } = require('node:crypto')`), and the guard below
  // would otherwise answer that access with a throw before the module even
  // finished loading. Present and named, they fail where they are used.
  [
    'createHmac', 'createSign', 'createVerify', 'createCipheriv', 'createDecipheriv',
    'createDiffieHellman', 'createECDH', 'createSecretKey', 'createPrivateKey',
    'createPublicKey', 'generateKey', 'generateKeyPair', 'generateKeyPairSync',
    'generateKeySync', 'pbkdf2', 'pbkdf2Sync', 'scrypt', 'scryptSync', 'hkdf',
    'hkdfSync', 'sign', 'verify', 'timingSafeEqual', 'getCipherInfo',
    'getFips', 'setFips', 'getDiffieHellman',
    'diffieHellman', 'privateDecrypt', 'privateEncrypt', 'publicDecrypt',
    'publicEncrypt', 'randomFill', 'webcipher', 'X509Certificate', 'Certificate',
    'KeyObject', 'checkPrime', 'checkPrimeSync', 'hash',
  ].forEach(function (k) {
    if (crypto[k] === undefined) crypto[k] = unsupportedFn('crypto.' + k);
  });
  crypto.webcrypto = crypto;
  G.crypto = crypto;

  // --------------------------------------------------------------- buffer
  // `isUtf8` is a real check, not a decode-and-hope: a byte sequence is valid
  // UTF-8 when every continuation byte follows a lead byte of the right
  // length and no overlong or surrogate form appears. `ws` calls it on every
  // text frame, so a wrong answer corrupts messages rather than failing loudly.
  function isUtf8Bytes(u8) {
    var i = 0;
    var n = u8.length;
    while (i < n) {
      var b = u8[i];
      if (b < 0x80) {
        i++;
        continue;
      }
      var need;
      var lo = 0x80;
      var hi = 0xbf;
      if (b >= 0xc2 && b <= 0xdf) {
        need = 1;
      } else if (b === 0xe0) {
        need = 2;
        lo = 0xa0;
      } else if ((b >= 0xe1 && b <= 0xec) || b === 0xee || b === 0xef) {
        need = 2;
      } else if (b === 0xed) {
        need = 2;
        hi = 0x9f;
      } else if (b === 0xf0) {
        need = 3;
        lo = 0x90;
      } else if (b >= 0xf1 && b <= 0xf3) {
        need = 3;
      } else if (b === 0xf4) {
        need = 3;
        hi = 0x8f;
      } else {
        return false;
      }
      if (i + need > n - 1) return false;
      if (u8[i + 1] < lo || u8[i + 1] > hi) return false;
      for (var k = 2; k <= need; k++) {
        if (u8[i + k] < 0x80 || u8[i + k] > 0xbf) return false;
      }
      i += need + 1;
    }
    return true;
  }
  var bufferMod = {
    Buffer: G.Buffer,
    constants: { MAX_LENGTH: 4294967296 },
    isUtf8: function (buf) {
      return isUtf8Bytes(buf instanceof Uint8Array ? buf : toBytes(buf));
    },
    isAscii: function (buf) {
      var u8 = buf instanceof Uint8Array ? buf : toBytes(buf);
      for (var i = 0; i < u8.length; i++) if (u8[i] > 0x7f) return false;
      return true;
    },
    atob: G.atob,
    btoa: G.btoa,
    transcode: function (src, from, to) {
      return G.Buffer.from(G.Buffer.from(src, from).toString(to), 'latin1');
    },
  };

  // ----------------------------------------------------------------- fetch
  function Response_(o) {
    this.ok = o.ok;
    this.status = o.status;
    this.statusText = o.statusText;
    this.url = o.url;
    this.headers = {
      get: function (k) {
        var v = o.headers[String(k).toLowerCase()];
        return v === undefined ? null : v;
      },
      has: function (k) {
        return o.headers[String(k).toLowerCase()] !== undefined;
      },
      forEach: function (cb) {
        Object.keys(o.headers).forEach(function (k) {
          cb(o.headers[k], k);
        });
      },
    };
    this.__body = o.body;
  }
  Response_.prototype.text = function () {
    var self = this;
    return Promise.resolve(globalThis.__aetoxDecodeUtf8(globalThis.__aetoxB64.decode(self.__body)));
  };
  Response_.prototype.json = function () {
    return this.text().then(function (t) {
      return JSON.parse(t);
    });
  };
  Response_.prototype.arrayBuffer = function () {
    var b = globalThis.__aetoxB64.decode(this.__body);
    var ab = new ArrayBuffer(b.length);
    new Uint8Array(ab).set(b);
    return Promise.resolve(ab);
  };
  Response_.prototype.clone = function () {
    return new Response_({
      ok: this.ok,
      status: this.status,
      statusText: this.statusText,
      url: this.url,
      headers: {},
      body: this.__body,
    });
  };

  G.fetch = function (input, init) {
    var init_ = init || {};
    var urlStr = typeof input === 'string' ? input : input && input.url ? input.url : String(input);
    var method = (init_.method || (input && input.method) || 'GET').toUpperCase();
    var headers = {};
    var hs = init_.headers || (input && input.headers) || {};
    if (typeof hs.forEach === 'function') {
      hs.forEach(function (v, k) {
        headers[String(k).toLowerCase()] = String(v);
      });
    } else {
      Object.keys(hs).forEach(function (k) {
        headers[String(k).toLowerCase()] = String(hs[k]);
      });
    }
    var body = init_.body;
    var bodyStr = body === undefined || body === null ? '' : String(body);
    return new Promise(function (resolve, reject) {
      try {
        var raw = JSON.parse(N.fetch(method, urlStr, JSON.stringify(headers), bodyStr));
        resolve(new Response_(raw));
      } catch (e) {
        reject(e);
      }
    });
  };

  // ------------------------------------------------------- structuredClone
  function clone(v, seen) {
    if (v === null || typeof v !== 'object') return v;
    if (seen.has(v)) return seen.get(v);
    var out;
    if (v instanceof Date) return new Date(v.getTime());
    if (v instanceof RegExp) return new RegExp(v.source, v.flags);
    if (v instanceof ArrayBuffer) return v.slice(0);
    if (ArrayBuffer.isView(v)) {
      var ctor = v.constructor;
      if (globalThis.__aetoxBuffer && v instanceof globalThis.Buffer) {
        out = globalThis.__aetoxSetBuf(new Uint8Array(v.length));
        out.set(v);
        return out;
      }
      out = new ctor(v.length);
      out.set(v);
      return out;
    }
    if (Array.isArray(v)) {
      out = [];
      seen.set(v, out);
      for (var i = 0; i < v.length; i++) out[i] = clone(v[i], seen);
      return out;
    }
    if (v instanceof Map) {
      out = new Map();
      seen.set(v, out);
      v.forEach(function (val, k) {
        out.set(clone(k, seen), clone(val, seen));
      });
      return out;
    }
    if (v instanceof Set) {
      out = new Set();
      seen.set(v, out);
      v.forEach(function (val) {
        out.add(clone(val, seen));
      });
      return out;
    }
    out = {};
    seen.set(v, out);
    Object.keys(v).forEach(function (k) {
      out[k] = clone(v[k], seen);
    });
    return out;
  }
  G.structuredClone = function (v) {
    return clone(v, new Map());
  };

  // ---------------------------------------------------------- unsupported
  function guard(name, obj) {
    return new Proxy(obj, {
      get: function (t, k) {
        if (typeof k === 'symbol') return t[k];
        if (k in t) return t[k];
        if (k === 'then' || k === 'toJSON' || k === 'inspect' || k === '__esModule') return undefined;
        throw new Error('AetoxUnsupported: ' + name + '.' + String(k) + ' is not implemented');
      },
    });
  }

  G.process = guard('process', processObj);
  G.__nodeFs = guard('fs', fs);
  G.__nodePath = guard('path', path);
  G.__nodeUrl = guard('url', url);
  G.__nodeCrypto = guard('crypto', crypto);
  G.__nodeBuffer = guard('buffer', bufferMod);
  G.__nodeProcess = G.process;

  G.__aetoxBuiltins = {
    fs: G.__nodeFs,
    path: G.__nodePath,
    url: G.__nodeUrl,
    process: G.process,
    buffer: G.__nodeBuffer,
    crypto: G.__nodeCrypto,
  };
  G.__aetoxGuard = guard;

  // ------------------------------------------- deterministic clock and prng
  // N.now() is the job's clock: the fixed clock_ms under a deterministic
  // block, the real wall clock otherwise. N.rand() is always the same seeded
  // mulberry32 stream, so crypto.* and Math.random agree run to run.
  var RealDate = Date;
  function AetoxDate() {
    if (new.target === undefined) {
      return RealDate.apply(null, arguments);
    }
    if (arguments.length === 0) {
      return new RealDate(Math.floor(N.now()));
    }
    return new (Function.prototype.bind.apply(RealDate, [null].concat(Array.prototype.slice.call(arguments))))();
  }
  AetoxDate.prototype = RealDate.prototype;
  AetoxDate.now = function () {
    return Math.floor(N.now());
  };
  AetoxDate.parse = RealDate.parse;
  AetoxDate.UTC = RealDate.UTC;
  G.Date = AetoxDate;

  Math.random = function () {
    return N.rand();
  };
})();
