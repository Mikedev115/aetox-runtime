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
      // 'utf16le' is not a luxury: es-module-lexer's JS parser carries the
      // module text in a Buffer made with it, and Vite parses every transformed
      // module through that parser.
      if (e === 'utf16le' || e === 'utf-16le' || e === 'ucs2' || e === 'ucs-2') {
        var out16 = new Uint8Array(v.length * 2);
        for (var i = 0; i < v.length; i++) {
          var c = v.charCodeAt(i);
          out16[i * 2] = c & 0xff;
          out16[i * 2 + 1] = c >> 8;
        }
        return out16;
      }
      if (e === 'base64url') return b64decode(String(v).replace(/-/g, '+').replace(/_/g, '/'));
      throw new TypeError('Unknown encoding: ' + enc);
    }
    return new Uint8Array(v.buffer || v, v.byteOffset || 0, v.byteLength);
  }

  // ---------------------------------------------------------------- Buffer
  var BufferCtor = function Buffer(arg, enc, len) {
    // The three-argument form is `new Buffer(arrayBuffer, byteOffset, length)`
    // (node's Uint8Array subclass semantics). Node's own Buffer is a Uint8Array
    // subclass and `ws` builds its views with `new Buffer[Symbol.species](…)`,
    // so both the constructor and the species have to be the Buffer itself.
    if (arg instanceof ArrayBuffer) {
      return setBuf(new Uint8Array(arg, enc === undefined ? 0 : enc | 0, len === undefined ? arg.byteLength - (enc | 0) : len | 0));
    }
    return Buffer.from(arg, enc);
  };
  G.Buffer = BufferCtor;
  BufferCtor.__aetoxBuffer = true;
  Object.defineProperty(BufferCtor, Symbol.species, {
    configurable: true,
    get: function () {
      return BufferCtor;
    },
  });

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
    if (e === 'utf16le' || e === 'utf-16le' || e === 'ucs2' || e === 'ucs-2') {
      var s16 = '';
      for (var j = 0; j + 1 < u8.length; j += 2) s16 += String.fromCharCode(u8[j] | (u8[j + 1] << 8));
      return s16;
    }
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
  // `compare` is what Vite asks a Buffer for on every asset it reads
  // (`content.subarray(0, 8).compare(PREFIX) === 0` when it checks for a Git
  // LFS pointer), and it is the ordering `Buffer.compare` and `.sort()` use.
  BufferCtor.prototype.compare = function (other, targetStart, targetEnd, sourceStart, sourceEnd) {
    var b = other instanceof Uint8Array ? other : BufferCtor.from(other);
    var ts = targetStart === undefined ? 0 : targetStart | 0;
    var te = targetEnd === undefined ? b.length : Math.min(targetEnd | 0, b.length);
    var ss = sourceStart === undefined ? 0 : sourceStart | 0;
    var se = sourceEnd === undefined ? this.length : Math.min(sourceEnd | 0, this.length);
    var n = Math.min(te - ts, se - ss);
    for (var i = 0; i < n; i++) {
      var x = this[ss + i];
      var y = b[ts + i];
      if (x !== y) return x < y ? -1 : 1;
    }
    var la = se - ss;
    var lb = te - ts;
    if (la === lb) return 0;
    return la < lb ? -1 : 1;
  };
  BufferCtor.compare = function (a, b) {
    return BufferCtor.from(a).compare(BufferCtor.from(b));
  };
  BufferCtor.isEncodingUnused = function (enc) {
    if (typeof enc !== 'string') return false;
    var e = enc.toLowerCase();
    return (
      e === 'utf8' || e === 'utf-8' || e === 'hex' || e === 'base64' ||
      e === 'base64url' || e === 'latin1' || e === 'binary' || e === 'ascii' ||
      e === 'ucs2' || e === 'ucs-2' || e === 'utf16le' || e === 'utf-16le'
    );
  };
  BufferCtor.prototype.fillUnused = function (value, start, end, enc) {
    var s = start === undefined ? 0 : start | 0;
    var e = end === undefined ? this.length : end | 0;
    var pattern;
    if (typeof value === 'number') {
      pattern = [value & 0xff];
    } else {
      var src = typeof value === 'string' ? BufferCtor.from(value, enc || 'utf8') : BufferCtor.from(value);
      if (src.length === 0) {
        pattern = [0];
      } else {
        pattern = Array.prototype.slice.call(src);
      }
    }
    for (var i = s; i < e; i++) this[i] = pattern[(i - s) % pattern.length];
    return this;
  };
  BufferCtor.prototype.copyUnused = function (target, targetStart, sourceStart, sourceEnd) {
    var ts = targetStart === undefined ? 0 : targetStart | 0;
    var ss = sourceStart === undefined ? 0 : sourceStart | 0;
    var se = sourceEnd === undefined ? this.length : Math.min(sourceEnd | 0, this.length);
    var n = Math.max(0, Math.min(se - ss, target.length - ts));
    for (var i = 0; i < n; i++) target[ts + i] = this[ss + i];
    return n;
  };
  BufferCtor.prototype.indexOfUnused = function (value, byteOffset, enc) {
    var needle =
      typeof value === 'number' ? Uint8Array.of(value & 0xff) : typeof value === 'string' ? BufferCtor.from(value, enc || 'utf8') : value;
    var from = byteOffset === undefined ? 0 : byteOffset | 0;
    if (from < 0) from = Math.max(0, this.length + from);
    for (var i = from; i + needle.length <= this.length; i++) {
      var hit = true;
      for (var j = 0; j < needle.length; j++) {
        if (this[i + j] !== needle[j]) {
          hit = false;
          break;
        }
      }
      if (hit) return i;
    }
    return -1;
  };
  BufferCtor.prototype.includesUnused = function (value, byteOffset, enc) {
    return this.indexOfUnused(value, byteOffset, enc) !== -1;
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

  // One clock, one object. `now()` is milliseconds since the job started —
  // the same `N.perf` `process.hrtime` reads — and `timeOrigin` is the epoch
  // at which that clock read zero, so `timeOrigin + now()` is `Date.now()`.
  // That identity is what a timing line is built from; with the current clock
  // in its place, every `now()` is off by the age of the job.
  G.performance = {
    now: function () {
      return N.perf();
    },
    get timeOrigin() {
      return N.now() - N.perf();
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

  var pathPosix = {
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
      for (var i = arguments.length - 1; i >= 0; i--) {
        var p = String(arguments[i]);
        if (p === '') continue;
        resolved = resolved ? p + '/' + resolved : p;
        if (p.charAt(0) === '/') break;
      }
      if (!resolved) resolved = N.cwd();
      if (resolved.charAt(0) !== '/') resolved = N.cwd() + '/' + resolved;
      return normParts(resolved);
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
      if (ext && b.length > ext.length && b.slice(b.length - ext.length) === ext) {
        return b.slice(0, b.length - ext.length);
      }
      if (ext && b === ext) return b;
      return b;
    },
    extname: function (p) {
      var b = pathPosix.basename(p);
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
      var f = pathPosix.resolve(from).split('/').filter(Boolean);
      var t = pathPosix.resolve(to).split('/').filter(Boolean);
      var i = 0;
      while (i < f.length && i < t.length && f[i] === t[i]) i++;
      var up = [];
      for (var j = i; j < f.length; j++) up.push('..');
      return up.concat(t.slice(i)).join('/');
    },
    parse: function (p) {
      var dir = pathPosix.dirname(p);
      var base = pathPosix.basename(p);
      var ext = pathPosix.extname(p);
      return {
        root: String(p).charAt(0) === '/' ? '/' : '',
        dir: dir,
        base: base,
        ext: ext,
        name: base.slice(0, base.length - ext.length),
      };
    },
    format: function (o) {
      var dir = o.dir || o.root || '';
      var base = o.base || (o.name || '') + (o.ext || '');
      if (!dir) return base;
      return dir.charAt(dir.length - 1) === '/' ? dir + base : dir + '/' + base;
    },
    toNamespacedPath: function (p) {
      return p;
    },
  };

  // ---- win32 ---------------------------------------------------------------
  // A drive letter, a UNC share and a backslash separator are three different
  // roots, and a path that starts with one of them is already absolute:
  // `resolve('D:/x', 'y')` that treats `D:/x` as relative answers
  // `<cwd>\D:\x` — which is not a path anywhere, and is what Vite's
  // CLIENT_ENTRY chain did before this was written out (it reads its own
  // install directory to decide whether the filesystem is case-insensitive).
  var WIN_SEP = '\\';
  function isSep(c) {
    return c === 47 /* / */ || c === 92 /* \ */;
  }
  // The length of the root: 0 for a relative path, 1 for '\', 3 for 'D:\',
  // 2 for 'D:' (drive-relative), and through the share for '\\srv\share\'.
  function winRootLen(p) {
    var n = p.length;
    if (n === 0) return 0;
    if (isSep(p.charCodeAt(0))) {
      var i = 1;
      while (i < n && isSep(p.charCodeAt(i))) i++;
      if (i === 1) return 1;
      var seen = 0;
      while (i < n) {
        if (isSep(p.charCodeAt(i))) {
          seen++;
          if (seen === 2) return i + 1;
        }
        i++;
      }
      return n;
    }
    if (n >= 2 && p.charCodeAt(1) === 58 /* : */) {
      if (n > 2 && isSep(p.charCodeAt(2))) return 3;
      return 2;
    }
    return 0;
  }
  function winIsAbsolute(p) {
    p = String(p);
    var r = winRootLen(p);
    if (r === 0) return false;
    if (r === 2 && p.charCodeAt(1) === 58) return false;
    return isSep(p.charCodeAt(r - 1));
  }
  function winNormalize(p) {
    p = String(p);
    if (p === '') return '.';
    var rootLen = winRootLen(p);
    var root = p.slice(0, rootLen).split('/').join(WIN_SEP);
    var abs = winIsAbsolute(p);
    var segs = p.slice(rootLen).split(/[\\/]+/);
    var out = [];
    for (var i = 0; i < segs.length; i++) {
      var s = segs[i];
      if (s === '' || s === '.') continue;
      if (s === '..') {
        if (out.length && out[out.length - 1] !== '..') out.pop();
        else if (!abs) out.push('..');
        continue;
      }
      out.push(s);
    }
    var body = out.join(WIN_SEP);
    var r = root + body;
    var trailing = out.length > 0 && /[\\/]$/.test(p);
    if (trailing && r !== '' && !isSep(r.charCodeAt(r.length - 1))) r += WIN_SEP;
    return r === '' ? '.' : r;
  }
  function winJoin() {
    var parts = [];
    for (var i = 0; i < arguments.length; i++) {
      var a = String(arguments[i]);
      if (a === '') continue;
      parts.push(a);
    }
    if (parts.length === 0) return '.';
    return winNormalize(parts.join(WIN_SEP));
  }
  function winResolve() {
    var resolved = '';
    for (var i = arguments.length - 1; i >= 0; i--) {
      var p = String(arguments[i]);
      if (p === '') continue;
      resolved = resolved ? p + WIN_SEP + resolved : p;
      if (winIsAbsolute(p)) break;
    }
    if (!winIsAbsolute(resolved)) resolved = N.cwd() + WIN_SEP + resolved;
    return winNormalize(resolved);
  }
  function winDirname(p) {
    p = String(p);
    if (p === '') return '.';
    var rootLen = winRootLen(p);
    var end = p.length;
    while (end > rootLen && isSep(p.charCodeAt(end - 1))) end--;
    if (end <= rootLen) {
      if (rootLen === 2 && p.charCodeAt(1) === 58) return p.slice(0, 2);
      return p.slice(0, rootLen) || '.';
    }
    var i = end - 1;
    while (i >= rootLen && !isSep(p.charCodeAt(i))) i--;
    if (i < rootLen) return rootLen ? p.slice(0, rootLen) : '.';
    var j = i;
    while (j > rootLen && isSep(p.charCodeAt(j - 1))) j--;
    if (j < rootLen) j = rootLen;
    return p.slice(0, j) || (rootLen ? p.slice(0, rootLen) : '.');
  }
  function winBasename(p, ext) {
    p = String(p);
    var end = p.length;
    var rootLen = winRootLen(p);
    while (end > rootLen && isSep(p.charCodeAt(end - 1))) end--;
    var start = end;
    while (start > rootLen && !isSep(p.charCodeAt(start - 1))) start--;
    var b = p.slice(start, end);
    if (ext && b.length > ext.length && b.slice(b.length - ext.length) === ext) {
      return b.slice(0, b.length - ext.length);
    }
    return b;
  }
  function winExtname(p) {
    var b = winBasename(p);
    var i = b.lastIndexOf('.');
    if (i <= 0) return '';
    return b.slice(i);
  }
  var pathWin32 = {
    sep: WIN_SEP,
    delimiter: ';',
    join: winJoin,
    resolve: winResolve,
    dirname: winDirname,
    basename: winBasename,
    extname: winExtname,
    isAbsolute: winIsAbsolute,
    normalize: winNormalize,
    relative: function (from, to) {
      var f = winResolve(from);
      var t = winResolve(to);
      var fr = winRootLen(f);
      var tr = winRootLen(t);
      var fRoot = f.slice(0, fr).toLowerCase();
      var tRoot = t.slice(0, tr).toLowerCase();
      if (fRoot !== tRoot) return t;
      var fs2 = f.slice(fr).split(/[\\/]+/).filter(Boolean);
      var ts = t.slice(tr).split(/[\\/]+/).filter(Boolean);
      var i = 0;
      while (i < fs2.length && i < ts.length && fs2[i].toLowerCase() === ts[i].toLowerCase()) i++;
      var up = [];
      for (var j = i; j < fs2.length; j++) up.push('..');
      return up.concat(ts.slice(i)).join(WIN_SEP);
    },
    parse: function (p) {
      p = String(p);
      var rootLen = winRootLen(p);
      var dir = winDirname(p);
      var base = winBasename(p);
      var ext = winExtname(p);
      return {
        root: p.slice(0, rootLen),
        dir: dir,
        base: base,
        ext: ext,
        name: base.slice(0, base.length - ext.length),
      };
    },
    format: function (o) {
      var dir = o.dir || o.root || '';
      var base = o.base || (o.name || '') + (o.ext || '');
      if (!dir) return base;
      return isSep(dir.charCodeAt(dir.length - 1)) ? dir + base : dir + WIN_SEP + base;
    },
    toNamespacedPath: function (p) {
      return p;
    },
  };

  // Which of the two is `path` is the platform's answer, as in Node: a job on
  // Windows gets the win32 rules from `require('path')`, and both flavours stay
  // reachable as `path.posix` and `path.win32` wherever it runs.
  var path = N.platform() === 'win32' ? pathWin32 : pathPosix;
  path.posix = pathPosix;
  path.win32 = pathWin32;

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
  // `fs.Stats` and `fs.Dirent` are constructors, not just the shapes returned:
  // `etag` (which Vite bundles) writes `require('fs').Stats` and then tests
  // `stat instanceof Stats`, and a runtime that only ever returns look-alike
  // objects fails that test silently, by treating every stat as not-a-stat.
  function Stats() {}
  Stats.prototype = StatProto;
  Object.defineProperty(StatProto, 'constructor', { value: Stats, writable: true, configurable: true });
  function Dirent() {}
  var DirentProto = {
    isFile: function () {
      return this.__t === 'file';
    },
    isDirectory: function () {
      return this.__t === 'dir';
    },
    isSymbolicLink: function () {
      return this.__t === 'link';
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
  Dirent.prototype = DirentProto;
  Object.defineProperty(DirentProto, 'constructor', { value: Dirent, writable: true, configurable: true });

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
      var dir = toPath(p);
      var list = JSON.parse(N.readdir(dir));
      if (opts && (opts.withFileTypes === true)) {
        // A Dirent has to answer what a caller walks a tree with. readdirp
        // (chokidar's walker, and so Vite's) branches on `isDirectory()` and
        // recurses only where it is true: a Dirent that answers "file" for
        // everything is a corpus that watches one level of `src/` and reports
        // every edit below it as no change at all.
        return list.map(function (n) {
          var full = path.join(dir, n);
          var t = 'file';
          try {
            t = JSON.parse(N.stat(full)).type;
          } catch (e) {
            /* a dangling link: not a file and not a directory */
            t = 'other';
          }
          var d = Object.create(DirentProto);
          d.name = n;
          d.parentPath = dir;
          d.path = dir;
          d.__t = t;
          return d;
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
  fs.Stats = Stats;
  fs.Dirent = Dirent;
  function latin1(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]);
    return s;
  }
  fs.realpathSync = function (p) {
    return toPath(p);
  };
  // Node's `realpathSync` carries `.native` (the same call without a JS
  // fallback). Vite reads `fs.realpathSync.native` and calls it on every module
  // it resolves — `safeRealpathSync` — so its absence is not "a slower path",
  // it is `undefined is not a function` on the second import of a build.
  fs.realpathSync.native = fs.realpathSync;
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
    // `url.searchParams` is a URLSearchParams, built from `search` the first
    // time it is asked for and writing back through the same field, so
    // `u.searchParams.set('t', 1)` moves `u.search` as it does in Node.
    var self = this;
    Object.defineProperty(this, 'searchParams', {
      configurable: true,
      enumerable: true,
      get: function () {
        var sp = new URLSearchParamsShim(self.search);
        sp.onChange = function () {
          var s = sp.toString();
          self.search = s ? '?' + s : '';
        };
        Object.defineProperty(self, 'searchParams', {
          configurable: true,
          enumerable: true,
          value: sp,
          writable: false,
        });
        return sp;
      },
    });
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
  // A real URLSearchParams: ordered pairs, repeats kept, and iterable.
  // `Object.fromEntries(new URLSearchParams(query))` is the ordinary way a
  // Vite plugin reads a request's query string (@sveltejs/vite-plugin-svelte
  // does it on every module id), and it needs Symbol.iterator, not get().
  function URLSearchParamsShim(init) {
    this._p = [];
    this.onChange = null;
    if (typeof init === 'string') {
      var q = init.replace(/^\?/, '');
      if (q) {
        var parts = q.split('&');
        for (var i = 0; i < parts.length; i++) {
          if (!parts[i]) continue;
          var eq = parts[i].indexOf('=');
          var k = eq < 0 ? parts[i] : parts[i].slice(0, eq);
          var v = eq < 0 ? '' : parts[i].slice(eq + 1);
          this._p.push([
            decodeURIComponent(String(k).replace(/\+/g, ' ')),
            decodeURIComponent(String(v).replace(/\+/g, ' ')),
          ]);
        }
      }
    } else if (init && typeof init[Symbol.iterator] === 'function') {
      var it = init[Symbol.iterator]();
      for (var step = it.next(); !step.done; step = it.next()) {
        var pair = step.value;
        if (!pair || typeof pair[Symbol.iterator] !== 'function') {
          throw new TypeError('Each query pair must be an iterable [name, value] tuple');
        }
        this._p.push([String(pair[0]), String(pair[1])]);
      }
    } else if (init && typeof init === 'object') {
      for (var key in init) {
        if (Object.prototype.hasOwnProperty.call(init, key)) this._p.push([key, String(init[key])]);
      }
    }
  }
  var SP = URLSearchParamsShim.prototype;
  SP._changed = function () {
    if (typeof this.onChange === 'function') this.onChange();
  };
  SP.append = function (k, v) {
    this._p.push([String(k), String(v)]);
    this._changed();
  };
  SP.delete = function (k) {
    k = String(k);
    this._p = this._p.filter(function (p) {
      return p[0] !== k;
    });
    this._changed();
  };
  SP.get = function (k) {
    k = String(k);
    for (var i = 0; i < this._p.length; i++) if (this._p[i][0] === k) return this._p[i][1];
    return null;
  };
  SP.getAll = function (k) {
    k = String(k);
    return this._p.filter(function (p) {
      return p[0] === k;
    }).map(function (p) {
      return p[1];
    });
  };
  SP.has = function (k) {
    k = String(k);
    for (var i = 0; i < this._p.length; i++) if (this._p[i][0] === k) return true;
    return false;
  };
  SP.set = function (k, v) {
    k = String(k);
    v = String(v);
    var seen = false;
    var out = [];
    for (var i = 0; i < this._p.length; i++) {
      if (this._p[i][0] !== k) {
        out.push(this._p[i]);
      } else if (!seen) {
        out.push([k, v]);
        seen = true;
      }
    }
    if (!seen) out.push([k, v]);
    this._p = out;
    this._changed();
  };
  SP.sort = function () {
    this._p.sort(function (a, b) {
      return a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0;
    });
    this._changed();
  };
  // One `next()` behind keys, values and entries. Three copies of this loop is
  // how `entries` came to be the one without the `i++`: `[...params]` then
  // yields the first pair forever, and a build that reads a query string with
  // `Object.fromEntries(new URLSearchParams(q))` — vite-plugin-svelte, on every
  // module — dies of heap exhaustion instead of an error anyone can read.
  function paramIterator(p, pick) {
    var i = 0;
    var iter = {
      next: function () {
        return i < p.length ? { value: pick(p[i++]), done: false } : { value: undefined, done: true };
      },
    };
    iter[Symbol.iterator] = function () {
      return iter;
    };
    return iter;
  }
  SP.entries = function () {
    return paramIterator(this._p, function (pair) {
      return [pair[0], pair[1]];
    });
  };
  SP.keys = function () {
    return paramIterator(this._p, function (pair) {
      return pair[0];
    });
  };
  SP.values = function () {
    return paramIterator(this._p, function (pair) {
      return pair[1];
    });
  };
  SP.forEach = function (fn, thisArg) {
    for (var i = 0; i < this._p.length; i++) fn.call(thisArg, this._p[i][1], this._p[i][0], this);
  };
  SP.toString = function () {
    var out = [];
    for (var i = 0; i < this._p.length; i++) {
      out.push(encodeURIComponent(this._p[i][0]) + '=' + encodeURIComponent(this._p[i][1]));
    }
    return out.join('&');
  };
  Object.defineProperty(SP, 'size', {
    get: function () {
      return this._p.length;
    },
  });
  SP[Symbol.iterator] = SP.entries;
  G.URLSearchParams = URLSearchParamsShim;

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

  // The legacy `Url` shape: every field null until `parse` fills it in.
  function Url() {
    this.protocol = null;
    this.slashes = null;
    this.auth = null;
    this.host = null;
    this.port = null;
    this.hostname = null;
    this.hash = null;
    this.search = null;
    this.query = null;
    this.pathname = null;
    this.path = null;
    this.href = null;
  }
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
    // The legacy parser, and the `Url` class it answers with. Express's
    // `parseurl` — which Vite's dev server runs on every request — writes
    // `var Url = require('url').Url` and tests `instanceof`, so `parse` has to
    // return a real instance of it and not an object that merely looks like one.
    parse: function (input, parseQueryString, slashesDenoteHost) {
      if (input instanceof Url) return input;
      var s = String(input);
      var u = new Url();
      var rest = s;
      var m = /^([a-zA-Z][a-zA-Z0-9+.\-]*):/.exec(rest);
      if (m) {
        u.protocol = m[1].toLowerCase() + ':';
        rest = rest.slice(m[0].length);
      }
      var hashAt = rest.indexOf('#');
      if (hashAt >= 0) {
        u.hash = rest.slice(hashAt);
        rest = rest.slice(0, hashAt);
      }
      var qAt = rest.indexOf('?');
      var search = '';
      if (qAt >= 0) {
        search = rest.slice(qAt);
        rest = rest.slice(0, qAt);
      }
      u.search = search === '' ? null : search;
      if (parseQueryString) {
        var obj = Object.create(null);
        var params = parseSearch(search);
        params.forEach(function (v, k) {
          obj[k] = v;
        });
        u.query = obj;
      } else {
        u.query = search === '' ? null : search.slice(1);
      }
      var authority = null;
      var slashes = rest.slice(0, 2) === '//' || (u.protocol !== null && (slashesDenoteHost || slashesDenoteHost === undefined && u.protocol !== null));
      if (rest.slice(0, 2) === '//') {
        rest = rest.slice(2);
        var slash = rest.indexOf('/');
        if (slash >= 0) {
          authority = rest.slice(0, slash);
          rest = rest.slice(slash);
        } else {
          authority = rest;
          rest = '';
        }
      }
      if (authority !== null) {
        u.slashes = true;
        var at = authority.lastIndexOf('@');
        if (at >= 0) {
          u.auth = authority.slice(0, at);
          authority = authority.slice(at + 1);
        }
        u.host = authority;
        var colon = authority.lastIndexOf(':');
        if (colon > 0 && authority.indexOf(']') < colon) {
          u.hostname = authority.slice(0, colon);
          u.port = authority.slice(colon + 1);
        } else {
          u.hostname = authority;
          u.port = null;
        }
      } else if (slashes && !u.protocol) {
        u.slashes = slashesDenoteHost ? false : null;
      }
      u.pathname = rest === '' ? (u.protocol ? '/' : null) : rest;
      u.path = (u.pathname || '') + (u.search || '');
      u.href = (u.protocol ? u.protocol + '//' : '') + (u.host || '') + (u.path || '');
      return u;
    },
    Url: Url,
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
  // Fill an existing view in place. Both `crypto.getRandomValues` and
  // `webcrypto.getRandomValues` land here, so the two cannot drift.
  function fillRandom(arr) {
    var n = arr.byteLength;
    var src = new Uint8Array(N.randBytes(n));
    var dst = new Uint8Array(arr.buffer, arr.byteOffset, n);
    dst.set(src);
    return arr;
  }
  // The object `crypto.createHash` returns. Node's contract, in full: `update`
  // chains and takes an encoding, `digest` may be called exactly once, and
  // `copy` continues from the same state without spending the original.
  function Hash(algo) {
    this._id = N.hashNew(String(algo).toLowerCase());
    if (!this._id) {
      var e = new Error('Digest method not supported: ' + algo);
      e.code = 'ERR_OSSL_EVP_UNSUPPORTED';
      throw e;
    }
    this._done = false;
  }
  Hash.prototype.update = function (data, enc) {
    if (this._done) throw new Error('Digest already called');
    var u8 = globalThis.__aetoxToBytes(data, typeof enc === 'string' ? enc : undefined);
    N.hashUpdate(this._id, latin1(u8));
    return this;
  };
  Hash.prototype.digest = function (enc) {
    if (this._done) throw new Error('Digest already called');
    this._done = true;
    var buf = globalThis.__aetoxSetBuf(new Uint8Array(N.hashDigest(this._id)));
    return enc ? buf.toString(enc) : buf;
  };
  Hash.prototype.copy = function () {
    if (this._done) throw new Error('Digest already called');
    var h = Object.create(Hash.prototype);
    h._id = N.hashCopy(this._id);
    h._done = false;
    return h;
  };
  // ---- the keyed half of `crypto` -----------------------------------------
  //
  // The primitives are the host's (`native.rs`: `hmacNew` … `x509Parse`); this
  // half is Node's surface over them — the object a caller drives, the
  // encodings it asks for, and the names a package imports.
  function toU8(v, enc) {
    return globalThis.__aetoxToBytes(v, typeof enc === 'string' ? enc : enc && enc.encoding);
  }
  function mkBuf(u8) {
    return globalThis.__aetoxSetBuf(u8);
  }
  function bufOf(ab) {
    return globalThis.__aetoxSetBuf(new Uint8Array(ab));
  }
  function cryptErr(code, msg) {
    var e = new Error(msg);
    e.code = code;
    return e;
  }
  function utf8Of(u8) {
    return globalThis.__aetoxDecodeUtf8(u8);
  }
  function concatU8(list) {
    var n = 0;
    var i;
    for (i = 0; i < list.length; i++) n += list[i].length;
    var out = new Uint8Array(n);
    var at = 0;
    for (i = 0; i < list.length; i++) {
      out.set(list[i], at);
      at += list[i].length;
    }
    return out;
  }
  function equalBytes(a, b) {
    if (a.length !== b.length) return false;
    for (var i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
  }
  // `RSA-SHA256`, `sha-256`, `ecdsa-with-SHA256` and `sha256` are one name here:
  // the host picks the digest by it, and its own parser is what decides whether
  // it has that one.
  function digestName(alg) {
    var a = String(alg).toLowerCase();
    if (a.indexOf('rsa-') === 0) a = a.slice(4);
    if (a.indexOf('ecdsa-with-') === 0) a = a.slice(11);
    return a.replace(/-/g, '');
  }
  function keyBytes(key) {
    if (key && key.__aetoxKey) {
      if (key.type !== 'secret') throw cryptErr('ERR_CRYPTO_INVALID_KEYTYPE', 'an asymmetric key cannot be used here');
      return key._secret;
    }
    return toU8(key);
  }
  function pemOf(k) {
    if (k && k.__aetoxKey) {
      if (k.type === 'secret') throw cryptErr('ERR_CRYPTO_INVALID_KEYTYPE', 'a secret key cannot be used here');
      return k.type === 'private' ? k._info.private : k._info.public;
    }
    var u8;
    var text;
    if (typeof k === 'string') {
      if (k.indexOf('-----BEGIN') >= 0) return k;
      return '-----BEGIN KEY-----\n' + k.replace(/\s+/g, '') + '\n-----END KEY-----\n';
    }
    u8 = toU8(k);
    // A DER buffer is not text: decoding it as UTF-8 would either throw or
    // produce nonsense, so a failed decode simply means "this is DER".
    try {
      text = utf8Of(u8);
    } catch (e) {
      text = null;
    }
    if (text && text.indexOf('-----BEGIN') >= 0) return text;
    // A DER buffer: the host reads the label only to find the base64 body, and
    // the DER itself is what says which kind of key it is.
    var b = globalThis.__aetoxB64.encode(u8);
    var lines = [];
    for (var i = 0; i < b.length; i += 64) lines.push(b.slice(i, i + 64));
    return '-----BEGIN KEY-----\n' + lines.join('\n') + '\n-----END KEY-----\n';
  }
  function pemDer(text) {
    var s = String(text);
    var b = s.indexOf('-----BEGIN');
    if (b < 0) return null;
    var nl = s.indexOf('\n', b);
    if (nl < 0) return null;
    var e = s.indexOf('-----END', nl);
    if (e < 0) return null;
    return globalThis.__aetoxB64.decode(s.slice(nl + 1, e).replace(/\s+/g, ''));
  }
  function infoOf(pem) {
    var s = N.keyInfo(pem);
    return s ? JSON.parse(s) : null;
  }

  // The object `crypto.createHmac` returns; `digest` may be called once, and
  // `copy` continues from the same state without spending the original.
  function Hmac(alg, key) {
    this._id = N.hmacNew(digestName(alg), latin1(keyBytes(key)));
    if (!this._id) throw cryptErr('ERR_OSSL_EVP_UNSUPPORTED', 'Digest method not supported: ' + alg);
    this._done = false;
  }
  Hmac.prototype.update = function (data, enc) {
    if (this._done) throw new Error('Digest already called');
    N.hmacUpdate(this._id, latin1(toU8(data, enc)));
    return this;
  };
  Hmac.prototype.digest = function (enc) {
    if (this._done) throw new Error('Digest already called');
    this._done = true;
    var buf = bufOf(N.hmacDigest(this._id));
    return enc ? buf.toString(enc) : buf;
  };
  Hmac.prototype.copy = function () {
    if (this._done) throw new Error('Digest already called');
    var h = Object.create(Hmac.prototype);
    h._id = N.hmacCopy(this._id);
    h._done = false;
    return h;
  };

  // `createCipheriv`/`createDecipheriv`. The host buffers what `update` is given
  // and answers with the whole result at `final`; a caller concatenates the
  // pieces the same way either side of that, so the plaintext and the
  // ciphertext are Node's byte for byte.
  function Cipher(alg, key, iv, decrypt) {
    var kb = keyBytes(key);
    var ivb = iv === null || iv === undefined ? new Uint8Array(0) : toU8(iv);
    this._id = N.cipherNew(String(alg).toLowerCase(), latin1(kb), latin1(ivb), decrypt ? '0' : '1');
    if (!this._id) throw cryptErr('ERR_CRYPTO_UNKNOWN_CIPHER', 'Unknown cipher: ' + alg);
  }
  Cipher.prototype.update = function (data, inEnc, outEnc) {
    var buf = bufOf(N.cipherUpdate(this._id, latin1(toU8(data, inEnc))));
    return outEnc && outEnc !== 'buffer' ? buf.toString(outEnc) : buf;
  };
  Cipher.prototype['final'] = function (outEnc) {
    var buf = bufOf(N.cipherFinal(this._id));
    return outEnc && outEnc !== 'buffer' ? buf.toString(outEnc) : buf;
  };
  Cipher.prototype.setAutoPadding = function (on) {
    N.cipherPadding(this._id, on === false ? '0' : '1');
    return this;
  };
  Cipher.prototype.setAAD = function (aad) {
    N.cipherAad(this._id, latin1(toU8(aad)));
    return this;
  };
  Cipher.prototype.getAuthTag = function () {
    return bufOf(N.cipherTag(this._id));
  };
  Cipher.prototype.setAuthTag = function (tag) {
    N.cipherSetTag(this._id, latin1(toU8(tag)));
    return this;
  };

  // A key, as `createPublicKey`, `createPrivateKey` and the key-pair
  // generators hand it out. Everything the export forms need is read once,
  // when the object is made, so `export` is a string lookup.
  // The two error shapes Node's argument checking raises. A package branches
  // on `err.code`, and `ERR_INVALID_ARG_TYPE` is a `TypeError` there, not an
  // `Error`, so `instanceof TypeError` has to answer the same way.
  function argTypeErr(msg) {
    var e = new TypeError(msg);
    e.code = 'ERR_INVALID_ARG_TYPE';
    return e;
  }
  function argValueErr(msg) {
    var e = new TypeError(msg);
    e.code = 'ERR_INVALID_ARG_VALUE';
    return e;
  }
  // What Node calls the class of a key in an error message.
  function keyClassName(k) {
    return (k.type === 'secret' ? 'Secret' : k.type === 'private' ? 'Private' : 'Public') + 'KeyObject';
  }

  function KeyObject(o) {
    this.type = o.type;
    this._info = o.info || null;
    this._secret = o.secret || null;
    if (o.type === 'secret') {
      this.symmetricKeySize = this._secret.length;
      this.asymmetricKeyType = undefined;
      this.asymmetricKeyDetails = undefined;
    } else {
      this.symmetricKeySize = undefined;
      this.asymmetricKeyType = o.info.asymmetricKeyType;
      // Node carries the exponent as a BigInt: a package that compares it
      // against `65537n` gets false from a Number, so this is `BigInt`.
      this.asymmetricKeyDetails =
        o.info.asymmetricKeyType === 'rsa'
          ? { modulusLength: o.info.bits, publicExponent: BigInt(65537) }
          : { namedCurve: o.info.namedCurve };
    }
  }
  Object.defineProperty(KeyObject.prototype, '__aetoxKey', { value: true });
  // `Object.prototype.toString` is what Node answers with, so `Symbol.toStringTag`
  // is what makes `String(key)` and `key.toString()` both `[object KeyObject]`.
  Object.defineProperty(KeyObject.prototype, Symbol.toStringTag, { value: 'KeyObject' });

  /// The DER of the half of the key this object stands for.
  function keyDer(k) {
    if (k.type === 'secret') return k._secret;
    return toU8(pemDer(k.type === 'private' ? k._info.private : k._info.public));
  }

  KeyObject.prototype.export = function (opts) {
    // A secret key exports with no options at all; an asymmetric one needs to
    // be told which form, and Node's answer to being told nothing is a throw.
    if (opts === undefined) {
      if (this.type !== 'secret') {
        throw argTypeErr('The "options" argument must be of type object. Received undefined');
      }
      opts = {};
    }
    if (opts === null || typeof opts !== 'object') {
      throw argTypeErr('The "options" argument must be of type object. Received ' + (opts === null ? 'null' : typeof opts));
    }
    if (this.type === 'secret') {
      var sf = String(opts.format || 'buffer').toLowerCase();
      if (sf === 'buffer' || sf === 'der') return mkBuf(this._secret.slice());
      if (sf === 'jwk') return { kty: 'oct', k: mkBuf(this._secret.slice()).toString('base64url') };
      throw argValueErr("The property 'options.format' must be one of: undefined, 'buffer', 'jwk'. Received '" + sf + "'");
    }
    var info = this._info;
    var isPrivate = this.type === 'private';
    var format = String(opts.format || 'pem').toLowerCase();
    var type = String(opts.type || (isPrivate ? 'pkcs8' : 'spki')).toLowerCase();
    if ((isPrivate ? ['pkcs8', 'pkcs1'] : ['spki', 'pkcs1']).indexOf(type) < 0) {
      throw argValueErr("The property 'options.type' is invalid. Received '" + type + "'");
    }
    if (type === 'pkcs1' && info.asymmetricKeyType !== 'rsa') {
      throw cryptErr('ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS', 'The selected key encoding pkcs1 can only be used for RSA keys.');
    }
    var pem = isPrivate
      ? type === 'pkcs8'
        ? info.private
        : info.privatePkcs1
      : type === 'spki'
        ? info.public
        : info.publicPkcs1;
    if (!pem) throw cryptErr('ERR_CRYPTO_INVALID_KEYTYPE', 'this key has no ' + type + ' form');
    if (format === 'pem') return pem;
    if (format === 'der') return mkBuf(pemDer(pem));
    if (format === 'jwk') {
      throw new Error('AetoxUnsupported: crypto.KeyObject.export({ format: "jwk" }) is not implemented');
    }
    throw argValueErr("The property 'options.format' must be one of: 'pem', 'der'. Received '" + format + "'");
  };
  KeyObject.prototype.equals = function (other) {
    if (!other || other.__aetoxKey !== true || other.type !== this.type) return false;
    return equalBytes(keyDer(this), keyDer(other));
  };

  /// The PEM or DER a `create*Key` was handed, out of either the key itself or
  /// Node's `{ key, format, type }` options object.
  function keyArg(k) {
    if (k !== null && typeof k === 'object' && k.__aetoxKey !== true && k.key !== undefined) return k.key;
    return k;
  }
  function requireKeyMaterial(k) {
    if (k === undefined) {
      throw argTypeErr(
        'The "key" argument must be of type string or an instance of ArrayBuffer, Buffer, TypedArray, DataView, KeyObject, or CryptoKey. Received undefined'
      );
    }
    if (typeof k !== 'string' && typeof k !== 'object') {
      throw argTypeErr(
        'The "key" argument must be of type string or an instance of ArrayBuffer, Buffer, TypedArray, DataView, KeyObject, or CryptoKey. Received type ' +
          typeof k +
          ' (' +
          String(k) +
          ')'
      );
    }
    if (k.__aetoxKey === true) {
      throw argTypeErr(
        'The "key" argument must be of type string or an instance of ArrayBuffer, Buffer, TypedArray, or DataView. Received an instance of ' +
          keyClassName(k)
      );
    }
  }

  function createPrivateKey(arg) {
    var k = keyArg(arg);
    requireKeyMaterial(k);
    var info = infoOf(pemOf(k));
    if (!info) throw cryptErr('ERR_OSSL_UNSUPPORTED', 'error:1E08010C:DECODER routines::unsupported');
    // A public key is a key this decoder read and then refused, which Node
    // reports with the OpenSSL code rather than its own argument one.
    if (!info.isPrivate) throw cryptErr('ERR_OSSL_UNSUPPORTED', 'error:1E08010C:DECODER routines::unsupported');
    return new KeyObject({ type: 'private', info: info });
  }
  function createPublicKey(arg) {
    var k = keyArg(arg);
    // A private key is a public key plus a secret, so Node derives the public
    // half rather than refusing; a secret key is neither half and is refused
    // with the code that says so rather than the argument-type one.
    if (k && k.__aetoxKey === true) {
      if (k.type === 'secret') {
        var bad = new TypeError('Invalid key object type secret, expected private.');
        bad.code = 'ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE';
        throw bad;
      }
      return new KeyObject({ type: 'public', info: publicInfoOf(k._info) });
    }
    requireKeyMaterial(k);
    var info = infoOf(pemOf(k));
    if (!info) throw cryptErr('ERR_OSSL_UNSUPPORTED', 'error:1E08010C:DECODER routines::unsupported');
    return new KeyObject({ type: 'public', info: publicInfoOf(info) });
  }
  /// The public half of a key's field set: the same numbers, the secret parts
  /// blank, so `export` on it can only reach a public form.
  function publicInfoOf(info) {
    return {
      type: info.type,
      isPrivate: false,
      asymmetricKeyType: info.asymmetricKeyType,
      namedCurve: info.namedCurve,
      bits: info.bits,
      private: '',
      privatePkcs1: '',
      public: info.public,
      publicPkcs1: info.publicPkcs1,
    };
  }

  // The object `createSign`/`createVerify` return. Both take everything Node
  // takes for a key: a PEM, a DER buffer, or a KeyObject of either kind.
  function Signer(alg, verifying) {
    this._alg = digestName(alg);
    this._verify = !!verifying;
    this._chunks = [];
  }
  Signer.prototype.update = function (data, enc) {
    this._chunks.push(toU8(data, enc));
    return this;
  };
  Signer.prototype.end = function () {};
  // Node takes the key either bare or inside `{ key, dsaEncoding, padding }`;
  // the last two pick a signature encoding this runtime has one of each for,
  // so only the key itself is read here.
  function signKeyArg(key) {
    if (key !== null && typeof key === 'object' && key.__aetoxKey !== true) return key.key;
    return key;
  }
  Signer.prototype.sign = function (key, enc) {
    var data = concatU8(this._chunks);
    var buf = bufOf(N.signKey(this._alg, pemOf(signKeyArg(key)), latin1(data)));
    return enc && enc !== 'buffer' ? buf.toString(enc) : buf;
  };
  Signer.prototype.verify = function (key, sig, enc) {
    var data = concatU8(this._chunks);
    var s = typeof sig === 'string' ? toU8(sig, enc) : toU8(sig);
    return !!N.verifyKey(this._alg, pemOf(signKeyArg(key)), latin1(data), latin1(s));
  };

  function encodeKey(info, priv, enc) {
    var pub = priv
      ? info
      : {
          type: info.type,
          isPrivate: false,
          asymmetricKeyType: info.asymmetricKeyType,
          namedCurve: info.namedCurve,
          bits: info.bits,
          private: '',
          privatePkcs1: '',
          public: info.public,
          publicPkcs1: info.publicPkcs1,
        };
    if (enc === null || enc === undefined) return new KeyObject({ type: priv ? 'private' : 'public', info: pub });
    var o = typeof enc === 'string' ? { format: enc } : enc;
    var format = String(o.format || 'pem').toLowerCase();
    var type = o.type || (priv ? (info.type === 'rsa' ? 'pkcs1' : 'pkcs8') : 'spki');
    var kind = new KeyObject({ type: priv ? 'private' : 'public', info: pub });
    if (format === 'pem') return kind.export({ type: type, format: 'pem' });
    return kind.export({ type: type, format: 'der' });
  }

  function keyPair(type, options) {
    var o = options || {};
    var t = String(type).toLowerCase();
    if (t !== 'rsa' && t !== 'ec') {
      throw argValueErr("The argument 'type' must be a supported key type. Received '" + type + "'");
    }
    var param;
    if (t === 'rsa') {
      param = String(o.modulusLength || 2048);
    } else {
      param = String(o.namedCurve || 'prime256v1');
      // The curves this build has, named the way OpenSSL names them.
      var norm = param.toLowerCase().replace(/[-_]/g, '');
      if (['prime256v1', 'p256', 'secp256r1', 'secp384r1', 'p384'].indexOf(norm) < 0) {
        var curveErr = new TypeError('Invalid EC curve name');
        curveErr.code = 'ERR_CRYPTO_INVALID_CURVE';
        throw curveErr;
      }
    }
    var info = JSON.parse(N.keygen(t, param));
    return {
      publicKey: encodeKey(info, false, o.publicKeyEncoding),
      privateKey: encodeKey(info, true, o.privateKeyEncoding),
    };
  }

  // `X509Certificate`: the fields a caller reads off a certificate, parsed from
  // the DER by the host, and `raw` kept as the bytes it was made from.
  function X509Certificate(pem) {
    var text = typeof pem === 'string' ? pem : utf8Of(toU8(pem));
    var o = JSON.parse(N.x509Parse(text));
    this._text = text;
    this.subject = o.subject;
    this.issuer = o.issuer;
    this.validFrom = o.validFrom;
    this.validTo = o.validTo;
    this.serialNumber = o.serialNumber;
    this.fingerprint = o.fingerprint;
    this.fingerprint256 = o.fingerprint256;
    this.fingerprint512 = '';
    this.ca = o.ca;
    this.raw = mkBuf(globalThis.__aetoxB64.decode(o.raw));
    // The subject's key and the two extensions Node exposes are one more DER
    // walk over the same bytes; they arrive as PEM, a list of OIDs and a line
    // of text.
    var extra = JSON.parse(N.x509PublicKey(text));
    this.keyUsage = extra.keyUsage;
    this.subjectAltName = extra.subjectAltName;
    this._publicPem = extra.public;
    var from = Date.parse(o.validFrom);
    var to = Date.parse(o.validTo);
    this.validFromDate = from === from ? new Date(from) : undefined;
    this.validToDate = to === to ? new Date(to) : undefined;
  }
  // `publicKey` is a getter in Node: the key object is made the first time it
  // is read, not with the certificate.
  Object.defineProperty(X509Certificate.prototype, 'publicKey', {
    get: function () {
      if (!this._publicKey) this._publicKey = createPublicKey(this._publicPem);
      return this._publicKey;
    },
  });
  X509Certificate.prototype.checkPrivateKey = function (key) {
    return !!N.x509CheckPrivateKey(this._text, pemOf(key));
  };
  X509Certificate.prototype.verify = function (key) {
    // Node checks a certificate against a *public* key and refuses a private
    // one, so the same argument is refused here.
    if (key && key.__aetoxKey === true && key.type === 'private') {
      throw argValueErr("The argument 'pkey' is invalid. Received PrivateKeyObject");
    }
    return !!N.x509Verify(this._text, pemOf(key));
  };
  X509Certificate.prototype.toString = function () {
    return this._text;
  };
  // Node's `toJSON` answers with the PEM itself, which is also what
  // `JSON.stringify` of a certificate produces.
  X509Certificate.prototype.toJSON = function () {
    return this._text;
  };

  // `Certificate`, the pre-`X509Certificate` half of the module. Its two
  // methods take an SPKAC — the `SEQUENCE { publicKeyAndChallenge, algorithm,
  // signature }` a browser's `<keygen>` produced — and answer the SPKI and the
  // challenge inside it. Both come out of one DER walk, written here because
  // no crate in this build reads an SPKAC.
  function derLen(u8, at) {
    var b = u8[at];
    if (b < 0x80) return { len: b, hdr: 1 };
    var n = b & 0x7f;
    var v = 0;
    for (var i = 0; i < n; i++) v = v * 256 + u8[at + 1 + i];
    return { len: v, hdr: 1 + n };
  }
  // The children of a constructed value: [{ tag, start, end }] over the body.
  function derChildren(u8, start, end) {
    var out = [];
    var at = start;
    while (at < end) {
      var d = derLen(u8, at + 1);
      var body = at + 1 + d.hdr;
      var stop = body + d.len;
      if (stop > end) break;
      out.push({ tag: u8[at], start: at, body: body, end: stop });
      at = stop;
    }
    return out;
  }
  function spkacBytes(spkac) {
    if (typeof spkac === 'string') return toU8(spkac, 'base64');
    return toU8(spkac);
  }
  function Certificate() {}
  /// The two halves of an SPKAC's `publicKeyAndChallenge`, or null when the
  /// bytes are not one — Node answers such input with an empty string rather
  /// than an exception.
  function spkacParts(spkac) {
    var u8 = spkacBytes(spkac);
    if (u8.length < 2 || u8[0] !== 0x30) return null;
    var outer = derLen(u8, 1);
    var top = derChildren(u8, 2, 2 + outer.len);
    if (!top.length) return null;
    var inner = derChildren(u8, top[0].body, top[0].end);
    if (inner.length < 2) return null;
    return { spki: u8.subarray(inner[0].start, inner[0].end), challenge: u8.subarray(inner[1].body, inner[1].end) };
  }
  Certificate.prototype.exportPublicKey = function (spkac) {
    var parts = spkacParts(spkac);
    if (!parts) return '';
    return (
      '-----BEGIN PUBLIC KEY-----\n' +
      mkBuf(parts.spki).toString('base64').replace(/(.{64})/g, '$1\n').replace(/\n$/, '') +
      '\n-----END PUBLIC KEY-----\n'
    );
  };
  Certificate.prototype.exportChallenge = function (spkac) {
    var parts = spkacParts(spkac);
    if (!parts) return '';
    return mkBuf(parts.challenge);
  };

  var crypto = {
    randomUUID: function () {
      var b = randBytes(16);
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      var h = globalThis.__aetoxHex.encode(b);
      return h.slice(0, 8) + '-' + h.slice(8, 12) + '-' + h.slice(12, 16) + '-' + h.slice(16, 20) + '-' + h.slice(20);
    },
    getRandomValues: function (arr) {
      return fillRandom(arr);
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
    // The digest runs in the host (`native.rs`, `hashNew`): the SHA family is
    // the `ring` this runtime already links through rustls, and MD5 is the one
    // algorithm written out there. Bytes cross as latin1, the digest comes back
    // as an ArrayBuffer, and every output encoding is Buffer's own — so
    // 'hex', 'base64', 'base64url' and 'latin1' cannot disagree with the rest
    // of the runtime about what they mean.
    createHash: function (algo) {
      return new Hash(algo);
    },
    // Node 20's one-shot form. Vite calls exactly this (`getHash` in
    // vite/dist/node) for the filename half of every asset it emits, so a
    // runtime with only `createHash` would build nothing at all.
    hash: function (algo, data, enc) {
      var h = new Hash(algo);
      h.update(data);
      return h.digest(enc);
    },
    randomFillSync: function (buf, offset, size) {
      var view = new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength);
      var start = offset || 0;
      var len = size === undefined ? view.length - start : size;
      var src = new Uint8Array(N.randBytes(len));
      view.set(src, start);
      return buf;
    },
    // The inventories answer what this runtime can actually do, not what Node
    // has: a caller that probes a name before using it gets the truth.
    randomFill: function (buf, offset, size, cb) {
      if (typeof offset === 'function') {
        cb = offset;
        offset = 0;
        size = undefined;
      } else if (typeof size === 'function') {
        cb = size;
        size = undefined;
      }
      var err = null;
      var out = null;
      try {
        out = crypto.randomFillSync(buf, offset, size);
      } catch (e) {
        err = e;
      }
      queueMicrotask(function () {
        cb(err, out);
      });
    },
    // The inventories answer what this runtime can actually do, not what Node
    // has: a caller that probes a name before using it gets the truth.
    getHashes: function () {
      return ['md5', 'sha1', 'sha256', 'sha384', 'sha512', 'sha512-256'];
    },
    getCiphers: function () {
      return ['aes-128-cbc', 'aes-192-cbc', 'aes-256-cbc', 'aes-128-gcm', 'aes-256-gcm'];
    },
    getCurves: function () {
      return ['prime256v1', 'secp384r1'];
    },
    // `getCipherInfo` answers with the numbers OpenSSL has for the cipher, so
    // the `nid` a caller may then feed back in is the same one.
    getCipherInfo: function (nameOrNid) {
      var key = typeof nameOrNid === 'number' ? null : String(nameOrNid).toLowerCase();
      for (var i = 0; i < CIPHER_INFO.length; i++) {
        var c = CIPHER_INFO[i];
        if (key !== null ? c.alias.indexOf(key) >= 0 : c.nid === nameOrNid) {
          return {
            mode: c.mode,
            name: c.name,
            nid: c.nid,
            blockSize: c.blockSize,
            ivLength: c.ivLength,
            keyLength: c.keyLength,
          };
        }
      }
      return undefined;
    },
    // This build has no FIPS module and no engines, which is the state Node
    // reports on an ordinary build too: `getFips` is 0, `setFips` is a no-op,
    // and `setEngine` answers every name as one it does not have.
    getFips: function () {
      return 0;
    },
    setFips: function () {},
    setEngine: function (id) {
      throw cryptErr('ERR_CRYPTO_ENGINE_UNKNOWN', 'Engine "' + id + '" was not found');
    },
    secureHeapUsed: function () {
      return { total: 0, used: 0, utilization: 0, min: 0 };
    },
    // The `constants` a package reads to name a padding or a TLS version. The
    // numbers are OpenSSL's and the strings are this build's own cipher list,
    // so a caller that hands one back gets the same cipher it named.
    constants: null,
    webcrypto: null,
  };
  // `name` is what Node reports, which for GCM is OpenSSL's `id-` spelling;
  // `alias` is the name `createCipheriv` takes, so both are looked up.
  // The cipher list Node's default names, written from the ciphers this build
  // actually has rather than copied from a build that has more.
  var DEFAULT_CIPHER_LIST =
    'TLS_AES_256_GCM_SHA384:TLS_AES_128_GCM_SHA256:ECDHE-RSA-AES128-GCM-SHA256:ECDHE-ECDSA-AES128-GCM-SHA256:ECDHE-RSA-AES256-GCM-SHA384:ECDHE-ECDSA-AES256-GCM-SHA384';
  var CIPHER_INFO = [
    { name: 'aes-128-cbc', alias: ['aes-128-cbc'], mode: 'cbc', nid: 419, blockSize: 16, ivLength: 16, keyLength: 16 },
    { name: 'aes-192-cbc', alias: ['aes-192-cbc'], mode: 'cbc', nid: 423, blockSize: 16, ivLength: 16, keyLength: 24 },
    { name: 'aes-256-cbc', alias: ['aes-256-cbc'], mode: 'cbc', nid: 427, blockSize: 16, ivLength: 16, keyLength: 32 },
    { name: 'id-aes128-gcm', alias: ['aes-128-gcm', 'id-aes128-gcm'], mode: 'gcm', nid: 895, blockSize: 1, ivLength: 12, keyLength: 16 },
    { name: 'id-aes256-gcm', alias: ['aes-256-gcm', 'id-aes256-gcm'], mode: 'gcm', nid: 901, blockSize: 1, ivLength: 12, keyLength: 32 },
  ];
  crypto.constants = {
    OPENSSL_VERSION_NUMBER: 810549360,
    SSL_OP_ALL: 2147485776,
    SSL_OP_ALLOW_NO_DHE_KEX: 1024,
    SSL_OP_ALLOW_UNSAFE_LEGACY_RENEGOTIATION: 262144,
    SSL_OP_CIPHER_SERVER_PREFERENCE: 4194304,
    SSL_OP_CISCO_ANYCONNECT: 32768,
    SSL_OP_COOKIE_EXCHANGE: 8192,
    SSL_OP_CRYPTOPRO_TLSEXT_BUG: 2147483648,
    SSL_OP_DONT_INSERT_EMPTY_FRAGMENTS: 2048,
    SSL_OP_LEGACY_SERVER_CONNECT: 4,
    SSL_OP_NO_COMPRESSION: 131072,
    SSL_OP_NO_ENCRYPT_THEN_MAC: 524288,
    SSL_OP_NO_QUERY_MTU: 4096,
    SSL_OP_NO_RENEGOTIATION: 1073741824,
    SSL_OP_NO_SESSION_RESUMPTION_ON_RENEGOTIATION: 65536,
    SSL_OP_NO_SSLv2: 0,
    SSL_OP_NO_SSLv3: 33554432,
    SSL_OP_NO_TICKET: 16384,
    SSL_OP_NO_TLSv1: 67108864,
    SSL_OP_NO_TLSv1_1: 268435456,
    SSL_OP_NO_TLSv1_2: 134217728,
    SSL_OP_NO_TLSv1_3: 536870912,
    SSL_OP_PRIORITIZE_CHACHA: 2097152,
    SSL_OP_TLS_ROLLBACK_BUG: 8388608,
    ENGINE_METHOD_RSA: 1,
    ENGINE_METHOD_DSA: 2,
    ENGINE_METHOD_DH: 4,
    ENGINE_METHOD_RAND: 8,
    ENGINE_METHOD_EC: 2048,
    ENGINE_METHOD_CIPHERS: 64,
    ENGINE_METHOD_DIGESTS: 128,
    ENGINE_METHOD_PKEY_METHS: 512,
    ENGINE_METHOD_PKEY_ASN1_METHS: 1024,
    ENGINE_METHOD_ALL: 65535,
    ENGINE_METHOD_NONE: 0,
    DH_CHECK_P_NOT_SAFE_PRIME: 2,
    DH_CHECK_P_NOT_PRIME: 1,
    DH_UNABLE_TO_CHECK_GENERATOR: 4,
    DH_NOT_SUITABLE_GENERATOR: 8,
    RSA_PKCS1_PADDING: 1,
    RSA_NO_PADDING: 3,
    RSA_PKCS1_OAEP_PADDING: 4,
    RSA_X931_PADDING: 5,
    RSA_PKCS1_PSS_PADDING: 6,
    RSA_PSS_SALTLEN_DIGEST: -1,
    RSA_PSS_SALTLEN_MAX_SIGN: -2,
    RSA_PSS_SALTLEN_AUTO: -2,
    defaultCoreCipherList: DEFAULT_CIPHER_LIST,
    TLS1_VERSION: 769,
    TLS1_1_VERSION: 770,
    TLS1_2_VERSION: 771,
    TLS1_3_VERSION: 772,
    POINT_CONVERSION_COMPRESSED: 2,
    POINT_CONVERSION_UNCOMPRESSED: 4,
    POINT_CONVERSION_HYBRID: 6,
    defaultCipherList: DEFAULT_CIPHER_LIST,
  };

  crypto.createHmac = function (alg, key) {
    return new Hmac(alg, key);
  };
  crypto.pbkdf2Sync = function (password, salt, iterations, keylen, digest) {
    var ab = N.pbkdf2(
      digestName(digest || 'sha256'),
      latin1(toU8(password)),
      latin1(toU8(salt)),
      String(iterations),
      String(keylen)
    );
    return bufOf(ab);
  };
  crypto.pbkdf2 = function (password, salt, iterations, keylen, digest, cb) {
    if (typeof digest === 'function') {
      cb = digest;
      digest = 'sha256';
    }
    var err = null;
    var out = null;
    try {
      out = crypto.pbkdf2Sync(password, salt, iterations, keylen, digest);
    } catch (e) {
      err = e;
    }
    queueMicrotask(function () {
      cb(err, out);
    });
  };
  crypto.scryptSync = function (password, salt, keylen, options) {
    var o = options || {};
    var n = o.N || o.cost || 16384;
    var r = o.r || o.blockSize || 8;
    var p = o.p || o.parallelization || 1;
    var maxmem = o.maxmem || 32 * 1024 * 1024;
    var ab = N.scryptKdf(
      latin1(toU8(password)),
      latin1(toU8(salt)),
      String(n),
      String(r),
      String(p),
      String(keylen),
      String(maxmem)
    );
    return bufOf(ab);
  };
  crypto.scrypt = function (password, salt, keylen, options, cb) {
    if (typeof options === 'function') {
      cb = options;
      options = undefined;
    }
    var err = null;
    var out = null;
    try {
      out = crypto.scryptSync(password, salt, keylen, options);
    } catch (e) {
      err = e;
    }
    queueMicrotask(function () {
      cb(err, out);
    });
  };
  crypto.timingSafeEqual = function (a, b) {
    var x = toU8(a);
    var y = toU8(b);
    if (x.length !== y.length) {
      throw cryptErr('ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH', 'Input buffers must have the same byte length');
    }
    var d = 0;
    for (var i = 0; i < x.length; i++) d |= x[i] ^ y[i];
    return d === 0;
  };
  crypto.createCipheriv = function (alg, key, iv, options) {
    return new Cipher(alg, key, iv, false);
  };
  crypto.createDecipheriv = function (alg, key, iv, options) {
    return new Cipher(alg, key, iv, true);
  };
  crypto.createSign = function (alg) {
    return new Signer(alg, false);
  };
  crypto.createVerify = function (alg) {
    return new Signer(alg, true);
  };
  crypto.sign = function (alg, data, key) {
    return new Signer(alg, false).update(data).sign(key);
  };
  crypto.verify = function (alg, data, key, signature) {
    return new Signer(alg, true).update(data).verify(key, signature);
  };
  crypto.generateKeyPairSync = function (type, options) {
    return keyPair(type, options);
  };
  // Node's `generateKeyPair` is callback-only: the promise form a package
  // uses is `util.promisify(generateKeyPair)`, which works because the
  // callback is required here too.
  crypto.generateKeyPair = function (type, options, cb) {
    if (typeof options === 'function') {
      cb = options;
      options = undefined;
    }
    if (typeof cb !== 'function') {
      throw argTypeErr('The "callback" argument must be of type function. Received ' + (cb === null ? 'null' : typeof cb));
    }
    var err = null;
    var pair = null;
    try {
      pair = keyPair(type, options);
    } catch (e) {
      err = e;
    }
    queueMicrotask(function () {
      cb(err, pair && pair.publicKey, pair && pair.privateKey);
    });
  };
  // `promisify(generateKeyPair)` answers with both keys in Node, not with the
  // first callback value, so the promise a package awaits is that shape.
  crypto.generateKeyPair[Symbol.for('nodejs.util.promisify.custom')] = function (type, options) {
    return new Promise(function (resolve, reject) {
      crypto.generateKeyPair(type, options, function (err, publicKey, privateKey) {
        if (err) reject(err);
        else resolve({ publicKey: publicKey, privateKey: privateKey });
      });
    });
  };
  crypto.createPrivateKey = createPrivateKey;
  crypto.createPublicKey = createPublicKey;
  crypto.createSecretKey = function (key, enc) {
    var u8 = toU8(key, enc);
    if (key && key.__aetoxKey) u8 = keyBytes(key);
    return new KeyObject({ type: 'secret', secret: new Uint8Array(u8) });
  };
  crypto.KeyObject = KeyObject;
  crypto.X509Certificate = X509Certificate;
  crypto.Certificate = Certificate;
  // The class behind each factory, so `instanceof crypto.Sign` and
  // `new crypto.Hash('sha256')` both answer the way they do in Node.
  crypto.Hash = Hash;
  crypto.Hmac = Hmac;
  crypto.Sign = Signer;
  crypto.Verify = Signer;
  // Node keeps `Cipher` and `Decipher` as keys with no value: only the
  // iv-taking pair is a class, and a caller reading the other two gets
  // `undefined` there too.
  crypto.Cipher = undefined;
  crypto.Cipheriv = Cipher;
  crypto.Decipher = undefined;
  crypto.Decipheriv = Cipher;

  // ---- HKDF ---------------------------------------------------------------
  // `hkdfSync` answers with an ArrayBuffer, not a Buffer: that is what Node 22
  // returns, and `Buffer.from()` is how a caller turns it back.
  crypto.hkdfSync = function (digest, ikm, salt, info, keylen) {
    return N.hkdf(
      digestName(digest),
      latin1(toU8(ikm)),
      salt === undefined || salt === null ? '' : latin1(toU8(salt)),
      info === undefined || info === null ? '' : latin1(toU8(info)),
      String(keylen)
    );
  };
  crypto.hkdf = function (digest, ikm, salt, info, keylen, cb) {
    var err = null;
    var out = null;
    try {
      out = crypto.hkdfSync(digest, ikm, salt, info, keylen);
    } catch (e) {
      err = e;
    }
    queueMicrotask(function () {
      cb(err, out);
    });
  };

  // ---- asymmetric encryption ----------------------------------------------
  // One host call answers all four directions; `padding` is
  // `constants.RSA_PKCS1_PADDING` (1, the default for the two "encrypt with
  // the private key" forms) or `RSA_PKCS1_OAEP_PADDING` (4, the default for
  // the two that encrypt with the public key).
  function rsaOptions(padding, defaultPadding) {
    if (padding === null || padding === undefined) return defaultPadding;
    if (typeof padding === 'object') return defaultPadding;
    return Number(padding);
  }
  function rsaCall(op, key, data, padding, defaultPadding) {
    var k = signKeyArg(key);
    var opts = key !== null && typeof key === 'object' && key.__aetoxKey !== true ? key : {};
    return bufOf(
      N.rsaCrypt(
        op,
        pemOf(k),
        latin1(toU8(data)),
        String(rsaOptions(opts.padding === undefined ? padding : opts.padding, defaultPadding)),
        String(opts.oaepHash || '')
      )
    );
  }
  crypto.publicEncrypt = function (key, data) {
    return rsaCall('publicEncrypt', key, data, undefined, 4);
  };
  crypto.privateDecrypt = function (key, data) {
    return rsaCall('privateDecrypt', key, data, undefined, 4);
  };
  crypto.privateEncrypt = function (key, data) {
    return rsaCall('privateEncrypt', key, data, undefined, 1);
  };
  crypto.publicDecrypt = function (key, data) {
    return rsaCall('publicDecrypt', key, data, undefined, 1);
  };

  // ---- symmetric key generation -------------------------------------------
  // `generateKeySync('hmac'|'aes', { length })` is random bytes of that many
  // bits in a secret KeyObject; nothing else about the key is derived.
  function keyBits(type, options) {
    if (options === null || options === undefined || typeof options !== 'object') {
      throw argTypeErr('The "options" argument must be of type object. Received ' + (options === undefined ? 'undefined' : typeof options));
    }
    var t = String(type).toLowerCase();
    if (t !== 'hmac' && t !== 'aes') {
      throw argValueErr("The argument 'type' must be a supported key type. Received '" + type + "'");
    }
    var bits = options.length === undefined ? (t === 'aes' ? 256 : 256) : Number(options.length);
    if (bits <= 0 || bits % 8 !== 0) {
      throw argValueErr("The property 'options.length' is invalid. Received " + options.length);
    }
    return bits / 8;
  }
  crypto.generateKeySync = function (type, options) {
    return new KeyObject({ type: 'secret', secret: new Uint8Array(N.randBytes(keyBits(type, options))) });
  };
  crypto.generateKey = function (type, options, cb) {
    if (typeof options === 'function') {
      cb = options;
      options = undefined;
    }
    if (typeof cb !== 'function') {
      throw argTypeErr('The "callback" argument must be of type function. Received ' + (cb === null ? 'null' : typeof cb));
    }
    var err = null;
    var key = null;
    try {
      key = crypto.generateKeySync(type, options);
    } catch (e) {
      err = e;
    }
    queueMicrotask(function () {
      cb(err, key);
    });
  };
  // ---- webcrypto ----------------------------------------------------------
  //
  // The Web Crypto surface, over the same natives the Node surface uses. What
  // is here is the argument shapes and the key objects; no algorithm is
  // written twice. `subtle` covers the algorithms a package reaches for —
  // digest, HMAC, AES-GCM/CBC, RSASSA-PKCS1-v1_5, ECDSA, HKDF and PBKDF2 —
  // and a name outside that set rejects with a `NotSupportedError`, which is
  // what the spec says for an algorithm an implementation does not have.
  function abOf(u8) {
    var v = toU8(u8);
    return v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength);
  }
  function u8of(v) {
    return toU8(v);
  }
  function notSupported(what) {
    var e = new Error(what);
    e.name = 'NotSupportedError';
    e.code = 9;
    return e;
  }
  function hashLabel(h) {
    var n = digestName(typeof h === 'string' ? h : (h && h.name) || 'sha256');
    var m = { sha1: 'SHA-1', sha256: 'SHA-256', sha384: 'SHA-384', sha512: 'SHA-512' };
    return { name: m[n] || String(typeof h === 'string' ? h : h && h.name) };
  }
  function algOf(a) {
    return typeof a === 'string' ? { name: a } : a || {};
  }
  function algName(a) {
    return String(algOf(a).name || '').toUpperCase();
  }
  function aesBits(key) {
    return key._raw.length * 8;
  }
  function CryptoKey(o) {
    this.type = o.type;
    this.extractable = !!o.extractable;
    this.usages = o.usages ? o.usages.slice() : [];
    this.algorithm = o.algorithm;
    this._raw = o.raw || null;
    this._key = o.key || null;
  }
  Object.defineProperty(CryptoKey.prototype, Symbol.toStringTag, { value: 'CryptoKey' });

  /// A DER ECDSA signature as Web Crypto spells it: `r || s`, each padded to
  /// the curve's coordinate length.
  function ecdsaDerToRaw(der, size) {
    var u8 = toU8(der);
    if (u8[0] !== 0x30) throw new Error('bad ECDSA signature');
    var seq = derLen(u8, 1);
    var parts = derChildren(u8, 2, 2 + seq.len);
    if (parts.length < 2) throw new Error('bad ECDSA signature');
    var out = new Uint8Array(size * 2);
    for (var i = 0; i < 2; i++) {
      var v = u8.subarray(parts[i].body, parts[i].end);
      while (v.length > size && v[0] === 0) v = v.subarray(1);
      out.set(v, i * size + (size - v.length));
    }
    return out;
  }
  function ecdsaRawToDer(raw) {
    var u8 = toU8(raw);
    var half = u8.length / 2;
    function intOf(v) {
      var i = 0;
      while (i < v.length - 1 && v[i] === 0) i++;
      var body = v.subarray(i);
      var pad = body[0] & 0x80 ? 1 : 0;
      var out = new Uint8Array(2 + pad + body.length);
      out[0] = 0x02;
      out[1] = pad + body.length;
      out.set(body, 2 + pad);
      return out;
    }
    var r = intOf(u8.subarray(0, half));
    var s = intOf(u8.subarray(half));
    var out = new Uint8Array(2 + r.length + s.length);
    out[0] = 0x30;
    out[1] = r.length + s.length;
    out.set(r, 2);
    out.set(s, 2 + r.length);
    return out;
  }
  function curveSize(curve) {
    return String(curve).toUpperCase().indexOf('384') >= 0 ? 48 : 32;
  }
  /// The digest a signature runs under: the one the call names, else the one
  /// the key was generated with.
  function digestOf(alg, key) {
    return digestName(hashLabel(alg.hash || key.algorithm.hash).name);
  }

  var subtle = {
    digest: async function (algorithm, data) {
      var h = new Hash(digestName(hashLabel(algorithm).name));
      h.update(u8of(data));
      return abOf(h.digest());
    },
    importKey: async function (format, keyData, algorithm, extractable, usages) {
      var alg = algOf(algorithm);
      var name = String(alg.name || '').toUpperCase();
      var f = String(format).toLowerCase();
      if (f === 'raw') {
        var raw = new Uint8Array(u8of(keyData));
        if (name === 'HMAC') {
          return new CryptoKey({
            type: 'secret',
            extractable: extractable,
            usages: usages,
            raw: raw,
            algorithm: { name: 'HMAC', length: raw.length * 8, hash: hashLabel(alg.hash) },
          });
        }
        if (name === 'AES-GCM' || name === 'AES-CBC') {
          return new CryptoKey({
            type: 'secret',
            extractable: extractable,
            usages: usages,
            raw: raw,
            algorithm: { name: name, length: raw.length * 8 },
          });
        }
        // A KDF's input key is raw bytes too; the algorithm keeps the
        // parameters the derive call will be given later.
        if (name === 'HKDF' || name === 'PBKDF2') {
          return new CryptoKey({
            type: 'secret',
            extractable: extractable,
            usages: usages,
            raw: raw,
            algorithm: { name: name },
          });
        }
        throw notSupported('Unrecognized algorithm name');
      }
      if (f === 'spki' || f === 'pkcs8') {
        var keyObj = f === 'spki' ? createPublicKey(mkBuf(u8of(keyData))) : createPrivateKey(mkBuf(u8of(keyData)));
        return new CryptoKey({
          type: f === 'spki' ? 'public' : 'private',
          extractable: extractable,
          usages: usages,
          key: keyObj,
          algorithm: { name: name, hash: hashLabel(alg.hash) },
        });
      }
      if (f === 'jwk') {
        throw new Error('AetoxUnsupported: crypto.subtle.importKey({ format: "jwk" }) is not implemented');
      }
      throw notSupported('Unrecognized key format');
    },
    exportKey: async function (format, key) {
      var f = String(format).toLowerCase();
      if (f === 'raw') {
        if (!key._raw) throw new Error('key is not extractable as raw');
        return abOf(key._raw);
      }
      if (f === 'spki') return abOf(key._key.export({ type: 'spki', format: 'der' }));
      if (f === 'pkcs8') return abOf(key._key.export({ type: 'pkcs8', format: 'der' }));
      throw new Error('AetoxUnsupported: crypto.subtle.exportKey({ format: "jwk" }) is not implemented');
    },
    generateKey: async function (algorithm, extractable, usages) {
      var alg = algOf(algorithm);
      var name = String(alg.name || '').toUpperCase();
      if (name === 'HMAC') {
        var hb = hashLabel(alg.hash);
        var bits = alg.length === undefined ? 512 : Number(alg.length);
        return new CryptoKey({
          type: 'secret',
          extractable: extractable,
          usages: usages,
          raw: new Uint8Array(N.randBytes(bits / 8)),
          algorithm: { name: 'HMAC', length: bits, hash: hb },
        });
      }
      if (name === 'AES-GCM' || name === 'AES-CBC') {
        var abits = Number(alg.length || 256);
        return new CryptoKey({
          type: 'secret',
          extractable: extractable,
          usages: usages,
          raw: new Uint8Array(N.randBytes(abits / 8)),
          algorithm: { name: name, length: abits },
        });
      }
      if (name === 'RSASSA-PKCS1-V1_5' || name === 'RSA-OAEP' || name === 'RSA-PSS') {
        var pair = keyPair('rsa', { modulusLength: Number(alg.modulusLength || 2048) });
        var label = name === 'RSASSA-PKCS1-V1_5' ? 'RSASSA-PKCS1-v1_5' : name;
        return {
          publicKey: new CryptoKey({
            type: 'public',
            extractable: extractable,
            usages: usages.filter(function (u) {
              return u === 'verify' || u === 'encrypt' || u === 'wrapKey';
            }),
            key: pair.publicKey,
            algorithm: { name: label, modulusLength: Number(alg.modulusLength || 2048), publicExponent: new Uint8Array([1, 0, 1]), hash: hashLabel(alg.hash) },
          }),
          privateKey: new CryptoKey({
            type: 'private',
            extractable: extractable,
            usages: usages.filter(function (u) {
              return u === 'sign' || u === 'decrypt' || u === 'unwrapKey';
            }),
            key: pair.privateKey,
            algorithm: { name: label, modulusLength: Number(alg.modulusLength || 2048), publicExponent: new Uint8Array([1, 0, 1]), hash: hashLabel(alg.hash) },
          }),
        };
      }
      if (name === 'ECDSA' || name === 'ECDH') {
        var ecPair = keyPair('ec', { namedCurve: alg.namedCurve || 'P-256' });
        return {
          publicKey: new CryptoKey({
            type: 'public',
            extractable: extractable,
            usages: usages.filter(function (u) {
              return u !== 'sign' && u !== 'decrypt';
            }),
            key: ecPair.publicKey,
            algorithm: { name: name, namedCurve: alg.namedCurve || 'P-256' },
          }),
          privateKey: new CryptoKey({
            type: 'private',
            extractable: extractable,
            usages: usages.filter(function (u) {
              return u === 'sign' || u === 'deriveBits' || u === 'deriveKey';
            }),
            key: ecPair.privateKey,
            algorithm: { name: name, namedCurve: alg.namedCurve || 'P-256' },
          }),
        };
      }
      throw notSupported('Unrecognized algorithm name');
    },
    sign: async function (algorithm, key, data) {
      var alg = algOf(algorithm);
      var name = String(alg.name || key.algorithm.name || '').toUpperCase();
      if (name === 'HMAC') {
        var h = new Hmac(key.algorithm.hash.name, key._raw);
        h.update(u8of(data));
        return abOf(h.digest());
      }
      if (name === 'RSASSA-PKCS1-V1_5' || name === 'RSA-PSS') {
        return abOf(N.signKey(digestOf(alg, key), pemOf(key._key), latin1(u8of(data))));
      }
      if (name === 'ECDSA') {
        var der = bufOf(N.signKey(digestOf(alg, key), pemOf(key._key), latin1(u8of(data))));
        return abOf(ecdsaDerToRaw(der, curveSize(key.algorithm.namedCurve)));
      }
      throw notSupported('Unrecognized algorithm name');
    },
    verify: async function (algorithm, key, signature, data) {
      var alg = algOf(algorithm);
      var name = String(alg.name || key.algorithm.name || '').toUpperCase();
      if (name === 'HMAC') {
        var h = new Hmac(key.algorithm.hash.name, key._raw);
        h.update(u8of(data));
        return equalBytes(toU8(h.digest()), u8of(signature));
      }
      if (name === 'RSASSA-PKCS1-V1_5' || name === 'RSA-PSS') {
        return !!N.verifyKey(digestOf(alg, key), pemOf(key._key), latin1(u8of(data)), latin1(u8of(signature)));
      }
      if (name === 'ECDSA') {
        var der = ecdsaRawToDer(u8of(signature));
        return !!N.verifyKey(digestOf(alg, key), pemOf(key._key), latin1(u8of(data)), latin1(der));
      }
      throw notSupported('Unrecognized algorithm name');
    },
    encrypt: async function (algorithm, key, data) {
      var alg = algOf(algorithm);
      var name = String(alg.name || key.algorithm.name || '').toUpperCase();
      if (name === 'AES-GCM') {
        var c = new Cipher('aes-' + aesBits(key) + '-gcm', key._raw, u8of(alg.iv), false);
        if (alg.additionalData) c.setAAD(u8of(alg.additionalData));
        var ct = concatU8([u8of(c.update(u8of(data))), u8of(c['final']())]);
        return abOf(concatU8([ct, u8of(c.getAuthTag())]));
      }
      if (name === 'AES-CBC') {
        var cb = new Cipher('aes-' + aesBits(key) + '-cbc', key._raw, u8of(alg.iv), false);
        return abOf(concatU8([u8of(cb.update(u8of(data))), u8of(cb['final']())]));
      }
      throw notSupported('Unrecognized algorithm name');
    },
    decrypt: async function (algorithm, key, data) {
      var alg = algOf(algorithm);
      var name = String(alg.name || key.algorithm.name || '').toUpperCase();
      if (name === 'AES-GCM') {
        var all = u8of(data);
        var tagLen = (alg.tagLength === undefined ? 128 : Number(alg.tagLength)) / 8;
        var d = new Cipher('aes-' + aesBits(key) + '-gcm', key._raw, u8of(alg.iv), true);
        d.setAuthTag(all.subarray(all.length - tagLen));
        if (alg.additionalData) d.setAAD(u8of(alg.additionalData));
        return abOf(concatU8([u8of(d.update(all.subarray(0, all.length - tagLen))), u8of(d['final']())]));
      }
      if (name === 'AES-CBC') {
        var db = new Cipher('aes-' + aesBits(key) + '-cbc', key._raw, u8of(alg.iv), true);
        return abOf(concatU8([u8of(db.update(u8of(data))), u8of(db['final']())]));
      }
      throw notSupported('Unrecognized algorithm name');
    },
    deriveBits: async function (algorithm, baseKey, length) {
      var alg = algOf(algorithm);
      var name = String(alg.name || '').toUpperCase();
      if (name === 'HKDF') {
        return abOf(
          N.hkdf(
            digestName(hashLabel(alg.hash).name),
            latin1(baseKey._raw),
            alg.salt ? latin1(u8of(alg.salt)) : '',
            alg.info ? latin1(u8of(alg.info)) : '',
            String(Number(length) / 8)
          )
        );
      }
      if (name === 'PBKDF2') {
        return abOf(
          N.pbkdf2(
            digestName(hashLabel(alg.hash).name),
            latin1(baseKey._raw),
            latin1(u8of(alg.salt)),
            String(Number(alg.iterations)),
            String(Number(length) / 8)
          )
        );
      }
      throw notSupported('Unrecognized algorithm name');
    },
    deriveKey: async function (algorithm, baseKey, derivedKeyType, extractable, usages) {
      var bits = await subtle.deriveBits(algorithm, baseKey, Number(derivedKeyType.length || 256));
      return subtle.importKey('raw', bits, derivedKeyType, extractable, usages);
    },
    wrapKey: async function (format, key, wrappingKey, wrapAlgorithm) {
      var raw = await subtle.exportKey(format, key);
      return subtle.encrypt(wrapAlgorithm, wrappingKey, raw);
    },
    unwrapKey: async function (format, wrappedKey, unwrappingKey, unwrapAlgorithm, unwrappedKeyAlgorithm, extractable, usages) {
      var raw = await subtle.decrypt(unwrapAlgorithm, unwrappingKey, wrappedKey);
      return subtle.importKey(format, raw, unwrappedKeyAlgorithm, extractable, usages);
    },
  };

  function Crypto() {}
  Crypto.prototype.getRandomValues = function (arr) {
    if (arr.byteLength > 65536) {
      var e = new Error('The ArrayBufferView\'s byte length (' + arr.byteLength + ') exceeds the number of bytes of entropy available via this API (65536)');
      e.name = 'QuotaExceededError';
      e.code = 22;
      throw e;
    }
    return fillRandom(arr);
  };
  Crypto.prototype.randomUUID = function () {
    return crypto.randomUUID();
  };
  Object.defineProperty(Crypto.prototype, 'subtle', {
    get: function () {
      return subtle;
    },
  });
  Object.defineProperty(Crypto.prototype, Symbol.toStringTag, { value: 'Crypto' });
  crypto.webcrypto = new Crypto();
  crypto.subtle = subtle;
  crypto.getRandomValues = function (arr) {
    return crypto.webcrypto.getRandomValues(arr);
  };

  // The names this runtime does not have. A package reads them at import time
  // (`const { createHash } = require('node:crypto')`), and the guard below
  // would otherwise answer that access with a throw before the module even
  // finished loading. Present and named, they fail where they are used.
  [
    'createDiffieHellman', 'createDiffieHellmanGroup', 'createECDH', 'DiffieHellman',
    'DiffieHellmanGroup', 'ECDH', 'diffieHellman', 'getDiffieHellman',
    'checkPrime', 'checkPrimeSync', 'generatePrime', 'generatePrimeSync',
  ].forEach(function (k) {
    if (crypto[k] === undefined) crypto[k] = unsupportedFn('crypto.' + k);
  });
  G.crypto = crypto;

  // --------------------------------------------------------------- buffer
  // ---- WebAssembly, kept alive while it compiles ---------------------------
  //
  // V8 compiles WebAssembly on a platform worker and reports the result through
  // the platform's task runner, which this host pumps once per turn of the event
  // loop. A job whose only outstanding work is that compilation — `await
  // WebAssembly.instantiate(bytes)` with nothing else pending — would be
  // declared finished before the completion arrived, because the loop's
  // emptiness is decided by timers and sockets alone.
  //
  // So the async forms hold the loop open themselves, with a 5 ms timer that is
  // cleared the moment they settle. That timer is also what makes the loop turn
  // that runs the completion task. The sync forms need none of this: they
  // compile on the calling thread and return the module.
  if (typeof WebAssembly === 'object' && WebAssembly !== null) {
    var waKeep = function (p) {
      var iv = setInterval(function () {}, 5);
      var done = function () {
        clearInterval(iv);
      };
      return p.then(
        function (v) {
          done();
          return v;
        },
        function (e) {
          done();
          throw e;
        }
      );
    };
    var waCompile = WebAssembly.compile;
    var waInstantiate = WebAssembly.instantiate;
    WebAssembly.compile = function (bytes) {
      return waKeep(waCompile.call(WebAssembly, bytes));
    };
    WebAssembly.instantiate = function (bytes, imports) {
      return waKeep(waInstantiate.call(WebAssembly, bytes, imports));
    };
  }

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
    // Top-level in Node's buffer module (undici destructures it there), not
    // only under `constants`.
    kStringMaxLength: 536870888,
    kMaxLength: 4294967296,
    // kStringMaxLength is V8's String::kMaxLength (Node 22 reports the same
    // number on x64); undici reads it at import time and refuses the module
    // without it, which is how jsdom's own dependency chain stopped here.
    constants: {
      MAX_LENGTH: 4294967296,
      MAX_STRING_LENGTH: 536870888,
      kStringMaxLength: 536870888,
    },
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
