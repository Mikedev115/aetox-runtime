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

  // A line of the console. A program that put its own `write` on `process.stdout`
  // hears it there, as in node; not in a test, where the runner keeps the console.
  function emit(fn, text) {
    var std = G.__aetoxStd;
    var s = std && (fn === N.print ? std.out : std.err);
    if (s && s.write !== (fn === N.print ? std.outWrite : std.errWrite)) s.write(text + '\n');
    else fn(text);
  }
  G.__aetoxLine = emit;

  var console_ = {
    log: function () {
      emit(N.print, G.__aetoxFormat(arguments));
    },
    info: function () {
      emit(N.print, G.__aetoxFormat(arguments));
    },
    debug: function () {
      emit(N.print, G.__aetoxFormat(arguments));
    },
    warn: function () {
      emit(N.eprint, G.__aetoxFormat(arguments));
    },
    error: function () {
      emit(N.eprint, G.__aetoxFormat(arguments));
    },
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

  // Decoded on the host: `String::from_utf8_lossy` is the same answer Node gives
  // (U+FFFD where the bytes are not UTF-8) and one call, against a loop that
  // built a rope one code point at a time and threw `RangeError: Invalid code
  // point` on the first non-UTF-8 byte — three binary assets in the harness
  // frontend hit exactly that.
  function decodeUtf8(buf) {
    var ab = buf && buf.buffer;
    if (ab instanceof ArrayBuffer) return N.decodeUtf8(ab, buf.byteOffset | 0, buf.byteLength | 0);
    var copy = new Uint8Array(buf.length);
    copy.set(buf);
    return N.decodeUtf8(copy.buffer, 0, copy.length);
  }

  var LABELS = {
    'utf-8': 'utf-8', utf8: 'utf-8', 'unicode-1-1-utf-8': 'utf-8', hex: 'hex',
    'utf-16le': 'utf-16le', 'utf-16': 'utf-16le', 'ucs-2': 'utf-16le', unicode: 'utf-16le', 'utf-16be': 'utf-16be',
    latin1: 'windows-1252', 'iso-8859-1': 'windows-1252', 'windows-1252': 'windows-1252', ascii: 'windows-1252', 'us-ascii': 'windows-1252', l1: 'windows-1252',
  };
  // 0x80 to 0x9f of windows-1252; every other byte is its own code point.
  var CP1252 = '\u20ac\u0081\u201a\u0192\u201e\u2026\u2020\u2021\u02c6\u2030\u0160\u2039\u0152\u008d\u017d\u008f\u0090\u2018\u2019\u201c\u201d\u2022\u2013\u2014\u02dc\u2122\u0161\u203a\u0153\u009d\u017e\u0178';
  function TextDecoderShim(enc, opts) {
    var label = String(enc === undefined ? 'utf-8' : enc).trim().toLowerCase();
    var other = LABELS[label] ? '' : N.encodingName(label);
    if (!LABELS[label] && !other) {
      var e = new RangeError('The "' + enc + '" encoding is not supported');
      e.code = 'ERR_ENCODING_NOT_SUPPORTED';
      throw e;
    }
    this.encoding = LABELS[label] || other;
    this.fatal = !!(opts && opts.fatal);
    this.ignoreBOM = !!(opts && opts.ignoreBOM);
    // Bytes of a character that the next chunk ends, and whether one has come.
    Object.defineProperty(this, '_rest', { value: null, writable: true });
    Object.defineProperty(this, '_begun', { value: false, writable: true });
  }
  // How many bytes at the end begin a character that is not whole yet.
  function unfinished(u8) {
    for (var back = 1; back <= 3 && back <= u8.length; back++) {
      var b = u8[u8.length - back];
      if ((b & 0xc0) === 0x80) continue;
      var need = b >= 0xf0 && b < 0xf5 ? 4 : b >= 0xe0 && b < 0xf0 ? 3 : b >= 0xc2 && b < 0xe0 ? 2 : 1;
      return need > back ? back : 0;
    }
    return 0;
  }
  TextDecoderShim.prototype.decode = function (buf, opts) {
    if (buf !== undefined && !ArrayBuffer.isView(buf) && !/ArrayBuffer\]$/.test(Object.prototype.toString.call(buf))) {
      var bad = new TypeError('The "list" argument must be an instance of SharedArrayBuffer, ArrayBuffer or ArrayBufferView.');
      bad.code = 'ERR_INVALID_ARG_TYPE';
      throw bad;
    }
    var more = !!(opts && opts.stream);
    var u8 =
      buf === undefined || buf === null
        ? new Uint8Array(0)
        : buf instanceof Uint8Array ? buf : new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength);
    if (this._rest) {
      var joined = new Uint8Array(this._rest.length + u8.length);
      joined.set(this._rest);
      joined.set(u8, this._rest.length);
      u8 = joined;
      this._rest = null;
    }
    var enc = this.encoding;
    if (more) {
      var keep = enc === 'utf-8' ? unfinished(u8) : enc.slice(0, 6) === 'utf-16' ? u8.length % 2 : 0;
      if (keep) {
        this._rest = u8.slice(u8.length - keep);
        u8 = u8.subarray(0, u8.length - keep);
      }
    }
    var out = '';
    if (enc === 'utf-8') {
      out = decodeUtf8(u8);
      if (this.fatal && out.indexOf('\ufffd') >= 0) {
        // One that was sent as such is no error.
        var again = new TextEncoderShim().encode(out);
        var same = again.length === u8.length;
        for (var i = 0; same && i < u8.length; i++) same = again[i] === u8[i];
        if (!same) {
          var e = new TypeError('The encoded data was not valid for encoding utf-8');
          e.code = 'ERR_ENCODING_INVALID_ENCODED_DATA';
          throw e;
        }
      }
    } else if (enc === 'hex') {
      for (var h = 0; h < u8.length; h++) out += (u8[h] < 16 ? '0' : '') + u8[h].toString(16);
    } else if (enc === 'windows-1252') {
      for (var l = 0; l < u8.length; l++) out += u8[l] >= 0x80 && u8[l] < 0xa0 ? CP1252[u8[l] - 0x80] : String.fromCharCode(u8[l]);
    } else if (LABELS[enc]) {
      var hi = enc === 'utf-16be' ? 0 : 1;
      for (var u = 0; u + 1 < u8.length; u += 2) out += String.fromCharCode((u8[u + hi] << 8) | u8[u + 1 - hi]);
      if (u8.length % 2) out += '\ufffd';
      out = out.toWellFormed();
    }
    if (enc !== 'hex' && !LABELS[enc]) {
      // One of the old encodings, by the host's tables. Its bytes wait for the end:
      // only there is it known that the last character is whole.
      if (more) {
        this._rest = u8.slice();
        return '';
      }
      out = N.decodeText(enc, u8.buffer, u8.byteOffset, u8.byteLength);
    }
    if (!this._begun && out.length) {
      if (!this.ignoreBOM && enc !== 'hex' && out.charCodeAt(0) === 0xfeff) out = out.slice(1);
      this._begun = true;
    }
    if (!more) this._begun = false;
    return out;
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
  // In 8 K blocks, for the reason `latin1()` gives below: one `+=` per byte is
  // a cons cell per byte, and a 23 MB payload is 23 M of them.
  function latin1Decode(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i += 8192) {
      s += String.fromCharCode.apply(null, u8.subarray(i, i + 8192));
    }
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

  // Stricter than Buffer's base64: what is not base64 is an error, not skipped.
  G.atob = function (s) {
    var t = String(s).replace(/[\t\n\f\r ]/g, '');
    if (t.length % 4 === 0) t = t.replace(/==?$/, '');
    if (t.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(t)) {
      throw new G.DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError');
    }
    while (t.length % 4) t += '=';
    return latin1Decode(b64decode(t));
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
    // Of the Buffer in place by now (js/node/node-base.js).
    if (u8 instanceof G.Buffer) return u8;
    Object.setPrototypeOf(u8, G.Buffer.prototype);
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
  // ---- fixed-width numbers ----------------------------------------------
  // Node's whole `readUInt16BE` / `writeUInt32LE` family, over a `DataView`
  // onto the same bytes. It is the one thing every wire protocol reaches for
  // first — a WebSocket frame header is two bytes read with `readUInt16BE`,
  // and Vite's dev server reads exactly that on every frame — so a Buffer
  // without it is a dev server that dies on the first HMR message.
  function viewOfBuf(b) {
    return new DataView(b.buffer, b.byteOffset, b.byteLength);
  }
  function rangeOf(b, off, bytes, name) {
    if (off < 0 || off + bytes > b.length) {
      var e = new RangeError(
        'The value of "offset" is out of range. It must be >= 0 and <= ' +
          (b.length - bytes) +
          '. Received ' +
          off
      );
      e.code = 'ERR_OUT_OF_RANGE';
      throw e;
    }
  }
  var NUMBERVIEWS = {
    UInt8: ['getUint8', 'setUint8', 1, undefined],
    Int8: ['getInt8', 'setInt8', 1, undefined],
    UInt16LE: ['getUint16', 'setUint16', 2, true],
    UInt16BE: ['getUint16', 'setUint16', 2, false],
    Int16LE: ['getInt16', 'setInt16', 2, true],
    Int16BE: ['getInt16', 'setInt16', 2, false],
    UInt32LE: ['getUint32', 'setUint32', 4, true],
    UInt32BE: ['getUint32', 'setUint32', 4, false],
    Int32LE: ['getInt32', 'setInt32', 4, true],
    Int32BE: ['getInt32', 'setInt32', 4, false],
    FloatLE: ['getFloat32', 'setFloat32', 4, true],
    FloatBE: ['getFloat32', 'setFloat32', 4, false],
    DoubleLE: ['getFloat64', 'setFloat64', 8, true],
    DoubleBE: ['getFloat64', 'setFloat64', 8, false],
    BigUInt64LE: ['getBigUint64', 'setBigUint64', 8, true],
    BigUInt64BE: ['getBigUint64', 'setBigUint64', 8, false],
    BigInt64LE: ['getBigInt64', 'setBigInt64', 8, true],
    BigInt64BE: ['getBigInt64', 'setBigInt64', 8, false],
  };
  Object.keys(NUMBERVIEWS).forEach(function (name) {
    var spec = NUMBERVIEWS[name];
    var getter = spec[0];
    var setter = spec[1];
    var bytes = spec[2];
    var little = spec[3];
    BufferCtor.prototype['read' + name] = function (off) {
      var o = off === undefined ? 0 : off | 0;
      rangeOf(this, o, bytes, 'read' + name);
      var d = viewOfBuf(this);
      return little === undefined ? d[getter](o) : d[getter](o, little);
    };
    BufferCtor.prototype['write' + name] = function (value, off) {
      var o = off === undefined ? 0 : off | 0;
      rangeOf(this, o, bytes, 'write' + name);
      var d = viewOfBuf(this);
      if (little === undefined) d[setter](o, value);
      else d[setter](o, value, little);
      return o + bytes;
    };
  });
  // The variable-width pair (`readUIntLE(offset, byteLength)`), up to six
  // bytes, which is what Node allows and what "a 48-bit timestamp" needs.
  function readVar(b, off, len, signed, little, name) {
    var o = off === undefined ? 0 : off | 0;
    if (!(len > 0 && len <= 6)) {
      var e = new RangeError(
        'The value of "byteLength" is out of range. It must be >= 1 and <= 6. Received ' + len
      );
      e.code = 'ERR_OUT_OF_RANGE';
      throw e;
    }
    rangeOf(b, o, len, name);
    var n = 0;
    for (var i = 0; i < len; i++) {
      var byte = b[little ? o + i : o + len - 1 - i];
      n = n * 256 + byte;
    }
    if (signed) {
      var half = Math.pow(2, len * 8 - 1);
      if (n >= half) n -= half * 2;
    }
    return n;
  }
  function writeVar(b, value, o0, len, little, name) {
    var o = o0 === undefined ? 0 : o0 | 0;
    if (!(len > 0 && len <= 6)) {
      var e = new RangeError(
        'The value of "byteLength" is out of range. It must be >= 1 and <= 6. Received ' + len
      );
      e.code = 'ERR_OUT_OF_RANGE';
      throw e;
    }
    rangeOf(b, o, len, name);
    var n = value | 0;
    if (value < 0) n = value + 0x100000000 * Math.ceil(-value / 0x100000000);
    for (var i = 0; i < len; i++) {
      b[little ? o + i : o + len - 1 - i] = (n / Math.pow(256, i)) & 0xff;
    }
    return o + len;
  }
  BufferCtor.prototype.readUIntLE = function (off, len) {
    return readVar(this, off, len, false, true, 'readUIntLE');
  };
  BufferCtor.prototype.readUIntBE = function (off, len) {
    return readVar(this, off, len, false, false, 'readUIntBE');
  };
  BufferCtor.prototype.readIntLE = function (off, len) {
    return readVar(this, off, len, true, true, 'readIntLE');
  };
  BufferCtor.prototype.readIntBE = function (off, len) {
    return readVar(this, off, len, true, false, 'readIntBE');
  };
  BufferCtor.prototype.writeUIntLE = function (v, off, len) {
    return writeVar(this, v, off, len, true, 'writeUIntLE');
  };
  BufferCtor.prototype.writeUIntBE = function (v, off, len) {
    return writeVar(this, v, off, len, false, 'writeUIntBE');
  };
  BufferCtor.prototype.writeIntLE = function (v, off, len) {
    return writeVar(this, v, off, len, true, 'writeIntLE');
  };
  BufferCtor.prototype.writeIntBE = function (v, off, len) {
    return writeVar(this, v, off, len, false, 'writeIntBE');
  };
  // `readUint8`/`writeUint8` and friends: the same functions under the
  // lowercase spelling Node added beside them.
  Object.keys(NUMBERVIEWS).forEach(function (name) {
    var lower = 'readUint' + name.slice(4);
    var lowerSet = 'writeUint' + name.slice(4);
    if (name.slice(0, 4) === 'UInt') {
      BufferCtor.prototype[lower] = BufferCtor.prototype['read' + name];
      BufferCtor.prototype[lowerSet] = BufferCtor.prototype['write' + name];
    }
  });
  ['BigUInt64LE', 'BigUInt64BE', 'UIntLE', 'UIntBE'].forEach(function (name) {
    ['read', 'write'].forEach(function (verb) {
      BufferCtor.prototype[verb + name.replace('UInt', 'Uint')] = BufferCtor.prototype[verb + name];
    });
  });
  [[16, 2], [32, 4], [64, 8]].forEach(function (s) {
    BufferCtor.prototype['swap' + s[0]] = function () {
      if (this.length % s[1]) {
        var e = new RangeError('Buffer size must be a multiple of ' + s[0] + '-bits');
        e.code = 'ERR_INVALID_BUFFER_SIZE';
        throw e;
      }
      for (var i = 0; i < this.length; i += s[1]) this.subarray(i, i + s[1]).reverse();
      return this;
    };
  });
  [['ascii', 'ascii'], ['base64', 'base64'], ['base64url', 'base64url'], ['latin1', 'latin1'], ['hex', 'hex'], ['ucs2', 'utf16le'], ['utf8', 'utf8']].forEach(function (p) {
    BufferCtor.prototype[p[0] + 'Slice'] = function (a, b) {
      return this.toString(p[1], a, b);
    };
    BufferCtor.prototype[p[0] + 'Write'] = function (s, off, len) {
      return this.write(s, off === undefined ? 0 : off, len === undefined ? this.length : len, p[1]);
    };
  });
  BufferCtor.poolSize = 8192;
  BufferCtor.allocUnsafeSlow = function (n) {
    return BufferCtor.alloc(n);
  };
  BufferCtor.of = function () {
    return BufferCtor.from(Array.prototype.slice.call(arguments));
  };
  BufferCtor.copyBytesFrom = function (view, off, len) {
    var part = view.subarray(off || 0, len === undefined ? undefined : (off || 0) + len);
    return BufferCtor.from(new Uint8Array(part.buffer, part.byteOffset, part.byteLength));
  };
  BufferCtor.isEncoding = function (enc) {
    if (typeof enc !== 'string') return false;
    var e = enc.toLowerCase();
    return (
      e === 'utf8' || e === 'utf-8' || e === 'hex' || e === 'base64' ||
      e === 'base64url' || e === 'latin1' || e === 'binary' || e === 'ascii' ||
      e === 'ucs2' || e === 'ucs-2' || e === 'utf16le' || e === 'utf-16le'
    );
  };
  BufferCtor.prototype.fill = function (value, start, end, enc) {
    if (typeof start === 'string') {
      enc = start;
      start = undefined;
    } else if (typeof end === 'string') {
      enc = end;
      end = undefined;
    }
    var s = start === undefined ? 0 : start | 0;
    var e = end === undefined ? this.length : end | 0;
    var pattern;
    if (typeof value === 'number' || typeof value === 'boolean' || value === undefined) {
      pattern = [Number(value || 0) & 0xff];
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
  BufferCtor.prototype.copy = function (target, targetStart, sourceStart, sourceEnd) {
    var ts = targetStart === undefined ? 0 : targetStart | 0;
    var ss = sourceStart === undefined ? 0 : sourceStart | 0;
    var se = sourceEnd === undefined ? this.length : Math.min(sourceEnd | 0, this.length);
    var n = Math.max(0, Math.min(se - ss, target.length - ts));
    // Through `set`: source and target may be one buffer, and overlap.
    target.set(this.subarray(ss, ss + n), ts);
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
  // `buf.indexOf(string)` searches for the BYTES of a string; the inherited
  // `%TypedArray%.prototype.indexOf` compares numbers, so a string needle is
  // -1 however many times it appears. The MCP SDK's stdio reader is built on
  // exactly that call (`Buffer.concat([...]).indexOf('\n')`), so without this
  // a server never sees a message — the lane S MCP fixture (K14) hung on it.
  BufferCtor.prototype.indexOf = BufferCtor.prototype.indexOfUnused;
  BufferCtor.prototype.includes = BufferCtor.prototype.includesUnused;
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
  // Node's `process.exitCode` is undefined until something sets it, and
  // packages test it exactly that way: `if (process.exitCode == null)
  // process.exitCode = 1` is how vitest decides its own startup failure is a
  // failure, and a runtime that answered 0 made that guard false — so its
  // `process.exit()` left status 0 and a run that failed looked green.
  // `process.exit()` with no argument still means 0 when nothing was set,
  // which is the `exitCode || 0` below.
  var exitCode;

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
  var envRead = false;
  function envRefresh() {
    // A job's environment is one from its start to its end, and `__aetoxResetJob` says
    // when that is. Asked on every read, the host was 15 us of each: a page of React
    // reads NODE_ENV thousands of times.
    if (envRead) return;
    var keys = N.envKeys();
    var names = Array.isArray(keys) ? keys : [];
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
    envRead = true;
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
      // The clock of every Date from here on, as in node.
      if (k === 'TZ') N.setTimeZone(t[k]);
      return true;
    },
    deleteProperty: function (t, k) {
      delete t[k];
      if (k === 'TZ') N.setTimeZone('');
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
    G.__aetoxEnv = undefined;
    if (contextOn) N.contextSet(undefined);
    envRead = false;
    argvRaw = null;
    argvArr = null;
  };

  // ------------------------------------------------------------------ stdio
  //
  // `process.stdout` and `process.stderr` are the program's own descriptors,
  // not a log of what it printed. Node's own note on process I/O is the rule
  // this follows: a write goes to the fd, and on Windows it is synchronous for
  // a file, a pipe and a TTY alike, so `process.stdout.write(buf)` of 256
  // arbitrary bytes comes back out as those 256 bytes and a write cannot be
  // reordered behind the statement that followed it.
  //
  // The host has two ways to do that, and the job says which one is his: in raw
  // mode (what `run`, `-e`/`-p` and a compiled program get) `N.writeFd` puts the
  // bytes straight on fd 1/2; under `--json` the same call produces the event
  // line the gates parse. Nothing above this line can tell the difference.
  function stdWrite(fd, chunk, enc) {
    if (typeof enc === 'function') enc = undefined;
    var v = chunk;
    if (typeof chunk === 'string' && enc && enc !== 'utf8' && enc !== 'utf-8' && G.Buffer) {
      // Node encodes with the encoding the caller named; a Buffer is those bytes.
      try {
        v = G.Buffer.from(chunk, enc);
      } catch (e) {
        v = chunk;
      }
    }
    if (N.writeFd) {
      N.writeFd(fd, v);
      return true;
    }
    // A host without the native (an older snapshot) keeps the old path.
    if (fd === 1) N.print(String(v));
    else N.eprint(String(v));
    return true;
  }

  // The event methods a package calls before it writes — `process.stdout.on(
  // 'error', fn)`, `once('drain')`, `cork()` — exist so that adding one is not
  // a TypeError on a stream that can never fail or fill.
  function stdStream(fd, tty) {
    var s = {
      fd: fd,
      writable: true,
      readable: false,
      destroyed: false,
      writableEnded: false,
      writableNeedDrain: false,
      _isStdio: true,
      // Node's isTTY is `undefined` when the descriptor is not a terminal, not
      // `false` — `if (process.stdout.isTTY)` is the idiom.
      isTTY: tty ? true : undefined,
      columns: tty ? 80 : undefined,
      rows: tty ? 24 : undefined,
      write: function (chunk, enc, cb) {
        if (typeof enc === 'function') {
          cb = enc;
          enc = undefined;
        }
        var ok = stdWrite(fd, chunk, enc);
        if (typeof cb === 'function') queueMicrotask(cb);
        return ok;
      },
      end: function (chunk, enc, cb) {
        if (typeof chunk === 'function') {
          cb = chunk;
          chunk = undefined;
        }
        if (chunk !== undefined && chunk !== null) this.write(chunk, enc);
        if (typeof cb === 'function') queueMicrotask(cb);
        return this;
      },
      cork: function () {},
      uncork: function () {},
      destroy: function () {
        this.destroyed = true;
        return this;
      },
      on: function () {
        return this;
      },
      once: function () {
        return this;
      },
      off: function () {
        return this;
      },
      addListener: function () {
        return this;
      },
      removeListener: function () {
        return this;
      },
      removeAllListeners: function () {
        return this;
      },
      emit: function () {
        return false;
      },
      listenerCount: function () {
        return 0;
      },
      getColorDepth: function () {
        return 1;
      },
      hasColors: function () {
        return false;
      },
    };
    return s;
  }

  var stdout = stdStream(1, N.ttyFd ? N.ttyFd(1) : false);
  var stderr = stdStream(2, N.ttyFd ? N.ttyFd(2) : false);
  G.__aetoxStd = { out: stdout, err: stderr, outWrite: stdout.write, errWrite: stderr.write };

  // ------------------------------------------------------------------ stdin
  //
  // Node's stdin is a `Readable` connected to fd 0, and it is *paused* until a
  // program asks for it (`process.html` #processstdin: "the stdin stream is
  // paused by default, so one must call process.stdin.resume() to read from
  // it"). Both halves of that matter: a program that never touches stdin must
  // not have the loop held open by it, and a program that resumes it is waiting
  // for input, which is the best reason there is to stay alive.
  //
  // One reader thread in the host pushes what it reads onto the job's io queue
  // (`host.rs` IoState, delivered by `__aetoxIoEvent`); `__aetoxStdinEvent`
  // below is the one id of that queue that is not a file operation.
  var stdinStream = null;
  var stdinId = 0;
  // fd 0 is one stream: once it has ended, a second reader has nothing to read
  // and must not be given a thread that would never come back.
  var stdinEnded = false;

  function stdinEvent(id, kind, data) {
    if (!stdinStream || id !== stdinId) return false;
    if (kind === 'data') {
      var u8 = G.__aetoxToBytes ? G.__aetoxToBytes(data, 'latin1') : data;
      stdinStream.push(G.__aetoxSetBuf ? G.__aetoxSetBuf(u8) : u8);
    } else if (kind === 'end') {
      stdinId = 0;
      stdinEnded = true;
      if (N.stdinRef) N.stdinRef(false);
      stdinStream.push(null);
    }
    return true;
  }
  // Wrapped where its caller is (fs.js): it is one more kind of io event.
  G.__aetoxStdinEvent = stdinEvent;

  function stdinStart() {
    if (stdinId || !stdinStream) return;
    if (stdinEnded) {
      stdinStream.push(null);
      return;
    }
    var id = N.stdinStart ? N.stdinStart() : 0;
    if (!id) {
      // No fd 0 of this job's own (a `--host` job's stdin is the protocol
      // channel): the stream ends at once, which is what it did before it was
      // a stream at all.
      stdinStream.push(null);
      return;
    }
    stdinId = id;
  }

  function stdinKeep(on) {
    if (on && stdinEnded) return;
    if (N.stdinRef) N.stdinRef(on);
  }

  function makeStdin() {
    var Readable =
      G.__aetoxBuiltins && G.__aetoxBuiltins.stream
        ? G.__aetoxBuiltins.stream.Readable
        : null;
    if (!Readable) {
      // The stream module is built lazily and nothing builds it before the
      // program runs; a fallback keeps a broken module graph from turning
      // `process.stdin` into a TypeError instead of an empty stream.
      return { isTTY: undefined, fd: 0, on: function () {}, resume: function () {}, pause: function () {} };
    }
    var s = new Readable({
      read: function () {
        stdinStart();
      },
    });
    s.fd = 0;
    s.isTTY = N.ttyFd ? (N.ttyFd(0) ? true : undefined) : undefined;
    var baseOn = Readable.prototype.on;
    s.on = function (name, fn) {
      var r = baseOn.call(this, name, fn);
      if (name === 'data' || name === 'readable') {
        stdinStart();
        stdinKeep(true);
      }
      return r;
    };
    s.once = function (name, fn) {
      var self = this;
      var wrapped = function () {
        self.removeListener(name, wrapped);
        return fn.apply(self, arguments);
      };
      return this.on(name, wrapped);
    };
    s.resume = function () {
      var r = Readable.prototype.resume.call(this);
      stdinStart();
      stdinKeep(true);
      return r;
    };
    s.pause = function () {
      stdinKeep(false);
      return Readable.prototype.pause.call(this);
    };
    s.unref = function () {
      stdinKeep(false);
      return this;
    };
    s.ref = function () {
      if (this._readableState && this._readableState.flowing) stdinKeep(true);
      return this;
    };
    s.destroy = function (err) {
      stdinKeep(false);
      return Readable.prototype.destroy.call(this, err);
    };
    return s;
  }

  // ------------------------------------------------------------- next tick
  // Node's tick queue: it runs when what the host called into has returned, before the
  // promises of that turn go on (`__aetoxTicked`), and again whenever those have all
  // settled (`module.rs` `pump`). A tick queued by a tick runs in the same drain.
  //
  // What a throw inside a tick does is the part that was wrong. Node's tick
  // queue belongs to the loop, so a throw there is an uncaught exception —
  // printed, and status 1 with no handler — not a rejected promise nobody holds.
  // `tickFailed` keeps it and the host throws it at the top of the next turn
  // (`rust/src/module.rs` `tick_error`), which reports it exactly as it reports
  // a throwing timer callback: same `caught`, same `job.error`, same exit
  // status. Before this the throw was silent: no line, no event, exit 0.
  // The async context: one frozen map from a store's owner to its value, kept by
  // V8 across every `await` and `then` (`__aetox.contextGet`), and by what waits
  // here for a turn of its own. Nobody pays for it before the first store.
  var contextOn = false;
  function contextNow() {
    return contextOn ? N.contextGet() : undefined;
  }
  function contextCall(ctx, fn, self, args) {
    if (!contextOn) return fn.apply(self, args);
    var was = N.contextGet();
    N.contextSet(ctx);
    try {
      return fn.apply(self, args);
    } finally {
      N.contextSet(was);
    }
  }
  G.__aetoxContext = {
    on: function () {
      contextOn = true;
    },
    now: contextNow,
    call: contextCall,
  };

  // `process.on('uncaughtException')`: the program's own say on an error nobody took.
  function heardUncaught() {
    return !!G.__aetoxUncaught && G.__aetoxUncaught();
  }
  function uncaught(e, origin) {
    return heardUncaught() && G.__aetoxUncaught(e, origin, true);
  }

  var tickQueue = [];
  var tickHead = 0;
  var tickErrors = [];

  function tickDrain() {
    var ran = tickHead < tickQueue.length;
    while (tickHead < tickQueue.length) {
      var t = tickQueue[tickHead];
      tickQueue[tickHead] = undefined;
      tickHead++;
      try {
        contextCall(t.ctx, t.fn, undefined, t.args);
      } catch (e) {
        if (uncaught(e, 'uncaughtException')) continue;
        // Node ends the process on the first one: the rest of this turn's ticks
        // are not run, and the error is the job's to report.
        tickQueue.length = 0;
        tickHead = 0;
        tickFailed(e);
        return ran;
      }
    }
    tickQueue.length = 0;
    tickHead = 0;
    return ran;
  }
  // What the host calls into runs its ticks before it returns, which is before the
  // promises it settled go on: node's order.
  G.__aetoxTicked = function (fn) {
    return function () {
      tickDrain();
      try {
        // A throw goes on to the host as it is, unless the program listens for it.
        if (!heardUncaught()) return fn.apply(this, arguments);
        try {
          return fn.apply(this, arguments);
        } catch (e) {
          if (!uncaught(e, 'uncaughtException')) throw e;
        }
      } finally {
        if (!tickErrors.length) tickDrain();
      }
    };
  };

  G.__aetoxTickError = function () {
    var ran = !tickErrors.length && tickDrain();
    if (!tickErrors.length) return ran;
    var e = tickErrors[0];
    tickErrors.length = 0;
    throw e;
  };

  function tickFailed(e) {
    // One job has one uncaught exception, as in Node: the first one wins and the
    // rest are moot, because the job is about to end.
    if (!tickErrors.length) tickErrors.push(e);
  }

  // Node's own refusal, word for word: the class of the value says what the
  // caller passed when the value itself would not print.
  function nextTickArgErr(fn) {
    var got;
    if (fn === null) got = 'null';
    else if (fn === undefined) got = 'undefined';
    else if (typeof fn === 'object')
      got = 'an instance of ' + (fn.constructor && fn.constructor.name ? fn.constructor.name : 'Object');
    else got = 'type ' + typeof fn + ' (' + String(fn) + ')';
    return argTypeErr('The "callback" argument must be of type function. Received ' + got);
  }

  // What `require` gives for an ES module, as node decides it: the export named
  // `module.exports` alone, or the namespace; and one with a default export says
  // `__esModule`, or a compiled `require(x).default` would take the namespace for
  // the default.
  var faces = new WeakMap();
  G.__aetoxRequired = function (ns) {
    if ('module.exports' in ns) return ns['module.exports'];
    if (!('default' in ns) || '__esModule' in ns) return ns;
    var face = faces.get(ns);
    if (!face) {
      face = Object.create(null);
      Object.keys(ns).forEach(function (k) {
        Object.defineProperty(face, k, {
          enumerable: true,
          get: function () {
            return ns[k];
          },
        });
      });
      Object.defineProperty(face, '__esModule', { value: true, enumerable: true });
      Object.defineProperty(face, Symbol.toStringTag, { value: 'Module' });
      faces.set(ns, face);
    }
    return face;
  };

  // Created on first access, as Node creates it, and not before: a program that
  // reads nothing from it pays for nothing.

  var processObj = {
    get argv() {
      return jobArgv();
    },
    get argv0() {
      return jobArgv()[0];
    },
    get env() {
      return G.__aetoxEnv || jobEnv();
    },
    // A test puts a whole new object there, and later the old one back.
    set env(v) {
      Object.defineProperty(G, '__aetoxEnv', { value: v, writable: true, configurable: true });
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
    // Node's diagnostic report. The header is the machine's own facts, read by
    // the host (`rust/src/osinfo.rs` `reportHeader`): rollup picks which native
    // binding to load from `header.glibcVersionRuntime`, so a stub that answered
    // nothing made it load the musl build on a glibc machine — a binary that
    // cannot run there. The heap figures are the isolate's own, the same ones
    // `v8.getHeapStatistics()` reads, and every field Node's report carries is
    // here with the value this process really has.
    report: {
      directory: '',
      compact: false,
      getReport: function () {
        var header = JSON.parse(N.reportHeader());
        var h = N.heap();
        return {
          header: header,
          javascriptHeap: {
            totalMemory: h.total,
            executableMemory: 0,
            totalCommittedMemory: h.total,
            availableMemory: Math.max(0, h.limit - h.used),
            totalGlobalHandlesMemory: 0,
            usedGlobalHandlesMemory: 0,
            usedMemory: h.used,
            memoryLimit: h.limit,
            mallocedMemory: 0,
            externalMemory: 0,
            peakMallocedMemory: 0,
            nativeContextCount: 1,
            detachedContextCount: 0,
            doesZapGarbage: 0,
          },
          javascriptStack: {},
          pid: header.processId,
        };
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
    nextTick: function (fn) {
      if (typeof fn !== 'function') throw nextTickArgErr(fn);
      tickQueue.push({ fn: fn, args: Array.prototype.slice.call(arguments, 1), ctx: contextNow() });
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
    memoryUsage: Object.assign(function () {
      var h = N.heap();
      return {
        // The job's real resident set, from the OS, the way Node reports it: a
        // body held as a typed array is memory the process has, whatever the
        // JavaScript heap statistics say about it.
        rss: N.rss ? N.rss() : h.used + 20 * 1024 * 1024,
        heapTotal: h.total,
        heapUsed: h.used,
        external: 0,
        arrayBuffers: 0,
      };
    }, {
      rss: function () {
        return processObj.memoryUsage().rss;
      },
    }),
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
  // Electron's, undefined under node: packages ask for it to know which they run in.
  Object.defineProperty(processObj, 'type', { value: undefined, writable: true, configurable: true });
  Object.defineProperty(processObj, 'exitCode', {
    get: function () {
      return exitCode;
    },
    set: function (v) {
      exitCode = Number(v) | 0;
      // The status a program that ends on its own exits with. Raw mode reads
      // it at job end (`main.rs` `run_one`): `process.exitCode = 3` is status
      // 3 without an exception, which is Node's answer.
      if (N.setExitCode) N.setExitCode(exitCode);
    },
  });

  // `process.stdin` is a getter: the stream is made the first time anyone
  // looks at it, and the reader thread behind it starts only when it is read.
  Object.defineProperty(processObj, 'stdin', {
    configurable: true,
    enumerable: true,
    get: function () {
      if (!stdinStream) stdinStream = makeStdin();
      return stdinStream;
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

  // -------------------------------------------------------------- navigator
  // Node's global `navigator`, which every runtime this one answers as (21+)
  // has. The shape is lib/internal/navigator.js:81-158: a `Navigator` class
  // whose five getters are enumerable on the prototype — which is what makes
  // them show up in `for…in` and in `console.log(navigator)`, and why a spread
  // (`{ ...navigator, mediaDevices }`, own enumerable only) copies none of
  // them, exactly as it copies none of Node's — and one instance, built at
  // load. `locks` is deliberately absent: it arrives
  // in v24.5.0 (doc/api/globals.md:810-814) and this runtime answers as
  // 22.22.1 (native.rs:294), where the surface is the five below and no more.
  //
  // The global is an accessor with no setter, enumerable and CONFIGURABLE, as
  // Node installs it (pre_execution.js:453-462 through
  // defineReplaceableLazyAttribute, internal/util.js:700-741, `writable`
  // false). Configurable is the load-bearing flag: it is what lets a DOM
  // environment put the window's own `navigator` in its place
  // (internal/tests/dom.mjs:50-64) and what lets `vi.stubGlobal` replace it,
  // which is why the stub is installed and restored by descriptor
  // (rust/src/js/vitest.js `stubGlobal`). Node has no setter either, so a plain
  // `globalThis.navigator = x` throws in a strict module — same answer here.
  //
  // Every value is this machine's, read the way Node reads it: the version and
  // the platform from `process`, the locale from ICU, the processors and the
  // arch from the host's os table (the one `node:os` reads, node/os.js
  // `osInfo`). A constant would pass on one machine and lie on the next.
  var navInfo = null;
  function navFacts() {
    if (navInfo === null) {
      try {
        navInfo = JSON.parse(N.osInfo());
      } catch (e) {
        navInfo = null;
      }
      if (!navInfo || typeof navInfo !== 'object') navInfo = {};
    }
    return navInfo;
  }

  // lib/internal/navigator.js:41-79 — the browser's own spelling of each
  // (platform, arch) pair, 'Win32' on a 64-bit Windows and 'MacIntel' on Apple
  // Silicon included, because that is what a user-agent-sniffing page expects.
  function navigatorPlatform(arch, platform) {
    if (platform === 'darwin') return 'MacIntel';
    if (platform === 'win32') return 'Win32';
    if (platform === 'linux') {
      if (arch === 'ia32') return 'Linux i686';
      if (arch === 'x64') return 'Linux x86_64';
      return 'Linux ' + arch;
    }
    if (platform === 'freebsd') {
      if (arch === 'ia32') return 'FreeBSD i386';
      if (arch === 'x64') return 'FreeBSD amd64';
      return 'FreeBSD ' + arch;
    }
    if (platform === 'openbsd') {
      if (arch === 'ia32') return 'OpenBSD i386';
      if (arch === 'x64') return 'OpenBSD amd64';
      return 'OpenBSD ' + arch;
    }
    if (platform === 'sunos') {
      if (arch === 'ia32') return 'SunOS i86pc';
      return 'SunOS ' + arch;
    }
    if (platform === 'aix') return 'AIX';
    return platform.charAt(0).toUpperCase() + platform.slice(1) + ' ' + arch;
  }

  // navigator.js:116-124 reads the ICU default locale on every call, because it
  // can change while the process runs; `Intl` is the same ICU default the
  // binding reports, and 'en-US' is Node's own fallback on a build without it.
  function navigatorLanguage() {
    try {
      if (typeof Intl !== 'undefined' && Intl.DateTimeFormat) {
        var locale = new Intl.DateTimeFormat().resolvedOptions().locale;
        if (locale) return locale;
      }
    } catch (e) {
      /* a realm without Intl answers the fallback below */
    }
    return 'en-US';
  }

  var navHC, navLangs, navUA, navPlat;
  // navigator.js:24, 90-95: one private token is the only way in, so the class
  // is not a way to make a second one. Read from `arguments`, not a parameter,
  // because Node's `Navigator.length` is 0.
  var NAV_INIT = {};
  function Navigator() {
    if (arguments[0] === NAV_INIT) return;
    var err = new TypeError('Illegal constructor');
    err.code = 'ERR_ILLEGAL_CONSTRUCTOR';
    throw err;
  }
  Object.defineProperties(Navigator.prototype, {
    hardwareConcurrency: {
      enumerable: true,
      configurable: true,
      get: function () {
        if (navHC === undefined) {
          var n = Number(navFacts().cpus);
          navHC = n > 0 ? n : 1;
        }
        return navHC;
      },
    },
    language: {
      enumerable: true,
      configurable: true,
      get: function () {
        return navigatorLanguage();
      },
    },
    languages: {
      enumerable: true,
      configurable: true,
      get: function () {
        // Frozen, and one array: navigator.js:129-132.
        if (navLangs === undefined) navLangs = Object.freeze([navigatorLanguage()]);
        return navLangs;
      },
    },
    userAgent: {
      enumerable: true,
      configurable: true,
      get: function () {
        // navigator.js:137-140: 'Node.js/' and the major version, nothing else.
        if (navUA === undefined) {
          var v = String((versions && versions.node) || '');
          navUA = 'Node.js/' + (v ? v.split('.')[0] : '0');
        }
        return navUA;
      },
    },
    platform: {
      enumerable: true,
      configurable: true,
      get: function () {
        if (navPlat === undefined) navPlat = navigatorPlatform(navFacts().arch || 'x64', jobPlatform());
        return navPlat;
      },
    },
  });
  var navInstance = new Navigator(NAV_INIT);
  // The class is a global too, as Node exposes it (pre_execution.js:460,
  // `exposeLazyInterfaces`): non-enumerable, writable, configurable.
  Object.defineProperty(G, 'Navigator', {
    value: Navigator,
    writable: true,
    enumerable: false,
    configurable: true,
  });
  Object.defineProperty(G, 'navigator', {
    enumerable: true,
    configurable: true,
    get: function () {
      return navInstance;
    },
  });

  // --------------------------------------------------------------- timers
  var timers = new Map();
  var handles = new Map();
  var nextId = 1;

  // `_idleTimeout` and `_idleStart` are Node's own names for a timer's delay and
  // the moment it was last armed. A caller reads them, `timers.enroll` and
  // friends write `_idleTimeout` (`js/node/surface-gap-2.js`), and `refresh`
  // reschedules from the value they hold — so they are the timer's state here,
  // not a copy of it. An `Immediate` has neither in Node.
  function mkHandle(id, delay, immediate) {
    var refed = true;
    var h = {
      __aetoxTimer: id,
      ref: function () {
        refed = true;
        N.timerRef(id, true);
        return h;
      },
      unref: function () {
        refed = false;
        N.timerRef(id, false);
        return h;
      },
      hasRef: function () {
        return refed;
      },
      // Node's `refresh()`: a timer still in the loop is rescheduled for now
      // plus its delay, and one already cleared stays cleared (Node's
      // `_destroyed` guard). The old native timer is cleared before the new one
      // is armed, so the deadline it had cannot also fire.
      refresh: function () {
        var t = timers.get(id);
        if (!t || h._destroyed) return h;
        var ms = typeof h._idleTimeout === 'number' ? h._idleTimeout : t.delay;
        if (ms < 0) ms = t.delay;
        h._idleStart = N.perf();
        t.delay = ms;
        N.timerClear(id);
        N.timerAdd(id, ms, !!t.repeat);
        if (!refed) N.timerRef(id, false);
        return h;
      },
      [Symbol.toPrimitive]: function () {
        return id;
      },
    };
    if (!immediate) {
      h._idleTimeout = delay;
      h._idleStart = N.perf();
    }
    return h;
  }
  // `fake` puts the timer on a test's own clock (`vi.useFakeTimers`): the host
  // counts it from the fake instant instead of the real one, and the event
  // loop never runs it — only a tick does. It is the same registry either way,
  // so `clearTimeout`, `refresh()` and the handle a caller holds are unchanged.
  function addTimer(fn, ms, args, repeat, immediate, fake, frame) {
    var id = nextId++;
    var delay = Math.max(0, Number(ms) || 0);
    N.timerAdd(id, delay, !!repeat, !!fake);
    timers.set(id, { fn: fn, args: args, repeat: repeat, delay: delay, frame: !!frame, ctx: contextNow() });
    var h = mkHandle(id, delay, immediate);
    handles.set(id, h);
    return h;
  }
  function clearTimer(h) {
    var id = typeof h === 'object' && h ? h.__aetoxTimer : h;
    if (id === undefined || id === null) return;
    if (timers.has(id)) {
      timers.delete(id);
      // Node marks the handle when it leaves the loop, which is what stops a
      // later `refresh()` from arming it again. A caller that passed a bare id
      // instead of the handle has none to mark.
      if (typeof h === 'object' && h) h._destroyed = true;
      handles.delete(id);
      N.timerClear(id);
    }
  }

  G.setTimeout = function (fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), false, false, false);
  };
  G.setInterval = function (fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), true, false, false);
  };
  G.setImmediate = function (fn) {
    return addTimer(fn, 0, Array.prototype.slice.call(arguments, 1), false, true, false);
  };

  // The three above, armed on a test's fake clock instead. `vi.useFakeTimers`
  // swaps the globals for these, keeping the real ones exactly as they were —
  // which is what lets a guard armed before the swap (`withTimeout`'s, or a
  // reference a file saved) keep running on real seconds.
  G.__aetoxTimerAdd = function (kind, fn, ms, args) {
    return addTimer(
      fn,
      ms,
      args,
      kind === 'interval',
      kind === 'immediate',
      true,
      kind === 'frame',
    );
  };
  G.clearTimeout = clearTimer;
  G.clearInterval = clearTimer;
  G.clearImmediate = clearTimer;
  G.queueMicrotask =
    G.queueMicrotask ||
    function (fn) {
      Promise.resolve().then(fn);
    };

  G.__aetoxTimerFire = G.__aetoxTicked(function (id) {
    var t = timers.get(id);
    if (!t) return;
    if (!t.repeat) {
      timers.delete(id);
      handles.delete(id);
    }
    // A frame callback is handed the frame's own timestamp — `performance.now`
    // of the instant it was called at — rather than the args it was armed with.
    contextCall(t.ctx, t.fn, undefined, t.frame ? [N.perf()] : t.args);
  });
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

  // Filled on `new Stats()`, not on an object literal with
  // `Object.setPrototypeOf` after it: changing the prototype of a finished
  // object moves it to dictionary mode, and the measured cost of that was 9.5 µs
  // per `statSync` (57 ms over 5992 calls). The four `Date` fields stay own
  // properties because `etag` and others test `stat.mtime instanceof Date`.
  function mkStat(o) {
    var s = new Stats();
    s.size = o.size;
    s.mode = o.mode;
    s.mtimeMs = o.mtime;
    s.atimeMs = o.mtime;
    s.ctimeMs = o.mtime;
    s.birthtimeMs = o.mtime;
    s.mtime = new Date(o.mtime);
    s.atime = s.mtime;
    s.ctime = s.mtime;
    s.birthtime = s.mtime;
    s.__t = o.type;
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

  // How a file is opened, as the host reads it: one of Node's names, or the
  // number the `O_*` bits of `fs.constants` make. A flag that is neither is
  // refused here, with Node's own error, before anything is opened.
  var OPEN_FLAGS = [
    'r', 'rs', 'sr', 'r+', 'rs+', 'sr+', 'w', 'wx', 'xw', 'w+', 'wx+', 'xw+',
    'a', 'ax', 'xa', 'as', 'sa', 'a+', 'ax+', 'xa+', 'as+', 'sa+',
  ];
  function openFlag(flag) {
    if (flag === undefined || flag === null) return 'r';
    if (typeof flag === 'number' || OPEN_FLAGS.indexOf(flag) !== -1) return String(flag);
    throw argValueErr(
      "The argument 'flags' is invalid. Received " + (typeof flag === 'string' ? "'" + flag + "'" : String(flag))
    );
  }
  G.__aetoxOpenFlag = openFlag;
  // `writeFileSync` and `appendFileSync` are one call with another default. The
  // flag goes to the host with the bytes: `wx` is what a lock file and a "do not
  // overwrite" are made of, and dropping it writes over somebody's file.
  function writeWhole(p, data, opts, flag) {
    var enc = opts;
    if (opts && typeof opts !== 'string') {
      enc = opts.encoding;
      flag = opts.flag || flag;
    }
    flag = openFlag(flag);
    N.writeFile(toPath(p), latin1(globalThis.__aetoxToBytes(data, enc)), flag);
  }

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
      writeWhole(p, data, enc, 'w');
    },
    appendFileSync: function (p, data, enc) {
      writeWhole(p, data, enc, 'a');
    },
    existsSync: function (p) {
      return N.exists(toPath(p));
    },
    readdirSync: function (p, opts) {
      var dir = toPath(p);
      if (opts && (opts.withFileTypes === true)) {
        // A Dirent has to answer what a caller walks a tree with. readdirp
        // (chokidar's walker, and so Vite's) branches on `isDirectory()` and
        // recurses only where it is true: a Dirent that answers "file" for
        // everything is a corpus that watches one level of `src/` and reports
        // every edit below it as no change at all.
        //
        // The type comes from the enumeration itself (`readdirTypes`), so a
        // directory of N entries is one syscall and not one stat per entry.
        var flat = JSON.parse(N.readdirTypes(dir));
        var out = [];
        for (var i = 0; i < flat.length; i += 2) {
          var d = Object.create(DirentProto);
          d.name = flat[i];
          d.parentPath = dir;
          d.path = dir;
          d.__t = flat[i + 1];
          out.push(d);
        }
        return out;
      }
      return JSON.parse(N.readdir(dir));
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
    constants: { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1, O_RDONLY: 0, O_WRONLY: 1, O_RDWR: 2 },
  };
  // The bits a numeric flag is made of are the system's own (`oflag` in
  // native.rs reads them back). A name missing here is `undefined`, and
  // `O_CREAT | O_EXCL | O_WRONLY` of three missing names is 0: a plain write.
  Object.assign(
    fs.constants,
    N.platform() === 'win32'
      ? { O_CREAT: 256, O_EXCL: 1024, O_TRUNC: 512, O_APPEND: 8 }
      : N.platform() === 'darwin'
        ? { O_CREAT: 512, O_EXCL: 2048, O_TRUNC: 1024, O_APPEND: 8 }
        : { O_CREAT: 64, O_EXCL: 128, O_TRUNC: 512, O_APPEND: 1024 }
  );
  fs.Stats = Stats;
  fs.Dirent = Dirent;
  // The bytes as the one-byte-per-char string the bridge carries, in 8 K steps.
  // One `+=` per byte looks harmless and is not: V8 keeps the result as a rope
  // of cons cells, so a 5 MB `fs.writeFileSync` built 5 M of them — 90 MB of
  // heap against the 64 MB default, which is how a plain 5 MB write came to be
  // killed for being out of memory. Slicing keeps every temporary flat, and the
  // string it builds is the same bytes.
  function latin1(u8) {
    var s = '';
    if (typeof u8.subarray !== 'function') {
      for (var i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]);
      return s;
    }
    for (var i = 0; i < u8.length; i += 8192) {
      s += String.fromCharCode.apply(null, u8.subarray(i, i + 8192));
    }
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
  // The parser is the host's (`weburl.rs`); an address here is the list of its
  // parts, and a part that is set comes back as a new list.
  var PARTS = ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  var addressOf = new WeakMap();
  function badUrl(input, base) {
    var e = new TypeError('Invalid URL');
    e.code = 'ERR_INVALID_URL';
    e.input = input;
    if (base !== undefined) e.base = base;
    return e;
  }
  function takeParts(u, said) {
    var a = said.split('\u0000');
    var was = addressOf.get(u);
    addressOf.set(u, a);
    // `searchParams` is one object for the life of its address.
    if (was && was.params) {
      a.params = was.params;
      if (was[8] !== a[8]) a.params._p = readPairs(a[8]);
    }
  }
  class URLShim {
    constructor(input, base) {
      if (arguments.length === 0) throw new TypeError('The "url" argument must be specified');
      input = String(input);
      if (base !== undefined) base = String(base);
      var said = N.urlParse(input, base);
      if (said === undefined) throw badUrl(input, base);
      takeParts(this, said);
    }
    get href() {
      return addressOf.get(this)[0];
    }
    set href(v) {
      var said = N.urlParse(String(v), undefined);
      if (said === undefined) throw badUrl(String(v));
      takeParts(this, said);
    }
    get origin() {
      return addressOf.get(this)[10];
    }
    get searchParams() {
      var self = this;
      var a = addressOf.get(this);
      if (!a.params) {
        a.params = new URLSearchParamsShim(a[8]);
        a.params.onChange = function () {
          var now = addressOf.get(self);
          var params = now.params;
          now.params = null;
          takeParts(self, N.urlSet(now[0], 'search', params.toString()));
          addressOf.get(self).params = params;
        };
      }
      return a.params;
    }
    toString() {
      return this.href;
    }
    toJSON() {
      return this.href;
    }
    static canParse(input, base) {
      return N.urlParse(String(input), base === undefined ? undefined : String(base)) !== undefined;
    }
    static parse(input, base) {
      return URLShim.canParse(input, base) ? new URLShim(input, base) : null;
    }
  }
  PARTS.forEach(function (name, at) {
    if (name === 'href' || name === 'origin') {
      Object.defineProperty(URLShim.prototype, name, { enumerable: true });
      return;
    }
    Object.defineProperty(URLShim.prototype, name, {
      configurable: true,
      enumerable: true,
      get: function () {
        return addressOf.get(this)[at];
      },
      set: function (v) {
        takeParts(this, N.urlSet(addressOf.get(this)[0], name, String(v)));
      },
    });
  });
  ['searchParams', 'toString', 'toJSON'].forEach(function (name) {
    Object.defineProperty(URLShim.prototype, name, { enumerable: true });
  });
  Object.defineProperty(URLShim.prototype, Symbol.toStringTag, { value: 'URL', configurable: true });
  Object.defineProperty(URLShim, 'name', { value: 'URL' });
  // As node prints one: its parts, which are not properties of its own.
  Object.defineProperty(URLShim.prototype, Symbol.for('nodejs.util.inspect.custom'), {
    value: function (depth, opts, inspect) {
      if (typeof inspect !== 'function') return this.href;
      var o = {};
      ['href', 'origin', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'searchParams', 'hash'].forEach(function (k) {
        o[k] = this[k];
      }, this);
      return 'URL ' + inspect(o, opts);
    },
    configurable: true,
  });
  G.URL = URLShim;

  // application/x-www-form-urlencoded, both ways. What is no valid escape stands
  // for itself, so nothing a server or a person sends makes this throw.
  function formDecode(s) {
    s = s.replace(/\+/g, ' ');
    if (s.indexOf('%') < 0) return s;
    try {
      return decodeURIComponent(s);
    } catch (e) {
      var bytes = [];
      var raw = new TextEncoder().encode(s);
      for (var i = 0; i < raw.length; i++) {
        var hex = raw[i] === 37 ? String.fromCharCode(raw[i + 1] || 0, raw[i + 2] || 0) : '';
        if (/^[0-9a-fA-F]{2}$/.test(hex)) {
          bytes.push(parseInt(hex, 16));
          i += 2;
        } else {
          bytes.push(raw[i]);
        }
      }
      return new TextDecoder().decode(new Uint8Array(bytes));
    }
  }
  function formEncode(s) {
    return encodeURIComponent(s.toWellFormed()).replace(/%20/g, '+').replace(/[!'()~]/g, function (c) {
      return '%' + c.charCodeAt(0).toString(16).toUpperCase();
    });
  }
  function readPairs(s) {
    var out = [];
    s.replace(/^\?/, '').split('&').forEach(function (part) {
      if (!part) return;
      var eq = part.indexOf('=');
      out.push(eq < 0 ? [formDecode(part), ''] : [formDecode(part.slice(0, eq)), formDecode(part.slice(eq + 1))]);
    });
    return out;
  }
  function parseSearch(s) {
    var m = new Map();
    readPairs(s).forEach(function (p) {
      if (!m.has(p[0])) m.set(p[0], p[1]);
    });
    return m;
  }
  function URLSearchParamsShim(init) {
    if (new.target === undefined) throw new TypeError("Class constructor URLSearchParams cannot be invoked without 'new'");
    Object.defineProperty(this, '_p', { value: [], writable: true });
    Object.defineProperty(this, 'onChange', { value: null, writable: true });
    if (init === undefined || init === null) return;
    if (typeof init !== 'object' && typeof init !== 'function') {
      this._p = readPairs(String(init));
    } else if (typeof init[Symbol.iterator] === 'function') {
      for (var pair of init) {
        var kv = pair !== null && typeof pair === 'object' && typeof pair[Symbol.iterator] === 'function' ? Array.from(pair) : [];
        if (kv.length !== 2) {
          var e = new TypeError('Each query pair must be an iterable [name, value] tuple');
          e.code = 'ERR_INVALID_TUPLE';
          throw e;
        }
        this._p.push([String(kv[0]), String(kv[1])]);
      }
    } else {
      for (var key of Reflect.ownKeys(init)) {
        if (typeof key === 'string' && Object.prototype.propertyIsEnumerable.call(init, key)) this._p.push([key, String(init[key])]);
      }
    }
  }
  Object.defineProperty(URLSearchParamsShim, 'name', { value: 'URLSearchParams' });
  var SP = URLSearchParamsShim.prototype;
  Object.defineProperty(SP, '_changed', {
    value: function () {
      if (typeof this.onChange === 'function') this.onChange();
    },
  });
  // Whether a pair is the one a call names; the value counts when it is given.
  function isPair(p, k, v) {
    return p[0] === String(k) && (v === undefined || p[1] === String(v));
  }
  SP.append = function (k, v) {
    this._p.push([String(k), String(v)]);
    this._changed();
  };
  SP.delete = function (k, v) {
    this._p = this._p.filter(function (p) {
      return !isPair(p, k, v);
    });
    this._changed();
  };
  SP.get = function (k) {
    var hit = this._p.find(function (p) {
      return isPair(p, k);
    });
    return hit ? hit[1] : null;
  };
  SP.getAll = function (k) {
    return this._p.filter(function (p) {
      return isPair(p, k);
    }).map(function (p) {
      return p[1];
    });
  };
  SP.has = function (k, v) {
    return this._p.some(function (p) {
      return isPair(p, k, v);
    });
  };
  SP.set = function (k, v) {
    var at = this._p.findIndex(function (p) {
      return isPair(p, k);
    });
    var pair = [String(k), String(v)];
    if (at < 0) {
      this._p.push(pair);
    } else {
      this._p = this._p.filter(function (p, i) {
        return i <= at || !isPair(p, k);
      });
      this._p[at] = pair;
    }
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
    return this._p.map(function (p) {
      return formEncode(p[0]) + '=' + formEncode(p[1]);
    }).join('&');
  };
  Object.defineProperty(SP, 'size', {
    configurable: true,
    enumerable: true,
    get: function () {
      return this._p.length;
    },
  });
  Object.defineProperty(SP, Symbol.iterator, { value: SP.entries, configurable: true, writable: true });
  Object.defineProperty(SP, Symbol.toStringTag, { value: 'URLSearchParams', configurable: true });
  Object.defineProperty(SP, Symbol.for('nodejs.util.inspect.custom'), {
    value: function (depth, opts, inspect) {
      if (typeof inspect !== 'function') return this.toString();
      var list = this._p.map(function (p) {
        return inspect(p[0], opts) + ' => ' + inspect(p[1], opts);
      });
      return 'URLSearchParams ' + (list.length ? '{ ' + list.join(', ') + ' }' : '{}');
    },
    configurable: true,
  });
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

  var DOM_CODES = {
    IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7,
    NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10, InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13,
    NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20,
    URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25,
  };
  function AetoxDOMException(message, name) {
    this.message = message === undefined ? '' : String(message);
    var cause = name !== null && typeof name === 'object' ? name : null;
    this.name = name === undefined ? 'Error' : cause ? String(cause.name || 'Error') : String(name);
    if (cause && 'cause' in cause) this.cause = cause.cause;
    Object.defineProperty(this, 'code', { value: DOM_CODES[this.name] || 0, configurable: true });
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
    // Node's timer here keeps nothing alive: a program is over when its work
    // is, not when the time it allowed for it would have been.
    var h = setTimeout(function () {
      fireAbort(s, new AetoxDOMException('The operation was aborted due to timeout', 'TimeoutError'));
    }, ms);
    if (h && typeof h.unref === 'function') h.unref();
    return s;
  };

  // Aborted as soon as one of them is, with that one's reason.
  AetoxAbortSignal.any = function (signals) {
    var s = new AetoxAbortSignal();
    var list = Array.from(signals);
    for (var i = 0; i < list.length; i++) {
      if (!(list[i] instanceof AetoxAbortSignal)) {
        throw new TypeError('The "signals[' + i + ']" argument must be an instance of AbortSignal');
      }
    }
    var first = list.find(function (x) {
      return x.aborted;
    });
    if (first) {
      fireAbort(s, first.reason);
      return s;
    }
    var gone = function () {
      list.forEach(function (x) {
        x.removeEventListener('abort', hear);
      });
    };
    function hear() {
      var by = list.find(function (x) {
        return x.aborted;
      });
      gone();
      if (!s.aborted) fireAbort(s, by && by.reason);
    }
    list.forEach(function (x) {
      x.addEventListener('abort', hear);
    });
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
      return N.urlDomain(String(d), false);
    },
    domainToUnicode: function (d) {
      return N.urlDomain(String(d), true);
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
      if (s.indexOf('file://') !== 0) {
        var bad = new TypeError('The URL must be of scheme file');
        bad.code = 'ERR_INVALID_URL_SCHEME';
        throw bad;
      }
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
      var win = jobPlatform() === 'win32';
      p = String(p);
      var full = path.resolve(p);
      // The slash at the end says that it is a folder, and resolving drops it.
      if (/[\\/]$/.test(win ? p : p.replace(/\\$/, '')) && !/[\\/]$/.test(full)) full += win ? '\\' : '/';
      var s = full.replace(/%/g, '%25').replace(/\n/g, '%0A').replace(/\r/g, '%0D').replace(/\t/g, '%09');
      s = win ? s.replace(/\\/g, '/') : s.replace(/\\/g, '%5C');
      s = s.replace(/\?/g, '%3F').replace(/#/g, '%23');
      if (s.slice(0, 2) === '//') return new URLShim('file:' + s);
      return new URLShim('file://' + (s.charAt(0) === '/' ? '' : '/') + s);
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
          : o.info.namedCurve ? { namedCurve: o.info.namedCurve } : {};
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
    if (key !== null && typeof key === 'object' && key.__aetoxKey !== true && key.key !== undefined) return key.key;
    return key;
  }
  // RSA-PSS is asked for by the padding: `{ key, padding: RSA_PKCS1_PSS_PADDING, saltLength }`.
  var DIGEST_SIZE = { sha256: 32, sha384: 48, sha512: 64 };
  function signAlg(alg, key) {
    if (!key || key.padding !== 6) return alg;
    var salt = key.saltLength === undefined || key.saltLength < 0 ? DIGEST_SIZE[alg] : key.saltLength;
    return 'pss:' + alg + ':' + salt;
  }
  Signer.prototype.sign = function (key, enc) {
    var data = concatU8(this._chunks);
    var buf = bufOf(N.signKey(signAlg(this._alg, key), pemOf(signKeyArg(key)), latin1(data)));
    return enc && enc !== 'buffer' ? buf.toString(enc) : buf;
  };
  Signer.prototype.verify = function (key, sig, enc) {
    var data = concatU8(this._chunks);
    var s = typeof sig === 'string' ? toU8(sig, enc) : toU8(sig);
    return !!N.verifyKey(signAlg(this._alg, key), pemOf(signKeyArg(key)), latin1(data), latin1(s));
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
    if (t !== 'rsa' && t !== 'ec' && t !== 'ed25519') {
      throw argValueErr("The argument 'type' must be a supported key type. Received '" + type + "'");
    }
    var param;
    if (t === 'rsa') {
      param = String(o.modulusLength || 2048);
    } else if (t === 'ed25519') {
      param = '';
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

  function subtleAlg(name, alg, key) {
    var digest = digestOf(alg, key);
    return name === 'RSA-PSS' ? 'pss:' + digest + ':' + (alg.saltLength || 0) : digest;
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
        return abOf(N.signKey(subtleAlg(name, alg, key), pemOf(key._key), latin1(u8of(data))));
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
        return !!N.verifyKey(subtleAlg(name, alg, key), pemOf(key._key), latin1(u8of(data)), latin1(u8of(signature)));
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
  // ----------------------------------------------------------------- web
  // The web platform — streams, encoding streams, Blob/File/FormData, Headers,
  // Request/Response, `fetch` and `WebSocket` — is the last part of this file,
  // appended after this IIFE so it can be read as one piece. It replaced the
  // `Response_` shim that used to sit here: a response whose body was one base64
  // string could not be a stream, and every caller below it wanted one.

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
      if (v instanceof globalThis.Buffer) {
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
  function guard(_name, obj) {
    return new Proxy(obj, {
      get: function (t, k) {
        if (typeof k === 'symbol') return t[k];
        if (k in t) return t[k];
        // Every name node has is on the object, one that does nothing yet with an
        // error of its own. So this one is not node's either, and a package that
        // asks for it (`process.__nwjs`) wants to hear that.
        return undefined;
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

// ------------------------------------------------------------- web platform
// The WHATWG surface a package graph reaches for through `fetch`, `undici`,
// `Response`, `Blob` and `WebSocket`. Four families, one part:
//
//   * the streams (`ReadableStream`, `WritableStream`, `TransformStream` and
//     the two encoding streams) — a pull model, so a body nobody reads is a
//     download that does not happen;
//   * the body types (`Blob`, `File`, `FormData`, `Headers`, `Request`,
//     `Response`) — WHATWG shapes, which is what `undici` and `fetch`'s own
//     callers already expect;
//   * `fetch` — the head arrives as one event and the body is pulled one chunk
//     at a time from `native.rs` (`fetchStart`/`fetchChunk`), so a 100 MB body
//     does not have to exist in the heap at once;
//   * `WebSocket` (client) and `WebSocketServer` (the `http.Server` 'upgrade'
//     path), framed by `rust/src/websocket.rs`.
//
// This part replaces the `Response_` shim the fetch section used to hold: a
// response whose body was one base64 string could not be a stream.
(function () {
  'use strict';
  var N = globalThis.__aetox;
  var G = globalThis;
  var toBytes = G.__aetoxToBytes;
  var utf8Decode = G.__aetoxDecodeUtf8;
  var b64 = G.__aetoxB64;
  var setBuf = G.__aetoxSetBuf;

  function isFn(f) {
    return typeof f === 'function';
  }
  function isThenable(p) {
    return p !== null && (typeof p === 'object' || typeof p === 'function') && isFn(p.then);
  }
  /** A promise whose reject is never an unhandled rejection on its own. */
  function deferred() {
    var d = {};
    d.promise = new Promise(function (res, rej) {
      d.resolve = res;
      d.reject = rej;
    });
    d.promise.catch(function () {});
    return d;
  }
  /** Bytes to the one-character-per-byte string the native bridge reads. */
  function latin1(u8) {
    var s = '';
    for (var i = 0; i < u8.length; i += 8192) {
      s += String.fromCharCode.apply(null, u8.subarray(i, Math.min(i + 8192, u8.length)));
    }
    return s;
  }
  function unlatin1(s) {
    var u8 = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) u8[i] = s.charCodeAt(i) & 0xff;
    return u8;
  }
  function concatBytes(list) {
    var total = 0;
    for (var i = 0; i < list.length; i++) total += list[i].length;
    var out = new Uint8Array(total);
    var at = 0;
    for (var k = 0; k < list.length; k++) {
      out.set(list[k], at);
      at += list[k].length;
    }
    return out;
  }
  /** Whatever a body was given as, as bytes. */
  function bytesOf(v) {
    if (v === null || v === undefined) return new Uint8Array(0);
    if (typeof v === 'string') return toBytes(v);
    if (v instanceof ArrayBuffer) return new Uint8Array(v);
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    if (G.Blob && v instanceof G.Blob) return v._bytes;
    if (G.URLSearchParams && v instanceof G.URLSearchParams) return toBytes(String(v));
    return toBytes(String(v));
  }

  // ---- ReadableStream ----------------------------------------------------
  //
  // The queue holds chunks; `_reads` holds the promises waiting for one. A pull
  // is asked for when the queue is below its high-water mark or when something
  // is already waiting, which is the whole of the backpressure: nothing is read
  // ahead of what the consumer asked for.
  function ReadableStream(source, strategy) {
    if (!(this instanceof ReadableStream)) return new ReadableStream(source, strategy);
    source = source || {};
    strategy = strategy || {};
    var self = this;
    this._q = [];
    this._qSize = 0;
    this._reads = [];
    this._closed = false;
    this._errored = null;
    this._locked = false;
    this._pulling = false;
    this._pullAgain = false;
    this._bytes = source.type === 'bytes';
    // What a reader's `closed` settles on, without a poll of its own.
    this._closedD = deferred();
    this._cancelFn = isFn(source.cancel) ? source.cancel : null;
    this._pullFn = isFn(source.pull) ? source.pull : null;
    this._size = isFn(strategy.size) ? strategy.size : countSize;
    this._hwm =
      strategy.highWaterMark === undefined ? (this._bytes ? 0 : 1) : Number(strategy.highWaterMark);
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
        return self.desiredSize;
      },
      get byobRequest() {
        return null;
      },
    };
    if (isFn(source.start)) {
      var r;
      try {
        r = source.start(this._controller);
      } catch (e) {
        this._error(e);
        return;
      }
      if (isThenable(r)) {
        r.then(null, function (e) {
          self._error(e);
        });
      }
    }
    this._maybePull();
  }
  function countSize() {
    return 1;
  }
  function byteSize(chunk) {
    return chunk && chunk.byteLength !== undefined ? chunk.byteLength : 1;
  }
  Object.defineProperty(ReadableStream.prototype, 'locked', {
    get: function () {
      return this._locked;
    },
  });
  Object.defineProperty(ReadableStream.prototype, 'desiredSize', {
    get: function () {
      if (this._errored) return null;
      if (this._closed) return 0;
      return this._hwm - this._qSize;
    },
  });
  ReadableStream.prototype._enqueue = function (chunk) {
    if (this._closed || this._errored) return;
    if (this._bytes) {
      if (chunk instanceof ArrayBuffer) chunk = new Uint8Array(chunk);
      else if (ArrayBuffer.isView(chunk)) chunk = new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
      else throw new TypeError('a byte stream only takes bytes');
      this._size = byteSize;
    }
    if (this._reads.length) {
      this._reads.shift().resolve({ value: chunk, done: false });
    } else {
      this._q.push(chunk);
      this._qSize += this._size(chunk);
    }
    // A pull already in flight cannot be asked again from here; recording that
    // it is wanted is what makes `done()` ask once more when it lands.
    if (this._pulling) this._pullAgain = true;
    else this._maybePull();
  };
  ReadableStream.prototype._maybePull = function () {
    if (!this._pullFn || this._pulling || this._closed || this._errored) return;
    if (!this._reads.length && this.desiredSize <= 0) return;
    var self = this;
    this._pulling = true;
    var done = function () {
      self._pulling = false;
      if (self._pullAgain) {
        self._pullAgain = false;
        self._maybePull();
      }
    };
    var r;
    try {
      r = this._pullFn(this._controller);
    } catch (e) {
      done();
      this._error(e);
      return;
    }
    if (isThenable(r)) {
      r.then(done, function (e) {
        done();
        self._error(e);
      });
    } else {
      done();
    }
  };
  ReadableStream.prototype._close = function () {
    if (this._closed || this._errored) return;
    this._closed = true;
    var reads = this._reads;
    this._reads = [];
    for (var i = 0; i < reads.length; i++) reads[i].resolve({ value: undefined, done: true });
    this._closedD.resolve();
  };
  ReadableStream.prototype._error = function (e) {
    if (this._errored) return;
    this._errored = e || new TypeError('stream error');
    this._closed = true;
    var reads = this._reads;
    this._reads = [];
    for (var i = 0; i < reads.length; i++) reads[i].reject(this._errored);
    this._closedD.reject(this._errored);
  };
  ReadableStream.prototype.getReader = function (opts) {
    if (opts && opts.mode === 'byob') {
      throw new TypeError('AetoxUnsupported: ReadableStream BYOB readers are not implemented');
    }
    if (this._locked) throw new TypeError('ReadableStream is locked to another reader');
    this._locked = true;
    return new ReadableStreamDefaultReader(this);
  };
  ReadableStream.prototype.cancel = function (reason) {
    if (this._locked) return Promise.reject(new TypeError('ReadableStream is locked'));
    this._close();
    this._q = [];
    this._qSize = 0;
    if (!this._cancelFn) return Promise.resolve();
    try {
      var r = this._cancelFn(reason);
      return isThenable(r) ? r : Promise.resolve();
    } catch (e) {
      return Promise.reject(e);
    }
  };
  ReadableStream.prototype.pipeTo = function (dest, opts) {
    opts = opts || {};
    var self = this;
    var reader = this.getReader();
    var writer = dest.getWriter();
    var signal = opts.signal;
    if (signal && signal.aborted) {
      reader.releaseLock();
      writer.releaseLock();
      return Promise.reject(signal.reason || new Error('AbortError'));
    }
    function pump() {
      return reader.read().then(function (r) {
        if (r.done) {
          if (opts.preventClose === true) return undefined;
          return writer.close();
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
        var settled = opts.preventAbort === true ? Promise.resolve() : writer.abort(e);
        var cancelled = opts.preventCancel === true ? Promise.resolve() : reader.cancel(e);
        return Promise.all([settled, cancelled]).then(function () {
          reader.releaseLock();
          writer.releaseLock();
          throw e;
        });
      }
    );
  };
  ReadableStream.prototype.pipeThrough = function (transform, opts) {
    this.pipeTo(transform.writable, opts).then(null, function () {});
    return transform.readable;
  };
  ReadableStream.prototype.tee = function () {
    var reader = this.getReader();
    var a = new Branch();
    var b = new Branch();
    (function pump() {
      reader.read().then(
        function (r) {
          if (r.done) {
            a.close();
            b.close();
            reader.releaseLock();
            return;
          }
          a.push(r.value);
          b.push(r.value);
          pump();
        },
        function (e) {
          a.fail(e);
          b.fail(e);
        }
      );
    })();
    return [new ReadableStream(a.source()), new ReadableStream(b.source())];
  };
  ReadableStream.prototype.values = function () {
    return this[Symbol.asyncIterator]();
  };
  ReadableStream.prototype[Symbol.asyncIterator] = function () {
    var reader = this.getReader();
    var self = this;
    return {
      next: function () {
        return reader.read();
      },
      return: function () {
        reader.releaseLock();
        return reader.cancel().then(function () {
          return { value: undefined, done: true };
        });
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  };
  // One branch of a `tee`: a queue that a stream reads from.
  function Branch() {
    this.q = [];
    // A pull that arrived before its chunk: the controller is kept so the
    // chunk can be handed to it, and the promise settles to end the pull.
    this.reads = [];
    this.closed = false;
    this.errored = null;
  }
  Branch.prototype.push = function (chunk) {
    if (this.reads.length) {
      var w = this.reads.shift();
      w.ctl.enqueue(chunk);
      w.release();
    } else {
      this.q.push(chunk);
    }
  };
  Branch.prototype.close = function () {
    this.closed = true;
    var reads = this.reads;
    this.reads = [];
    for (var i = 0; i < reads.length; i++) {
      reads[i].ctl.close();
      reads[i].release();
    }
  };
  Branch.prototype.fail = function (e) {
    this.errored = e;
    var reads = this.reads;
    this.reads = [];
    for (var i = 0; i < reads.length; i++) {
      reads[i].ctl.error(e);
      reads[i].release();
    }
  };
  Branch.prototype.source = function () {
    var b = this;
    return {
      pull: function (c) {
        if (b.q.length) {
          c.enqueue(b.q.shift());
          return undefined;
        }
        if (b.errored) {
          c.error(b.errored);
          return undefined;
        }
        if (b.closed) {
          c.close();
          return undefined;
        }
        return new Promise(function (release) {
          b.reads.push({ ctl: c, release: release });
        });
      },
    };
  };

  function ReadableStreamDefaultReader(stream) {
    this._stream = stream;
    this._released = false;
  }
  Object.defineProperty(ReadableStreamDefaultReader.prototype, 'closed', {
    get: function () {
      return this._stream._closedD.promise;
    },
  });
  ReadableStreamDefaultReader.prototype.read = function () {
    var s = this._stream;
    if (s._q.length) {
      var chunk = s._q.shift();
      s._qSize -= s._size(chunk);
      s._maybePull();
      return Promise.resolve({ value: chunk, done: false });
    }
    if (s._errored) return Promise.reject(s._errored);
    if (s._closed) return Promise.resolve({ value: undefined, done: true });
    // The waiter goes in before the pull is asked for. A byte stream's
    // high-water mark is 0, so a pull with nobody waiting is a no-op — and the
    // `read()` that registers afterwards would then never see its chunk. With
    // the waiter first, a source that enqueues from inside `pull` resolves it
    // directly and one that waits is already parked.
    var p = new Promise(function (res, rej) {
      s._reads.push({ resolve: res, reject: rej });
    });
    if (s._pulling) s._pullAgain = true;
    else s._maybePull();
    return p;
  };
  ReadableStreamDefaultReader.prototype.cancel = function (reason) {
    this._released = true;
    this._stream._locked = false;
    return this._stream.cancel(reason);
  };
  ReadableStreamDefaultReader.prototype.releaseLock = function () {
    if (this._released) return;
    this._released = true;
    this._stream._locked = false;
  };

  // ---- WritableStream ----------------------------------------------------
  //
  // Writes are queued and run one at a time, in order, each waiting for the
  // sink's promise; `ready` and `desiredSize` are the backpressure a `pipeTo`
  // reads. A sink that never settles one write stops the queue, which is the
  // point of a sink that returns a promise.
  function WritableStream(sink, strategy) {
    if (!(this instanceof WritableStream)) return new WritableStream(sink, strategy);
    sink = sink || {};
    strategy = strategy || {};
    var self = this;
    this._sink = sink;
    this._size = isFn(strategy.size) ? strategy.size : countSize;
    this._hwm = strategy.highWaterMark === undefined ? 1 : Number(strategy.highWaterMark);
    this._q = [];
    this._qSize = 0;
    this._state = 'writable';
    this._errored = null;
    this._locked = false;
    this._busy = false;
    this._closeD = deferred();
    this._readyD = deferred();
    if (this._hwm > 0) this._readyD.resolve();
    this._controller = {
      error: function (e) {
        self._error(e);
      },
      get desiredSize() {
        return self.desiredSize;
      },
    };
    if (isFn(sink.start)) {
      var r;
      try {
        r = sink.start(this._controller);
      } catch (e) {
        this._error(e);
        return;
      }
      if (isThenable(r)) {
        r.then(null, function (e) {
          self._error(e);
        });
      }
    }
  }
  Object.defineProperty(WritableStream.prototype, 'locked', {
    get: function () {
      return this._locked;
    },
  });
  Object.defineProperty(WritableStream.prototype, 'desiredSize', {
    get: function () {
      if (this._errored) return null;
      if (this._state !== 'writable') return 0;
      return this._hwm - this._qSize;
    },
  });
  WritableStream.prototype.getWriter = function () {
    if (this._locked) throw new TypeError('WritableStream is locked to another writer');
    this._locked = true;
    return new WritableStreamDefaultWriter(this);
  };
  WritableStream.prototype._error = function (e) {
    if (this._errored) return;
    this._errored = e || new TypeError('writable stream error');
    this._state = 'errored';
    var q = this._q;
    this._q = [];
    this._qSize = 0;
    for (var i = 0; i < q.length; i++) q[i].reject(this._errored);
    this._closeD.reject(this._errored);
    this._readyD.reject(this._errored);
  };
  WritableStream.prototype._complete = function (op, err) {
    this._busy = false;
    this._qSize -= this._opSize(op);
    if (this._qSize < 0) this._qSize = 0;
    if (err) {
      op.reject(err);
      this._error(err);
      return;
    }
    op.resolve();
    if (op.kind === 'close') {
      this._state = 'closed';
      this._closeD.resolve();
    }
    if (this.desiredSize > 0) this._readyD.resolve();
    this._advance();
  };
  WritableStream.prototype._opSize = function (op) {
    if (op.chunk === undefined || op.chunk === null) return 0;
    try {
      return this._size(op.chunk);
    } catch (e) {
      return 0;
    }
  };
  WritableStream.prototype._advance = function () {
    if (this._busy || this._errored) return;
    if (!this._q.length) {
      if (this.desiredSize > 0) this._readyD.resolve();
      return;
    }
    var self = this;
    var op = this._q[0];
    this._busy = true;
    var settled = function (err) {
      if (!self._busy) return;
      self._q.shift();
      self._complete(op, err);
    };
    try {
      if (op.kind === 'close') {
        var r = isFn(this._sink.close) ? this._sink.close() : undefined;
        if (isThenable(r)) r.then(function () { settled(null); }, settled);
        else settled(null);
      } else {
        var w = isFn(this._sink.write) ? this._sink.write(op.chunk, this._controller) : undefined;
        if (isThenable(w)) w.then(function () { settled(null); }, settled);
        else settled(null);
      }
    } catch (e) {
      settled(e);
    }
  };
  WritableStream.prototype._write = function (chunk) {
    var self = this;
    return new Promise(function (resolve, reject) {
      if (self._errored) {
        reject(self._errored);
        return;
      }
      if (self._state !== 'writable') {
        reject(new TypeError('the stream is not writable'));
        return;
      }
      var op = { kind: 'write', chunk: chunk, resolve: resolve, reject: reject };
      self._q.push(op);
      self._qSize += self._opSize(op);
      if (self.desiredSize <= 0) {
        self._readyD = deferred();
      }
      self._advance();
    });
  };
  WritableStream.prototype._closeStream = function () {
    var self = this;
    return new Promise(function (resolve, reject) {
      if (self._errored) {
        reject(self._errored);
        return;
      }
      if (self._state === 'closed') {
        resolve();
        return;
      }
      if (self._state !== 'writable') {
        reject(new TypeError('the stream is not writable'));
        return;
      }
      var op = { kind: 'close', chunk: undefined, resolve: resolve, reject: reject };
      self._q.push(op);
      self._state = 'closing';
      self._advance();
    });
  };
  WritableStream.prototype._abort = function (reason) {
    var sink = this._sink;
    this._error(reason || new TypeError('aborted'));
    if (!isFn(sink.abort)) return Promise.resolve();
    try {
      var r = sink.abort(reason);
      return isThenable(r) ? r : Promise.resolve();
    } catch (e) {
      return Promise.reject(e);
    }
  };

  function WritableStreamDefaultWriter(stream) {
    this._stream = stream;
  }
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'closed', {
    get: function () {
      return this._stream._closeD.promise;
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'ready', {
    get: function () {
      return this._stream._readyD.promise;
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'desiredSize', {
    get: function () {
      return this._stream.desiredSize;
    },
  });
  WritableStreamDefaultWriter.prototype.write = function (chunk) {
    return this._stream._write(chunk);
  };
  WritableStreamDefaultWriter.prototype.close = function () {
    return this._stream._closeStream();
  };
  WritableStreamDefaultWriter.prototype.abort = function (reason) {
    return this._stream._abort(reason);
  };
  WritableStreamDefaultWriter.prototype.releaseLock = function () {
    this._stream._locked = false;
  };

  // ---- TransformStream ---------------------------------------------------
  //
  // The readable side has a high-water mark of 0: a chunk is only handed over
  // when something is reading, so `write()` waits for the reader and a piped
  // 100 MB body does not become a 100 MB queue.
  function TransformStream(transformer, writableStrategy, readableStrategy) {
    if (!(this instanceof TransformStream)) {
      return new TransformStream(transformer, writableStrategy, readableStrategy);
    }
    transformer = transformer || {};
    var room = [];
    var ctl = null;
    var failed = false;
    var readable = new ReadableStream(
      {
        start: function (c) {
          ctl = c;
        },
        pull: function () {
          if (room.length) room.shift()();
        },
      },
      // One chunk of slack: the writable's own queue is what holds the
      // producer back, and a transform that needed a reader to ask before it
      // could even start would deadlock a pipeline that is set up in the
      // other order.
      withHwm(readableStrategy, 1)
    );
    // The transformer's own controller: it enqueues into the readable side and
    // never into the writable one — a `start(controller)` that called the
    // writable's `enqueue` would be calling a method that is not there.
    var tctl = {
      enqueue: function (chunk) {
        ctl.enqueue(chunk);
      },
      error: function (e) {
        fail(e);
      },
      terminate: function () {
        ctl.close();
      },
      get desiredSize() {
        return ctl.desiredSize;
      },
    };
    function fail(e) {
      failed = true;
      ctl.error(e);
      while (room.length) room.shift()(e);
    }
    var writable = new WritableStream(
      {
        start: function () {
          if (isFn(transformer.start)) return transformer.start(tctl);
          return undefined;
        },
        write: function (chunk) {
          return new Promise(function (resolve, reject) {
            var run = function (err) {
              if (err) {
                reject(err);
                return;
              }
              var r;
              try {
                r = isFn(transformer.transform)
                  ? transformer.transform(chunk, tctl)
                  : (ctl.enqueue(chunk), undefined);
              } catch (e) {
                fail(e);
                reject(e);
                return;
              }
              if (isThenable(r)) r.then(resolve, function (e) { fail(e); reject(e); });
              else resolve();
            };
            if (failed) {
              reject(new TypeError('the transform errored'));
              return;
            }
            // Either there is room in the readable's queue, or something is
            // already waiting for it — no pull will come for the second case.
            if (readable.desiredSize > 0 || readable._reads.length) {
              run();
              return;
            }
            room.push(run);
          });
        },
        close: function () {
          if (isFn(transformer.flush)) {
            return Promise.resolve(transformer.flush(tctl)).then(function () {
              ctl.close();
            });
          }
          ctl.close();
          return undefined;
        },
        abort: function (reason) {
          fail(reason);
        },
      },
      writableStrategy
    );
    this.readable = readable;
    this.writable = writable;
  }
  function withHwm(strategy, hwm) {
    var s = strategy || {};
    return { highWaterMark: s.highWaterMark === undefined ? hwm : s.highWaterMark, size: s.size };
  }

  // ---- TextEncoderStream / TextDecoderStream -----------------------------
  var encoderStream = { transform: function (chunk, c) { c.enqueue(new TextEncoder().encode(String(chunk))); } };
  function TextEncoderStream() {
    if (!(this instanceof TextEncoderStream)) return new TextEncoderStream();
    this.encoding = 'utf-8';
    var t = new TransformStream(encoderStream);
    this.readable = t.readable;
    this.writable = t.writable;
  }

  // An incremental UTF-8 decoder: a chunk boundary can land in the middle of a
  // multi-byte character, and a decoder that decodes each chunk alone turns
  // one such split into a replacement character. The tail is held until the
  // rest of the sequence arrives.
  function TextDecoderStream(label, opts) {
    if (!(this instanceof TextDecoderStream)) return new TextDecoderStream(label, opts);
    var dec = new G.TextDecoder(label, opts);
    this.encoding = dec.encoding;
    this.fatal = dec.fatal;
    this.ignoreBOM = dec.ignoreBOM;
    var t = new TransformStream({
      transform: function (chunk, c) {
        var u8 = chunk instanceof Uint8Array ? chunk : new Uint8Array(bytesOf(chunk));
        var out = dec.decode(u8, { stream: true });
        if (out) c.enqueue(out);
      },
      flush: function (c) {
        var out = dec.decode();
        if (out) c.enqueue(out);
      },
    });
    this.readable = t.readable;
    this.writable = t.writable;
  }

  G.ReadableStream = ReadableStream;
  G.ReadableStreamDefaultReader = ReadableStreamDefaultReader;
  G.WritableStream = WritableStream;
  G.WritableStreamDefaultWriter = WritableStreamDefaultWriter;
  G.TransformStream = TransformStream;
  G.TextEncoderStream = TextEncoderStream;
  G.TextDecoderStream = TextDecoderStream;
  G.CountQueuingStrategy = function CountQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  };
  G.CountQueuingStrategy.prototype.size = function () {
    return 1;
  };
  G.ByteLengthQueuingStrategy = function ByteLengthQueuingStrategy(opts) {
    this.highWaterMark = (opts && opts.highWaterMark) || 1;
  };
  G.ByteLengthQueuingStrategy.prototype.size = byteSize;

  // ---- Headers -----------------------------------------------------------
  //
  // A list of pairs, lower-cased names, values kept as they were written —
  // which is what makes `getSetCookie` and a repeated header survive a copy.
  var TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
  function headerName(v) {
    var s = String(v);
    if (!TOKEN.test(s)) throw new TypeError('invalid header name: ' + JSON.stringify(s));
    return s.toLowerCase();
  }
  function headerValue(v) {
    var s = String(v).replace(/^[\s]+|[\s]+$/g, '');
    if (/[\0\r\n]/.test(s)) throw new TypeError('invalid header value: ' + JSON.stringify(s));
    return s;
  }
  function Headers(init) {
    if (!(this instanceof Headers)) return new Headers(init);
    this._l = [];
    if (init !== undefined && init !== null) this._fill(init);
  }
  Headers.prototype._fill = function (init) {
    var self = this;
    if (init instanceof Headers) {
      for (var i = 0; i < init._l.length; i++) this._l.push([init._l[i][0], init._l[i][1]]);
      return;
    }
    if (typeof init[Symbol.iterator] === 'function' && !Array.isArray(init)) {
      var it = init[Symbol.iterator]();
      for (var step = it.next(); !step.done; step = it.next()) {
        var e = step.value;
        this.append(e[0], e[1]);
      }
      return;
    }
    if (Array.isArray(init)) {
      for (var k = 0; k < init.length; k++) this.append(init[k][0], init[k][1]);
      return;
    }
    Object.keys(init).forEach(function (k) {
      self.append(k, init[k]);
    });
  };
  Headers.prototype.append = function (name, value) {
    var n = headerName(name);
    var v = headerValue(value);
    this._l.push([n, v]);
  };
  Headers.prototype.set = function (name, value) {
    var n = headerName(name);
    var v = headerValue(value);
    var out = [];
    var placed = false;
    for (var i = 0; i < this._l.length; i++) {
      if (this._l[i][0] === n) {
        if (!placed) {
          out.push([n, v]);
          placed = true;
        }
      } else {
        out.push(this._l[i]);
      }
    }
    if (!placed) out.push([n, v]);
    this._l = out;
  };
  Headers.prototype.get = function (name) {
    var n = String(name).toLowerCase();
    var vals = [];
    for (var i = 0; i < this._l.length; i++) if (this._l[i][0] === n) vals.push(this._l[i][1]);
    if (!vals.length) return null;
    // `get` combines a repeated header with ", " — including `set-cookie`,
    // which is why `getSetCookie` exists beside it.
    return vals.join(', ');
  };
  /** The list a caller iterates: names in order, values combined, except
   *  `set-cookie`, whose every value is its own entry (WHATWG "sort and
   *  combine"). */
  Headers.prototype._sorted = function () {
    var names = [];
    var byName = Object.create(null);
    for (var i = 0; i < this._l.length; i++) {
      var n = this._l[i][0];
      if (!byName[n]) {
        byName[n] = [];
        names.push(n);
      }
      byName[n].push(this._l[i][1]);
    }
    names.sort();
    var out = [];
    for (var k = 0; k < names.length; k++) {
      var name = names[k];
      if (name === 'set-cookie') {
        for (var j = 0; j < byName[name].length; j++) out.push([name, byName[name][j]]);
      } else {
        out.push([name, byName[name].join(', ')]);
      }
    }
    return out;
  };
  Headers.prototype.getSetCookie = function () {
    var out = [];
    for (var i = 0; i < this._l.length; i++) if (this._l[i][0] === 'set-cookie') out.push(this._l[i][1]);
    return out;
  };
  Headers.prototype.has = function (name) {
    var n = String(name).toLowerCase();
    for (var i = 0; i < this._l.length; i++) if (this._l[i][0] === n) return true;
    return false;
  };
  Headers.prototype.delete = function (name) {
    var n = String(name).toLowerCase();
    this._l = this._l.filter(function (p) {
      return p[0] !== n;
    });
  };
  Headers.prototype.forEach = function (cb, thisArg) {
    var list = this._sorted();
    for (var i = 0; i < list.length; i++) cb.call(thisArg, list[i][1], list[i][0], this);
  };
  Headers.prototype.keys = function () {
    return this._sorted()
      .map(function (p) {
        return p[0];
      })
      [Symbol.iterator]();
  };
  Headers.prototype.values = function () {
    return this._sorted()
      .map(function (p) {
        return p[1];
      })
      [Symbol.iterator]();
  };
  Headers.prototype.entries = function () {
    return this._sorted()[Symbol.iterator]();
  };
  Headers.prototype[Symbol.iterator] = function () {
    return this.entries();
  };
  Object.defineProperty(Headers.prototype, Symbol.toStringTag, { value: 'Headers' });

  // ---- Blob / File -------------------------------------------------------
  //
  // A blob's bytes are the concatenation of its parts, so this needs no codec
  // and no stream: `stream()` hands the same bytes out in one chunk.
  function Blob(parts, opts) {
    if (!(this instanceof Blob)) return new Blob(parts, opts);
    var list = [];
    var arr = parts || [];
    for (var i = 0; i < arr.length; i++) {
      var p = arr[i];
      list.push(p instanceof Blob || (p && p._bytes) ? p._bytes : bytesOf(p));
    }
    this._bytes = concatBytes(list);
    this.size = this._bytes.length;
    var t = String((opts && opts.type) || '').toLowerCase();
    this.type = /^[\x20-\x7e]*$/.test(t) ? t : '';
  }
  Blob.prototype.text = function () {
    return Promise.resolve(utf8Decode(this._bytes));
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
      type: 'bytes',
      start: function (c) {
        if (u8.length) c.enqueue(u8);
        c.close();
      },
    });
  };
  Blob.prototype.slice = function (start, end, type) {
    var n = this._bytes.length;
    var s = start === undefined ? 0 : start < 0 ? Math.max(n + start, 0) : Math.min(start, n);
    var e = end === undefined ? n : end < 0 ? Math.max(n + end, 0) : Math.min(end, n);
    if (e < s) e = s;
    var b = new Blob([]);
    b._bytes = this._bytes.slice(s, e);
    b.size = b._bytes.length;
    b.type = /^[\x20-\x7e]*$/.test(String(type || '').toLowerCase()) ? String(type || '').toLowerCase() : '';
    return b;
  };
  Object.defineProperty(Blob.prototype, Symbol.toStringTag, { value: 'Blob' });

  function File(parts, name, opts) {
    if (!(this instanceof File)) return new File(parts, name, opts);
    Blob.call(this, parts, opts);
    this.name = String(name);
    this.lastModified = opts && opts.lastModified !== undefined ? Number(opts.lastModified) : Date.now();
  }
  File.prototype = Object.create(Blob.prototype);
  File.prototype.constructor = File;
  Object.defineProperty(File.prototype, Symbol.toStringTag, { value: 'File' });

  // ---- FormData ----------------------------------------------------------
  function FormData(form) {
    if (!(this instanceof FormData)) return new FormData(form);
    this._e = [];
    if (form) {
      var self = this;
      if (typeof form.elements !== 'undefined' && form.tagName === 'FORM') {
        throw new Error('AetoxUnsupported: new FormData(<form>) needs a DOM');
      }
    }
  }
  FormData.prototype.append = function (name, value, filename) {
    this._e.push([String(name), toFormValue(value, filename)]);
  };
  FormData.prototype.set = function (name, value, filename) {
    var n = String(name);
    var v = toFormValue(value, filename);
    var at = -1;
    this._e = this._e.filter(function (p, i) {
      if (p[0] !== n) return true;
      if (at < 0) {
        at = i;
        return true;
      }
      return false;
    });
    if (at < 0) this._e.push([n, v]);
    else this._e[at] = [n, v];
  };
  FormData.prototype.get = function (name) {
    var n = String(name);
    for (var i = 0; i < this._e.length; i++) if (this._e[i][0] === n) return this._e[i][1];
    return null;
  };
  FormData.prototype.getAll = function (name) {
    var n = String(name);
    var out = [];
    for (var i = 0; i < this._e.length; i++) if (this._e[i][0] === n) out.push(this._e[i][1]);
    return out;
  };
  FormData.prototype.has = function (name) {
    return this.get(name) !== null;
  };
  FormData.prototype.delete = function (name) {
    var n = String(name);
    this._e = this._e.filter(function (p) {
      return p[0] !== n;
    });
  };
  FormData.prototype.forEach = function (cb, thisArg) {
    for (var i = 0; i < this._e.length; i++) cb.call(thisArg, this._e[i][1], this._e[i][0], this);
  };
  FormData.prototype.entries = function () {
    return this._e
      .map(function (p) {
        return [p[0], p[1]];
      })
      [Symbol.iterator]();
  };
  FormData.prototype.keys = function () {
    return this._e
      .map(function (p) {
        return p[0];
      })
      [Symbol.iterator]();
  };
  FormData.prototype.values = function () {
    return this._e
      .map(function (p) {
        return p[1];
      })
      [Symbol.iterator]();
  };
  FormData.prototype[Symbol.iterator] = function () {
    return this.entries();
  };
  Object.defineProperty(FormData.prototype, Symbol.toStringTag, { value: 'FormData' });
  function toFormValue(value, filename) {
    if (value instanceof Blob) {
      if (filename !== undefined) return new File([value._bytes], filename, { type: value.type });
      return value;
    }
    return String(value);
  }
  /** A form as `multipart/form-data`: the boundary, the bytes, and the type. */
  function formDataPayload(fd) {
    var raw = new Uint8Array(N.randBytes(12));
    var hex = '';
    for (var i = 0; i < raw.length; i++) hex += (raw[i] < 16 ? '0' : '') + raw[i].toString(16);
    var boundary = '----AetoxFormBoundary' + hex;
    var head = [];
    var body = [];
    for (var k = 0; k < fd._e.length; k++) {
      var name = fd._e[k][0];
      var value = fd._e[k][1];
      head.push('--' + boundary + '\r\n');
      if (value && value._bytes) {
        var fname = esc(value.name || 'blob');
        head.push(
          'Content-Disposition: form-data; name="' +
            esc(name) +
            '"; filename="' +
            fname +
            '"\r\nContent-Type: ' +
            (value.type || 'application/octet-stream') +
            '\r\n\r\n'
        );
        body.push(toBytes(head.join('')));
        head = [];
        body.push(value._bytes);
        body.push(toBytes('\r\n'));
      } else {
        head.push('Content-Disposition: form-data; name="' + esc(name) + '"\r\n\r\n' + String(value) + '\r\n');
      }
    }
    if (head.length) body.push(toBytes(head.join('')));
    body.push(toBytes('--' + boundary + '--\r\n'));
    return {
      bytes: concatBytes(body),
      contentType: 'multipart/form-data; boundary=' + boundary,
    };
  }
  function esc(s) {
    return String(s).replace(/["\r\n]/g, function (m) {
      return m === '"' ? '%22' : m === '\r' ? '%0D' : '%0A';
    });
  }

  // ---- the body Request and Response share -------------------------------
  //
  // A body is either bytes (constructed here, or a string/blob/form) or a
  // stream (a response being downloaded). Reading it is one shot: `bodyUsed`
  // is set by the first reader, and a second read is the TypeError the spec
  // asks for, not a silent second copy.
  function BodyMixin() {}
  BodyMixin.prototype._setBody = function (body) {
    this.bodyUsed = false;
    this._stream = null;
    this._bytes = null;
    this._nullBody = body === null || body === undefined;
    this._bodyType = '';
    if (this._nullBody) return;
    if (body instanceof ReadableStream) {
      this._stream = body;
      return;
    }
    if (body instanceof Blob) {
      this._bytes = body._bytes;
      this._bodyType = body.type;
      return;
    }
    if (body instanceof FormData) {
      var p = formDataPayload(body);
      this._bytes = p.bytes;
      this._bodyType = p.contentType;
      return;
    }
    if (G.URLSearchParams && body instanceof G.URLSearchParams) {
      this._bytes = toBytes(String(body));
      this._bodyType = 'application/x-www-form-urlencoded;charset=UTF-8';
      return;
    }
    if (typeof body === 'string') {
      this._bytes = toBytes(body);
      this._bodyType = 'text/plain;charset=UTF-8';
      return;
    }
    this._bytes = bytesOf(body);
  };
  Object.defineProperty(BodyMixin.prototype, 'body', {
    get: function () {
      if (this._nullBody) return null;
      if (this._stream) return this._stream;
      if (this.bodyUsed) return null;
      var b = this._bytes || new Uint8Array(0);
      this._stream = new ReadableStream({
        type: 'bytes',
        start: function (c) {
          if (b.length) c.enqueue(b);
          c.close();
        },
      });
      return this._stream;
    },
  });
  /** The whole body as bytes, once. */
  BodyMixin.prototype._readAll = function () {
    var self = this;
    if (this.bodyUsed) return Promise.reject(new TypeError('body stream already read'));
    this.bodyUsed = true;
    if (this._bytes) return Promise.resolve(this._bytes);
    if (!this._stream) return Promise.resolve(new Uint8Array(0));
    var chunks = [];
    var reader = this._stream.getReader();
    function pump() {
      return reader.read().then(function (r) {
        if (r.done) return concatBytes(chunks);
        chunks.push(r.value instanceof Uint8Array ? r.value : new Uint8Array(bytesOf(r.value)));
        return pump();
      });
    }
    return pump();
  };
  BodyMixin.prototype.text = function () {
    return this._readAll().then(function (b) {
      return utf8Decode(b);
    });
  };
  BodyMixin.prototype.json = function () {
    return this.text().then(function (t) {
      return JSON.parse(t);
    });
  };
  BodyMixin.prototype.arrayBuffer = function () {
    return this._readAll().then(function (b) {
      var copy = b.slice();
      return copy.buffer;
    });
  };
  BodyMixin.prototype.bytes = function () {
    return this._readAll().then(function (b) {
      return b.slice();
    });
  };
  BodyMixin.prototype.blob = function () {
    var self = this;
    return this._readAll().then(function (b) {
      var t = self.headers ? self.headers.get('content-type') || '' : '';
      return new Blob([b], { type: t });
    });
  };
  BodyMixin.prototype.formData = function () {
    return this._readAll().then(function (b) {
      var ct = this.headers ? String(this.headers.get('content-type') || '') : '';
      return parseFormBody(ct, b);
    }.bind(this));
  };
  // A urlencoded or multipart body back into a `FormData`. Only what a form
  // sends is here; a nested multipart is not something `fetch` produces.
  function parseFormBody(ct, bytes) {
    var fd = new FormData();
    var type = ct.toLowerCase();
    if (type.indexOf('application/x-www-form-urlencoded') >= 0) {
      var params = new G.URLSearchParams(utf8Decode(bytes));
      params.forEach(function (v, k) {
        fd.append(k, v);
      });
      return fd;
    }
    var m = /boundary=(?:"([^"]+)"|([^;]+))/i.exec(ct);
    if (type.indexOf('multipart/form-data') < 0 || !m) {
      throw new TypeError('the body is not a form');
    }
    var boundary = '--' + (m[1] || m[2]);
    var text = utf8Decode(bytes);
    var parts = text.split(boundary);
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i];
      if (!part || part === '--\r\n' || part === '--') continue;
      var split = part.indexOf('\r\n\r\n');
      if (split < 0) continue;
      var head = part.slice(0, split);
      var value = part.slice(split + 4).replace(/\r\n$/, '');
      var name = /name="([^"]*)"/i.exec(head);
      var file = /filename="([^"]*)"/i.exec(head);
      var ctype = /content-type:\s*([^\r\n]+)/i.exec(head);
      if (!name) continue;
      if (file) {
        fd.append(name[1], new File([toBytes(value)], file[1], { type: ctype ? ctype[1].trim() : '' }));
      } else {
        fd.append(name[1], value);
      }
    }
    return fd;
  }

  // ---- Response ----------------------------------------------------------
  function Response(body, init) {
    if (!(this instanceof Response)) return new Response(body, init);
    init = init || {};
    this.status = init.status === undefined ? 200 : Number(init.status);
    if (this.status < 200 || this.status > 599) {
      throw new RangeError('init.status must be in 200..599');
    }
    this.statusText = init.statusText === undefined ? '' : String(init.statusText);
    // 204, 205 and 304 have no body, and giving one is a TypeError rather than
    // a body nobody can read.
    if ((this.status === 204 || this.status === 205 || this.status === 304) && body !== null && body !== undefined) {
      throw new TypeError('Response with null body status cannot have body');
    }
    this.headers = init.headers instanceof Headers ? init.headers : new Headers(init.headers);
    this.type = init.type || 'default';
    this.url = init.url === undefined ? '' : String(init.url);
    this.redirected = !!init.redirected;
    this._setBody(body);
    if (this._bodyType && !this.headers.has('content-type')) {
      this.headers.set('content-type', this._bodyType);
    }
  }
  Object.setPrototypeOf(Response.prototype, BodyMixin.prototype);
  Response.prototype.constructor = Response;
  Response.prototype.clone = function () {
    if (this.bodyUsed) throw new TypeError('the body has already been read');
    var copy = new Response(null, {
      status: this.status,
      statusText: this.statusText,
      headers: new Headers(this.headers),
      type: this.type,
      url: this.url,
      redirected: this.redirected,
    });
    if (this._stream) {
      var pair = this._stream.tee();
      this._stream = pair[0];
      copy._stream = pair[1];
      copy._nullBody = false;
    } else {
      copy._bytes = this._bytes;
      copy._bodyType = this._bodyType;
    }
    return copy;
  };
  Object.defineProperty(Response.prototype, 'ok', {
    get: function () {
      return this.status >= 200 && this.status <= 299;
    },
  });
  Response.json = function (data, init) {
    var i = init || {};
    var h = new Headers(i.headers);
    if (!h.has('content-type')) h.set('content-type', 'application/json');
    return new Response(JSON.stringify(data), {
      status: i.status === undefined ? 200 : i.status,
      statusText: i.statusText,
      headers: h,
    });
  };
  Response.error = function () {
    var r = new Response(null, { status: 200, type: 'error' });
    r.status = 0;
    return r;
  };
  Response.redirect = function (url, status) {
    var s = status === undefined ? 302 : status;
    if ([301, 302, 303, 307, 308].indexOf(s) < 0) {
      throw new RangeError('invalid redirect status: ' + s);
    }
    return new Response(null, { status: s, headers: { location: String(url) } });
  };
  Object.defineProperty(Response.prototype, Symbol.toStringTag, { value: 'Response' });

  // ---- Request -----------------------------------------------------------
  function Request(input, init) {
    if (!(this instanceof Request)) return new Request(input, init);
    init = init || {};
    var base = input instanceof Request ? input : null;
    var url;
    if (base) {
      url = init.url === undefined ? base.url : String(init.url);
    } else {
      url = String(input);
    }
    try {
      url = String(new G.URL(url));
    } catch (e) {
      throw new TypeError('Failed to parse URL from ' + url);
    }
    this.url = url;
    this.method = String(init.method || (base && base.method) || 'GET').toUpperCase();
    this.headers = new Headers(init.headers !== undefined ? init.headers : base ? base.headers : undefined);
    this.redirect = String(init.redirect || (base && base.redirect) || 'follow');
    this.credentials = String(init.credentials || (base && base.credentials) || 'same-origin');
    this.mode = String(init.mode || (base && base.mode) || 'cors');
    this.cache = String(init.cache || (base && base.cache) || 'default');
    this.referrer = 'about:client';
    this.destination = '';
    this.integrity = String(init.integrity || '');
    this.keepalive = !!init.keepalive;
    this.signal = init.signal || (base && base.signal) || null;
    this.duplex = init.duplex || (base && base.duplex) || 'half';
    var body = init.body !== undefined ? init.body : null;
    if (body !== null && (this.method === 'GET' || this.method === 'HEAD')) {
      throw new TypeError('Request with GET/HEAD method cannot have body.');
    }
    if (body === null && base && init.body === undefined && !base.bodyUsed && (base._stream || base._bytes)) {
      // A request made of another takes its body.
      this._setBody(base._stream || base._bytes);
      base.bodyUsed = true;
    } else this._setBody(body);
    if (this._bodyType && !this.headers.has('content-type')) {
      this.headers.set('content-type', this._bodyType);
    }
  }
  Object.setPrototypeOf(Request.prototype, BodyMixin.prototype);
  Request.prototype.constructor = Request;
  Request.prototype.clone = function () {
    if (this.bodyUsed) throw new TypeError('the body has already been read');
    var copy = new Request(this.url, {
      method: this.method,
      headers: new Headers(this.headers),
      redirect: this.redirect,
      credentials: this.credentials,
      mode: this.mode,
      cache: this.cache,
      signal: this.signal,
      duplex: this.duplex,
    });
    if (this._stream) {
      var pair = this._stream.tee();
      this._stream = pair[0];
      copy._stream = pair[1];
      copy._nullBody = false;
    } else {
      copy._bytes = this._bytes;
      copy._bodyType = this._bodyType;
    }
    return copy;
  };
  Request.prototype._pairs = function () {
    var out = {};
    for (var i = 0; i < this.headers._l.length; i++) out[this.headers._l[i][0]] = this.headers._l[i][1];
    return out;
  };
  Object.defineProperty(Request.prototype, Symbol.toStringTag, { value: 'Request' });

  G.Headers = Headers;
  G.Blob = Blob;
  G.File = File;
  G.FormData = FormData;
  G.Request = Request;
  G.Response = Response;

  // ---- the io-event dispatcher -------------------------------------------
  //
  // `node/fs.js` (a fragment that loads after this file) assigns
  // `globalThis.__aetoxIoEvent`, and every id it sees is an fd operation's.
  // Three more families ride the same queue — a streaming `fetch` body, a
  // WebSocket client, and (through this same hook) nothing else — so the
  // assignment is captured here and their ids are answered first; everything
  // else goes to the owner unchanged.
  var ioOwner = null;
  var fetches = Object.create(null);
  var sockets = Object.create(null);

  // One extra loop turn, for the *last* event of a request only. That event
  // closes the stream, so the request stops being the loop's reason to run in
  // the same breath — and the continuation that notices is a microtask away,
  // while the loop's "nothing left to do" check sits between the two. A 0 ms
  // timer is exactly one turn. Not per chunk: a timer per chunk on Windows
  // costs a whole system tick (15 ms), which would cap a download at 4 MB/s.
  var nudged = false;
  function nudge() {
    if (nudged) return;
    nudged = true;
    G.setTimeout(function () {
      nudged = false;
    }, 0);
  }
  function ioDispatch(id, kind, data) {
    // stdin's reader thread shares this queue, and its id is answered first:
    // it is one stream, not a table of file operations (`prelude.js`
    // `__aetoxStdinEvent`, part two).
    if (G.__aetoxStdinEvent && G.__aetoxStdinEvent(id, kind, data)) return;
    if (fetches[id]) {
      onFetchEvent(id, kind, data);
      // A request in flight keeps the loop alive on its own; only its last
      // event needs the extra turn.
      if (kind === 'end' || kind === 'error') nudge();
      return;
    }
    if (sockets[id]) {
      // An open socket is an open handle: the loop is not looking for a reason
      // to stop while one is here.
      onWsEvent(id, kind, data);
      return;
    }
    if (ioOwner) ioOwner(id, kind, data);
  }
  Object.defineProperty(G, '__aetoxIoEvent', {
    configurable: true,
    enumerable: false,
    get: function () {
      return ioDispatch;
    },
    set: function (fn) {
      ioOwner = fn;
    },
  });

  // ---- fetch -------------------------------------------------------------
  //
  // The promise settles when the *head* arrives, not when the body does. The
  // body is a stream whose pull asks `native.rs` for one more chunk, so what a
  // caller has not read yet is still in the socket, not in the heap.
  var NO_BODY = { 101: 1, 103: 1, 204: 1, 205: 1, 304: 1 };
  var MOVED = { 301: 1, 302: 1, 303: 1, 307: 1, 308: 1 };
  var UNZIP = { gzip: 'createGunzip', 'x-gzip': 'createGunzip', deflate: 'createInflate', br: 'createBrotliDecompress' };

  G.fetch = function (input, init) {
    var req;
    try {
      req = input instanceof Request && !init ? input : new Request(input, init);
      if (req.bodyUsed) throw new TypeError('Cannot construct a Request with a Request object that has already been used.');
    } catch (e) {
      return Promise.reject(e);
    }
    var signal = req.signal;
    if (signal && signal.aborted) return Promise.reject(signal.reason);
    // A body that is a stream is read to its end first: what is sent is sent whole.
    var bytes = req._stream ? req.arrayBuffer() : req._bytes || new Uint8Array(0);
    if (!req._nullBody) req.bodyUsed = true;
    return Promise.resolve(bytes).then(function (b) {
      return new Promise(function (resolve, reject) {
        var f = {
          url: req.url,
          method: req.method,
          pairs: req._pairs(),
          bytes: b instanceof Uint8Array ? b : new Uint8Array(b),
          redirect: req.redirect,
          hops: 0,
          resolve: resolve,
          reject: reject,
          ctl: null,
          res: null,
          id: 0,
        };
        if (signal) {
          if (signal.aborted) return reject(signal.reason);
          f.signal = signal;
          f.aborted = function () {
            endFetch(f);
            failFetch(f, signal.reason);
          };
          signal.addEventListener('abort', f.aborted);
        }
        startFetch(f);
      });
    });
  };

  function startFetch(f) {
    var pairs = {};
    var has = {};
    Object.keys(f.pairs).forEach(function (k) {
      var name = k.toLowerCase();
      // These say how the bytes are framed, which is the host's to say.
      if (name === 'content-length' || name === 'connection' || name === 'transfer-encoding') return;
      has[name] = true;
      pairs[k] = f.pairs[k];
    });
    if (!has.accept) pairs.accept = '*/*';
    if (!has['user-agent']) pairs['user-agent'] = 'node';
    if (!has['accept-encoding'] && !has.range) pairs['accept-encoding'] = 'gzip, deflate';
    try {
      f.id = N.fetchStart(f.method, f.url, JSON.stringify(pairs), f.bytes.slice().buffer);
    } catch (e) {
      endFetch(f);
      f.reject(e);
      return;
    }
    fetches[f.id] = f;
  }

  // Lets go of the request: nothing more is heard of it.
  function endFetch(f) {
    if (f.signal) f.signal.removeEventListener('abort', f.aborted);
    if (f.id && fetches[f.id] === f) {
      delete fetches[f.id];
      N.fetchCancel(f.id);
    }
  }
  function failFetch(f, err) {
    if (!f.res) f.reject(err);
    else if (f.ctl) {
      try {
        f.ctl.error(err);
      } catch (e) {
        /* closed already: it has all it was to have */
      }
    }
  }
  // Node's words for it: `fetch failed`, and the reason as its cause.
  function fetchError(text) {
    var cause = new Error(String(text).replace(/^fetch failed: /, ''));
    if (/refused|os error 10061|os error 111\b/i.test(text)) cause.code = 'ECONNREFUSED';
    else if (/does not resolve/.test(text)) cause.code = 'ENOTFOUND';
    else if (/timed? ?out/i.test(text)) cause.code = 'UND_ERR_CONNECT_TIMEOUT';
    else if (/closed|reset|aborted/i.test(text)) cause.code = 'UND_ERR_SOCKET';
    return new TypeError('fetch failed', { cause: cause });
  }

  // Whether the answer was only the way to another address, and is dealt with.
  function followFetch(f, status, headers) {
    var to = headers.get('location');
    if (!MOVED[status] || to === null || f.redirect === 'manual') return false;
    endFetch(f);
    var why = f.redirect === 'error' ? 'unexpected redirect' : f.hops >= 20 ? 'redirect count exceeded' : '';
    var next;
    try {
      next = new G.URL(to, f.url);
    } catch (e) {
      why = why || 'invalid redirect address ' + to;
    }
    if (!why && next.protocol !== 'http:' && next.protocol !== 'https:') why = 'URL scheme must be a HTTP(S) scheme';
    if (why) {
      f.reject(new TypeError('fetch failed', { cause: new Error(why) }));
      return true;
    }
    var drop = [];
    if ((status === 303 && f.method !== 'GET' && f.method !== 'HEAD') || ((status === 301 || status === 302) && f.method === 'POST')) {
      f.method = 'GET';
      f.bytes = new Uint8Array(0);
      drop.push('content-type', 'content-length', 'content-encoding', 'content-language', 'content-location');
    }
    // What was meant for one server is not told to another.
    if (next.origin !== new G.URL(f.url).origin) drop.push('authorization', 'proxy-authorization', 'cookie', 'host');
    Object.keys(f.pairs).forEach(function (k) {
      if (drop.indexOf(k.toLowerCase()) >= 0) delete f.pairs[k];
    });
    f.url = next.href;
    f.hops++;
    if (f.signal) f.signal.addEventListener('abort', f.aborted);
    startFetch(f);
    return true;
  }

  // The streams that undo the answer's `content-encoding`, joined.
  function unzipFetch(f, headers) {
    var names = (headers.get('content-encoding') || '').toLowerCase().split(',').map(function (x) {
      return x.trim();
    }).filter(Boolean).reverse();
    if (!names.length || !names.every(function (x) { return UNZIP[x]; })) return;
    var zlib = G.__aetoxBuiltins.zlib;
    var all = names.map(function (x) {
      return zlib[UNZIP[x]]();
    });
    all.forEach(function (z, i) {
      z.on('error', function (e) {
        endFetch(f);
        failFetch(f, new TypeError('terminated', { cause: e }));
      });
      if (i) all[i - 1].pipe(z);
    });
    var last = all[all.length - 1];
    last.on('data', function (b) {
      f.ctl.enqueue(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    });
    last.on('end', function () {
      f.ctl.close();
    });
    f.unzip = all[0];
  }

  function onFetchEvent(id, kind, data) {
    var f = fetches[id];
    if (!f) return;
    if (kind === 'head') {
      var head;
      try {
        head = JSON.parse(data);
      } catch (e) {
        endFetch(f);
        f.reject(new TypeError('fetch failed: malformed response head'));
        return;
      }
      var headers = new Headers();
      for (var i = 0; i < head.headers.length; i++) {
        headers.append(head.headers[i][0], head.headers[i][1]);
      }
      if (followFetch(f, head.status, headers)) return;
      var body = null;
      if (NO_BODY[head.status] || f.method === 'HEAD') endFetch(f);
      else {
        body = new ReadableStream({
          type: 'bytes',
          start: function (c) {
            f.ctl = c;
          },
          pull: function () {
            if (fetches[id] === f) N.fetchChunk(id);
          },
          cancel: function () {
            endFetch(f);
          },
        });
        unzipFetch(f, headers);
      }
      var res = new Response(body, {
        status: head.status,
        statusText: head.statusText,
        headers: headers,
        url: f.url,
        redirected: f.hops > 0,
        type: 'basic',
      });
      f.res = res;
      f.resolve(res);
      return;
    }
    if (kind === 'data') {
      // The event is the wake-up; the bytes are taken as an ArrayBuffer. A
      // latin1 string per chunk would be a body's worth of heap held until a
      // major GC, which for a 100 MB download is 100 MB of resident memory.
      takeFetch(f, N.fetchTake(id));
      // Compressed bytes may be too few to make any others: the reader waits still.
      if (f.unzip) N.fetchChunk(id);
      return;
    }
    if (kind === 'end') {
      // Whatever the last wake-up announced but the consumer has not taken yet
      // goes out before the stream closes: `end` is the last event, so this is
      // the last chance to hand the tail over.
      if (f.ctl) {
        for (var rest = N.fetchTake(id); rest && rest.byteLength; rest = N.fetchTake(id)) takeFetch(f, rest);
        if (f.unzip) f.unzip.end();
        else f.ctl.close();
      }
      // The request is over: this is what releases its native state (the last
      // chunks were still in it until a moment ago).
      endFetch(f);
      return;
    }
    if (kind === 'error') {
      endFetch(f);
      failFetch(f, f.res ? new TypeError('terminated', { cause: fetchError(data).cause }) : fetchError(data));
    }
  }
  function takeFetch(f, buf) {
    if (!buf || !buf.byteLength || !f.ctl) return;
    if (f.unzip) f.unzip.write(G.Buffer.from(buf));
    else f.ctl.enqueue(new Uint8Array(buf));
  }

  // ---- WebSocket (client) ------------------------------------------------
  //
  // WHATWG shape: `readyState`, `send`, `close`, and the four events. The
  // framing, masking, ping/pong and close handshake are `websocket.rs`'s; what
  // arrives here is already a whole message.
  var WS_CONNECTING = 0;
  var WS_OPEN = 1;
  var WS_CLOSING = 2;
  var WS_CLOSED = 3;

  function wsURL(u) {
    var s = String(u);
    s = s.replace(/^http(s?):\/\//i, function (m, secure) {
      return secure === 's' ? 'wss://' : 'ws://';
    });
    if (!/^wss?:\/\//i.test(s)) {
      throw new SyntaxError("Failed to construct 'WebSocket': The URL '" + u + "' is invalid.");
    }
    return s;
  }
  function wsEvent(type, init) {
    var ev = init || {};
    ev.type = type;
    ev.bubbles = false;
    ev.cancelable = false;
    ev.timeStamp = Date.now();
    return ev;
  }
  function WebSocket(url, protocols) {
    if (!(this instanceof WebSocket)) {
      throw new TypeError("Failed to construct 'WebSocket': use new");
    }
    this.url = wsURL(url);
    this.readyState = WS_CONNECTING;
    this.bufferedAmount = 0;
    this.extensions = '';
    this.protocol = '';
    this.binaryType = 'blob';
    this.onopen = null;
    this.onmessage = null;
    this.onerror = null;
    this.onclose = null;
    // `ping`/`pong` are not WHATWG events; a socket library that watches them
    // (this file's own `WebSocketServer`, `ws`'s client) needs them here, and
    // a browser-only caller simply never subscribes.
    this._events = { open: [], message: [], error: [], close: [], ping: [], pong: [] };
    var headers = {};
    var list = protocols === undefined ? [] : typeof protocols === 'string' ? [protocols] : protocols;
    if (list && list.length) {
      headers['Sec-WebSocket-Protocol'] = Array.prototype.join.call(list, ', ');
    }
    this._id = N.wsConnect(this.url, JSON.stringify(headers));
    sockets[this._id] = this;
  }
  WebSocket.CONNECTING = WS_CONNECTING;
  WebSocket.OPEN = WS_OPEN;
  WebSocket.CLOSING = WS_CLOSING;
  WebSocket.CLOSED = WS_CLOSED;
  Object.defineProperty(WebSocket.prototype, 'CONNECTING', { value: WS_CONNECTING });
  Object.defineProperty(WebSocket.prototype, 'OPEN', { value: WS_OPEN });
  Object.defineProperty(WebSocket.prototype, 'CLOSING', { value: WS_CLOSING });
  Object.defineProperty(WebSocket.prototype, 'CLOSED', { value: WS_CLOSED });
  WebSocket.prototype.addEventListener = function (type, fn) {
    if (this._events[type] && isFn(fn)) this._events[type].push(fn);
  };
  WebSocket.prototype.removeEventListener = function (type, fn) {
    var l = this._events[type];
    if (!l) return;
    var i = l.indexOf(fn);
    if (i >= 0) l.splice(i, 1);
  };
  WebSocket.prototype.dispatchEvent = function (ev) {
    this._emit(ev.type, ev);
    return true;
  };
  WebSocket.prototype._emit = function (type, ev) {
    ev.target = this;
    ev.currentTarget = this;
    var h = this['on' + type];
    var listeners = (this._events[type] || []).slice();
    if (isFn(h)) listeners.unshift(h);
    for (var i = 0; i < listeners.length; i++) {
      try {
        listeners[i].call(this, ev);
      } catch (e) {
        // A throwing listener is the listener's problem, as in a browser; it
        // must not stop the ones after it.
        G.setTimeout(function () {
          throw e;
        }, 0);
      }
    }
  };
  WebSocket.prototype.send = function (data) {
    if (this.readyState !== WS_OPEN) {
      throw new Error('WebSocket is not open: readyState ' + this.readyState);
    }
    if (typeof data === 'string') {
      N.wsSend(this._id, 1, latin1(toBytes(data)), true);
    } else if (data instanceof Blob) {
      N.wsSend(this._id, 2, latin1(data._bytes), true);
    } else {
      N.wsSend(this._id, 2, latin1(bytesOf(data)), true);
    }
  };
  WebSocket.prototype.sendBinary = function (data) {
    if (this.readyState !== WS_OPEN) {
      throw new Error('WebSocket is not open: readyState ' + this.readyState);
    }
    N.wsSend(this._id, 2, latin1(bytesOf(data)), true);
  };
  WebSocket.prototype.ping = function (data) {
    if (this.readyState !== WS_OPEN) return;
    N.wsSend(this._id, 9, latin1(bytesOf(data || new Uint8Array(0))), true);
  };
  WebSocket.prototype.close = function (code, reason) {
    if (this.readyState === WS_CLOSING || this.readyState === WS_CLOSED) return;
    var c = code === undefined ? 1000 : code;
    if (c !== 1000 && (c < 3000 || c > 4999)) {
      throw new TypeError('invalid close code: ' + c);
    }
    this.readyState = WS_CLOSING;
    N.wsClose(this._id, String(c), String(reason || ''));
  };
  WebSocket.prototype.terminate = function () {
    this.readyState = WS_CLOSED;
    N.wsKill(this._id);
  };
  Object.defineProperty(WebSocket.prototype, Symbol.toStringTag, { value: 'WebSocket' });

  function onWsEvent(id, kind, data) {
    var ws = sockets[id];
    if (!ws) return;
    if (kind === 'open') {
      ws.readyState = WS_OPEN;
      ws.protocol = String(data);
      ws._emit('open', wsEvent('open'));
      return;
    }
    if (kind === 'text') {
      ws._emit('message', wsEvent('message', { data: utf8Decode(unlatin1(data)), origin: '' }));
      return;
    }
    if (kind === 'bin') {
      var u8 = unlatin1(data);
      var payload = ws.binaryType === 'arraybuffer' ? u8.slice().buffer : new Blob([u8]);
      ws._emit('message', wsEvent('message', { data: payload, origin: '' }));
      return;
    }
    if (kind === 'ping' || kind === 'pong') {
      // Every ping is answered with a pong by the framing layer; these are the
      // events a socket library exposes on top of that.
      ws._emit(kind, wsEvent(kind, { data: unlatin1(data) }));
      return;
    }
    if (kind === 'close') {
      var parts = String(data).split('\u0000');
      ws.readyState = WS_CLOSED;
      delete sockets[id];
      ws._emit(
        'close',
        wsEvent('close', {
          code: parseInt(parts[0], 10) || 1005,
          reason: parts[1] || '',
          wasClean: true,
        })
      );
      return;
    }
    if (kind === 'error') {
      var msg = String(data);
      var err = new Error(msg);
      ws._emit('error', wsEvent('error', { message: msg, error: err }));
    }
  }

  // ---- WebSocket server --------------------------------------------------
  //
  // What `http.Server`'s 'upgrade' hands over is a socket and the bytes that
  // came with the request. The handshake is answered here, and from then on the
  // socket's bytes are frames: parsed by `websocket.rs`, framed there too, and
  // written back through the same `net.Socket` the server was already using.
  function WebSocketServer(opts, cb) {
    if (!(this instanceof WebSocketServer)) return new WebSocketServer(opts, cb);
    if (typeof opts === 'function') {
      cb = opts;
      opts = {};
    }
    opts = opts || {};
    this.clients = [];
    this._events = { connection: [], close: [], error: [], listening: [] };
    this._server = null;
    if (isFn(cb)) this.on('connection', cb);
    if (opts.server) this.attach(opts.server);
    else if (opts.port !== undefined) this.listen(opts.port, opts.host);
  }
  WebSocketServer.prototype.on = function (type, fn) {
    if (!this._events[type]) this._events[type] = [];
    this._events[type].push(fn);
    return this;
  };
  WebSocketServer.prototype.once = function (type, fn) {
    var self = this;
    var once = function () {
      self.removeListener(type, once);
      fn.apply(self, arguments);
    };
    return this.on(type, once);
  };
  WebSocketServer.prototype.removeListener = function (type, fn) {
    var l = this._events[type];
    if (!l) return this;
    var i = l.indexOf(fn);
    if (i >= 0) l.splice(i, 1);
    return this;
  };
  WebSocketServer.prototype.emit = function (type) {
    var args = Array.prototype.slice.call(arguments, 1);
    var l = (this._events[type] || []).slice();
    for (var i = 0; i < l.length; i++) l[i].apply(this, args);
    return l.length > 0;
  };
  WebSocketServer.prototype.attach = function (server) {
    var self = this;
    this._server = server;
    server.on('upgrade', function (req, socket, head) {
      self.handleUpgrade(req, socket, head);
    });
    return this;
  };
  WebSocketServer.prototype.listen = function (port, host) {
    var compat = G.__aetoxNodeCompat;
    if (!compat || !compat.http) {
      throw new Error('AetoxUnsupported: WebSocketServer.listen needs node:http');
    }
    var self = this;
    var server = compat.http.createServer(function (req, res) {
      res.statusCode = 426;
      res.setHeader('content-type', 'text/plain');
      res.end('upgrade required');
    });
    this.attach(server);
    server.listen(port, host, function () {
      self.emit('listening');
    });
    return this;
  };
  WebSocketServer.prototype.address = function () {
    return this._server && this._server.address ? this._server.address() : null;
  };
  WebSocketServer.prototype.close = function (cb) {
    for (var i = 0; i < this.clients.length; i++) this.clients[i].close(1001, 'going away');
    this.clients = [];
    if (this._server && this._server.close) this._server.close(cb);
    else if (isFn(cb)) cb();
    this.emit('close');
    return this;
  };
  WebSocketServer.prototype.handleUpgrade = function (req, socket, head, cb) {
    var key = req.headers ? req.headers['sec-websocket-key'] : null;
    if (!key) {
      socket.write('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
      socket.destroy();
      return;
    }
    var accept = N.wsAcceptKey(String(key));
    var offered = String((req.headers && req.headers['sec-websocket-protocol']) || '');
    // RFC 6455 §4.1: a subprotocol name is a token. Anything else is not
    // echoed back into a response header, whatever the request said.
    var first = offered ? offered.split(',')[0].trim() : '';
    var proto = TOKEN.test(first) ? first : '';
    var res =
      'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n' +
      'Sec-WebSocket-Accept: ' +
      accept +
      '\r\n';
    if (proto) res += 'Sec-WebSocket-Protocol: ' + proto + '\r\n';
    res += '\r\n';
    socket.write(res);
    var conn = new WebSocketConnection(this, socket, req, proto);
    this.clients.push(conn);
    var self = this;
    socket.on('data', function (d) {
      conn._feed(d);
    });
    socket.on('close', function () {
      conn._socketClosed();
    });
    socket.on('error', function (e) {
      conn._fail(e);
    });
    // Bytes that arrived with the request header block are the first frames.
    if (head && head.length) conn._feed(head);
    if (isFn(cb)) cb(conn, req);
    this.emit('connection', conn, req);
  };
  Object.defineProperty(WebSocketServer.prototype, Symbol.toStringTag, {
    value: 'WebSocketServer',
  });

  // One accepted connection. `ws`-shaped rather than WHATWG-shaped, because
  // this half only exists on a server and `ws` is the library a package graph
  // already knows: `send`, `ping`, `on('message'|'ping'|'pong'|'close')`.
  function WebSocketConnection(server, socket, req, protocol) {
    this._server = server;
    this._socket = socket;
    this.req = req;
    this.protocol = protocol || '';
    this.readyState = WS_OPEN;
    this.remoteAddress = (socket && socket.remoteAddress) || '';
    this._events = { message: [], ping: [], pong: [], close: [], error: [] };
    this._pid = N.wsParserNew(true, 0);
    this._closed = false;
  }
  WebSocketConnection.prototype.on = function (type, fn) {
    if (!this._events[type]) this._events[type] = [];
    this._events[type].push(fn);
    return this;
  };
  WebSocketConnection.prototype.once = function (type, fn) {
    var self = this;
    var once = function () {
      self.removeListener(type, once);
      fn.apply(self, arguments);
    };
    return this.on(type, once);
  };
  WebSocketConnection.prototype.removeListener = function (type, fn) {
    var l = this._events[type];
    if (!l) return this;
    var i = l.indexOf(fn);
    if (i >= 0) l.splice(i, 1);
    return this;
  };
  WebSocketConnection.prototype.emit = function (type) {
    var args = Array.prototype.slice.call(arguments, 1);
    var l = (this._events[type] || []).slice();
    for (var i = 0; i < l.length; i++) l[i].apply(this, args);
    return l.length > 0;
  };
  WebSocketConnection.prototype._sendFrame = function (op, payload, fin) {
    if (this._closed) return;
    var bytes = N.wsFrame(op, latin1(payload), false, fin !== false);
    try {
      this._socket.write(bytes, 'latin1');
    } catch (e) {
      this._fail(e);
    }
  };
  WebSocketConnection.prototype.send = function (data) {
    if (this.readyState !== WS_OPEN) {
      throw new Error('WebSocket is not open: readyState ' + this.readyState);
    }
    if (typeof data === 'string') this._sendFrame(1, toBytes(data), true);
    else this._sendFrame(2, bytesOf(data), true);
  };
  WebSocketConnection.prototype.ping = function (data) {
    this._sendFrame(9, bytesOf(data || new Uint8Array(0)), true);
  };
  WebSocketConnection.prototype.pong = function (data) {
    this._sendFrame(10, bytesOf(data || new Uint8Array(0)), true);
  };
  WebSocketConnection.prototype.close = function (code, reason) {
    if (this._closed) return;
    var c = code === undefined ? 1000 : code;
    var r = String(reason || '');
    var body = new Uint8Array(2 + r.length);
    body[0] = (c >> 8) & 0xff;
    body[1] = c & 0xff;
    body.set(toBytes(r), 2);
    this.readyState = WS_CLOSING;
    this._sendFrame(8, body, true);
    this._finish(c, r);
  };
  WebSocketConnection.prototype.terminate = function () {
    if (this._closed) return;
    this._finish(1006, '');
    try {
      this._socket.destroy();
    } catch (e) {
      // the socket was already gone
    }
  };
  WebSocketConnection.prototype._finish = function (code, reason) {
    if (this._closed) return;
    this._closed = true;
    this.readyState = WS_CLOSED;
    N.wsParserFree(this._pid);
    var i = this._server ? this._server.clients.indexOf(this) : -1;
    if (i >= 0) this._server.clients.splice(i, 1);
    try {
      this._socket.end();
    } catch (e) {
      // the socket was already gone
    }
    this.emit('close', code, reason);
  };
  WebSocketConnection.prototype._socketClosed = function () {
    this._finish(1006, '');
  };
  WebSocketConnection.prototype._fail = function (e) {
    if (this._closed) return;
    this.emit('error', e instanceof Error ? e : new Error(String(e)));
    this.terminate();
  };
  WebSocketConnection.prototype._feed = function (buf) {
    if (this._closed) return;
    var u8;
    if (buf instanceof Uint8Array) u8 = buf;
    else if (buf instanceof ArrayBuffer) u8 = new Uint8Array(buf);
    else u8 = new Uint8Array(buf.buffer, buf.byteOffset || 0, buf.byteLength);
    if (!u8.length) return;
    var events;
    try {
      events = JSON.parse(N.wsParserFeed(this._pid, latin1(u8)));
    } catch (e) {
      this._fail(e);
      return;
    }
    for (var i = 0; i < events.length; i++) {
      var ev = events[i];
      if (ev.op === 'text') {
        this.emit('message', utf8Decode(b64.decode(ev.d)), false);
      } else if (ev.op === 'binary') {
        this.emit('message', b64.decode(ev.d), true);
      } else if (ev.op === 'ping') {
        // RFC 6455 §5.5.3: answer before anything else happens.
        this._sendFrame(10, b64.decode(ev.d), true);
        this.emit('ping', b64.decode(ev.d));
      } else if (ev.op === 'pong') {
        this.emit('pong', b64.decode(ev.d));
      } else if (ev.op === 'close') {
        if (!this._closed) {
          var body = new Uint8Array(2);
          body[0] = (ev.code >> 8) & 0xff;
          body[1] = ev.code & 0xff;
          this._sendFrame(8, body, true);
          this._finish(ev.code, ev.reason || '');
        }
        return;
      } else if (ev.op === 'error') {
        this._fail(new Error(String(ev.d)));
        return;
      }
    }
  };
  Object.defineProperty(WebSocketConnection.prototype, Symbol.toStringTag, {
    value: 'WebSocketConnection',
  });

  G.WebSocket = G.WebSocket || WebSocket;
  G.WebSocketServer = WebSocketServer;
})();
