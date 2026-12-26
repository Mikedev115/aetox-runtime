  // ---------------------------------------------------------- string_decoder
  // Text out of bytes that arrive in pieces: a character cut in two waits for its
  // other half. A Thai letter is three bytes, so any chunk may end inside one.
  var DECODER_NAMES = {
    utf8: 'utf8', 'utf-8': 'utf8', ucs2: 'utf16le', 'ucs-2': 'utf16le', utf16le: 'utf16le', 'utf-16le': 'utf16le',
    latin1: 'latin1', binary: 'latin1', base64: 'base64', base64url: 'base64url', ascii: 'ascii', hex: 'hex',
  };
  // How many of the first bytes make whole characters.
  function wholeBytes(u8, enc) {
    var n = u8.length;
    if (enc === 'base64' || enc === 'base64url') return n - (n % 3);
    if (enc === 'utf16le') {
      n -= n % 2;
      return n >= 2 && (u8[n - 1] & 0xfc) === 0xd8 ? n - 2 : n;
    }
    if (enc !== 'utf8') return n;
    for (var back = 1; back <= 3 && back <= n; back++) {
      var b = u8[n - back];
      if ((b & 0xc0) === 0x80) continue;
      var size = b >= 0xf0 && b < 0xf5 ? 4 : b >= 0xe0 && b < 0xf0 ? 3 : b >= 0xc2 && b < 0xe0 ? 2 : 1;
      return size > back ? n - back : n;
    }
    return n;
  }
  function StringDecoder(enc) {
    var name = enc === undefined || enc === null || enc === '' ? 'utf8' : DECODER_NAMES[String(enc).toLowerCase()];
    if (!name) throw new (nodeErrorsModule().codes.ERR_UNKNOWN_ENCODING)(enc);
    this.encoding = name;
    Object.defineProperty(this, '_rest', { value: null, writable: true });
  }
  StringDecoder.prototype.write = function (buf) {
    if (typeof buf === 'string') return buf;
    if (!ArrayBuffer.isView(buf)) {
      throw new (nodeErrorsModule().codes.ERR_INVALID_ARG_TYPE)('buf', ['Buffer', 'TypedArray', 'DataView'], buf);
    }
    var b = G.Buffer.from(buf.buffer, buf.byteOffset, buf.byteLength);
    if (this._rest) b = G.Buffer.concat([this._rest, b]);
    var n = wholeBytes(b, this.encoding);
    this._rest = n < b.length ? G.Buffer.from(b.subarray(n)) : null;
    return b.toString(this.encoding, 0, n);
  };
  StringDecoder.prototype.end = function (buf) {
    var out = buf === undefined ? '' : this.write(buf);
    if (this._rest) {
      out += this._rest.toString(this.encoding);
      this._rest = null;
    }
    return out;
  };
  StringDecoder.prototype.text = function (buf, offset) {
    this._rest = null;
    return this.write(buf.subarray(offset));
  };
  Object.defineProperty(StringDecoder.prototype, 'lastNeed', {
    configurable: true,
    enumerable: true,
    get: function () {
      if (!this._rest) return 0;
      var b = this._rest[0];
      return (this.encoding === 'utf8' ? (b >= 0xf0 ? 4 : b >= 0xe0 ? 3 : 2) : this.encoding === 'utf16le' ? (this._rest.length > 1 ? 4 : 2) : 3) - this._rest.length;
    },
  });
  Object.defineProperty(StringDecoder.prototype, 'lastChar', {
    configurable: true,
    enumerable: true,
    get: function () {
      var held = G.Buffer.alloc(4);
      if (this._rest) held.set(this._rest);
      return held;
    },
  });
  Object.defineProperty(StringDecoder.prototype, 'lastTotal', {
    configurable: true,
    enumerable: true,
    get: function () {
      return this._rest ? this._rest.length + this.lastNeed : 0;
    },
  });

