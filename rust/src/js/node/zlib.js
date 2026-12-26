  var zlibBuilt = null;
  function zlibModule() {
    if (zlibBuilt === null) zlibBuilt = makeZlib();
    return zlibBuilt;
  }
  // ------------------------------------------------------------------- zlib
  // Two faces of one codec: the one-shot call (`zlib.gzipSync`) and the stream
  // (`zlib.createGzip()`), which is the one a build tool uses — it gzips a
  // 5 MB chunk list 64 kB at a time and never holds the whole file.
  //
  // Both halves live in the host (`rust/src/zlib.rs`): a stream is an id, and
  // `zlibStreamWrite` hands it a chunk and takes back whatever it produced.
  // There is no buffering in this file, which is the whole point — a Transform
  // that accumulated its input would be `gzipSync` with extra steps.
  function makeZlib() {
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
      BROTLI_PARAM_MODE: 0, BROTLI_PARAM_QUALITY: 1, BROTLI_PARAM_LGWIN: 2,
      BROTLI_PARAM_LGBLOCK: 3, BROTLI_PARAM_DISABLE_LITERAL_CONTEXT_MODELING: 4,
      BROTLI_PARAM_SIZE_HINT: 5, BROTLI_PARAM_LARGE_WINDOW: 6,
      BROTLI_PARAM_NPOSTFIX: 7, BROTLI_PARAM_NDIRECT: 8,
      BROTLI_MODE_GENERIC: 0, BROTLI_MODE_TEXT: 1, BROTLI_MODE_FONT: 2,
      BROTLI_DEFAULT_QUALITY: 11, BROTLI_DEFAULT_WINDOW: 22,
      BROTLI_MIN_QUALITY: 0, BROTLI_MAX_QUALITY: 11,
      // Zstd, whose constants Node publishes as the numbers zstd.h gives them:
      // a caller builds `params` out of these, so the number is the API.
      ZSTD_CLEVEL_DEFAULT: 3,
      ZSTD_COMPRESS: 10, ZSTD_DECOMPRESS: 11,
      ZSTD_fast: 1, ZSTD_dfast: 2, ZSTD_greedy: 3, ZSTD_lazy: 4, ZSTD_lazy2: 5,
      ZSTD_btlazy2: 6, ZSTD_btopt: 7, ZSTD_btultra: 8, ZSTD_btultra2: 9,
      ZSTD_c_compressionLevel: 100, ZSTD_c_windowLog: 101, ZSTD_c_hashLog: 102,
      ZSTD_c_chainLog: 103, ZSTD_c_searchLog: 104, ZSTD_c_minMatch: 105,
      ZSTD_c_targetLength: 106, ZSTD_c_strategy: 107,
      ZSTD_c_enableLongDistanceMatching: 160, ZSTD_c_ldmHashLog: 161,
      ZSTD_c_ldmMinMatch: 162, ZSTD_c_ldmBucketSizeLog: 163,
      ZSTD_c_ldmHashRateLog: 164,
      ZSTD_c_contentSizeFlag: 200, ZSTD_c_checksumFlag: 201,
      ZSTD_c_dictIDFlag: 202, ZSTD_c_nbWorkers: 400, ZSTD_c_jobSize: 401,
      ZSTD_c_overlapLog: 402, ZSTD_d_windowLogMax: 100,
      ZSTD_e_continue: 0, ZSTD_e_flush: 1, ZSTD_e_end: 2,
      ZSTD_error_no_error: 0, ZSTD_error_GENERIC: 1,
      ZSTD_error_prefix_unknown: 10, ZSTD_error_version_unsupported: 12,
      ZSTD_error_frameParameter_unsupported: 14,
      ZSTD_error_frameParameter_windowTooLarge: 16,
      ZSTD_error_corruption_detected: 20, ZSTD_error_checksum_wrong: 22,
      ZSTD_error_literals_headerWrong: 24,
      ZSTD_error_dictionary_corrupted: 30, ZSTD_error_dictionary_wrong: 32,
      ZSTD_error_dictionaryCreation_failed: 34,
      ZSTD_error_parameter_unsupported: 40,
      ZSTD_error_parameter_combination_unsupported: 41,
      ZSTD_error_parameter_outOfBound: 42, ZSTD_error_tableLog_tooLarge: 44,
      ZSTD_error_maxSymbolValue_tooLarge: 46,
      ZSTD_error_maxSymbolValue_tooSmall: 48,
      ZSTD_error_stabilityCondition_notRespected: 50,
      ZSTD_error_stage_wrong: 60, ZSTD_error_init_missing: 62,
      ZSTD_error_memory_allocation: 64, ZSTD_error_workSpace_tooSmall: 66,
      ZSTD_error_dstSize_tooSmall: 70, ZSTD_error_srcSize_wrong: 72,
      ZSTD_error_dstBuffer_null: 74,
      ZSTD_error_noForwardProgress_destFull: 80,
      ZSTD_error_noForwardProgress_inputEmpty: 82,
    };
    // `zlib.codes` is Node's other table: the `Z_*` return codes, both ways
    // round, which is the shape its own `codes` object has.
    var codes = {
      Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1,
      Z_STREAM_ERROR: -2, Z_DATA_ERROR: -3, Z_MEM_ERROR: -4,
      Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
      0: 'Z_OK', 1: 'Z_STREAM_END', 2: 'Z_NEED_DICT', '-1': 'Z_ERRNO',
      '-2': 'Z_STREAM_ERROR', '-3': 'Z_DATA_ERROR', '-4': 'Z_MEM_ERROR',
      '-5': 'Z_BUF_ERROR', '-6': 'Z_VERSION_ERROR',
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
      return (c ^ -1) >>> 0;
    }

    function bytes(v) {
      return b2s(toBytesOf(v));
    }
    function outBuf(v) {
      if (v instanceof ArrayBuffer) return netBuf(new Uint8Array(v));
      return netBuf(v instanceof Uint8Array ? v : s2b(String(v)));
    }
    function levelOf(opts) {
      var l = opts && typeof opts === 'object' ? opts.level : opts;
      return typeof l === 'number' ? l : -1;
    }
    // The options object the host reads. Every key is present — `null` is "the
    // default", which is also how Node treats an option it was not given.
    function optsJson(o) {
      o = o && typeof o === 'object' ? o : {};
      var params = o.params && typeof o.params === 'object' ? o.params : null;
      return JSON.stringify({
        level: typeof o.level === 'number' ? o.level : null,
        windowBits: typeof o.windowBits === 'number' ? o.windowBits : null,
        strategy: typeof o.strategy === 'number' ? o.strategy : null,
        quality: params && typeof params[constants.BROTLI_PARAM_QUALITY] === 'number'
          ? params[constants.BROTLI_PARAM_QUALITY] : null,
        lgwin: params && typeof params[constants.BROTLI_PARAM_LGWIN] === 'number'
          ? params[constants.BROTLI_PARAM_LGWIN] : null,
        zparams: zstdParams(params),
      });
    }
    // A Zstd `params` object, as the host reads it: the keys are already the
    // `ZSTD_c_*` numbers, so the map travels as it was given, minus anything
    // that is not a number (a caller reading the table from `constants` always
    // has numbers here).
    function zstdParams(params) {
      if (!params || typeof params !== 'object') return null;
      var out = {};
      var any = false;
      for (var k in params) {
        var n = Number(k);
        var v = params[k];
        if (isFinite(n) && typeof v === 'number') {
          out[n] = v;
          any = true;
        }
      }
      return any ? out : null;
    }
    function flushName(kind) {
      switch (kind) {
        case constants.Z_SYNC_FLUSH: return 'sync';
        case constants.Z_FULL_FLUSH: return 'full';
        case constants.Z_PARTIAL_FLUSH: return 'partial';
        case constants.Z_FINISH: return 'finish';
        default: return 'none';
      }
    }
    function join(a, b) {
      var x = a ? new Uint8Array(a) : new Uint8Array(0);
      var y = b ? new Uint8Array(b) : new Uint8Array(0);
      if (x.length === 0) return y;
      if (y.length === 0) return x;
      var out = new Uint8Array(x.length + y.length);
      out.set(x, 0);
      out.set(y, x.length);
      return out;
    }

    // One codec, one buffer in, one buffer out. Every sync export is this.
    function oneShot(kind, buf, opts) {
      var id = N.zlibStreamNew(kind, optsJson(opts));
      try {
        var out = join(N.zlibStreamWrite(id, bytes(buf), 'none'), N.zlibStreamFinish(id));
        return outBuf(out);
      } catch (e) {
        N.zlibStreamFree(id);
        throw e;
      }
    }
    function deflateSync(buf, opts) {
      return oneShot('deflate', buf, opts);
    }
    function inflateSync(buf, opts) {
      return oneShot('inflate', buf, opts);
    }
    function deflateRawSync(buf, opts) {
      return oneShot('deflate-raw', buf, opts);
    }
    function inflateRawSync(buf, opts) {
      return oneShot('inflate-raw', buf, opts);
    }
    function gzipSync(buf, opts) {
      return oneShot('gzip', buf, opts);
    }
    function gunzipSync(buf, opts) {
      return oneShot('gunzip', buf, opts);
    }
    function brotliCompressSync(buf, opts) {
      return oneShot('brotli-compress', buf, opts);
    }
    function brotliDecompressSync(buf, opts) {
      return oneShot('brotli-decompress', buf, opts);
    }
    // Zstd: the same two shapes as the rest — one buffer in, one buffer out,
    // and a stream that keeps one codec alive across chunks.
    function zstdCompressSync(buf, opts) {
      return oneShot('zstd-compress', buf, opts);
    }
    function zstdDecompressSync(buf, opts) {
      return oneShot('zstd-decompress', buf, opts);
    }
    // `unzip` is the one that reads the format off the data: a gzip member
    // starts 1f 8b, anything else is a zlib stream.
    function unzipSync(buf, opts) {
      var u8 = toBytesOf(buf);
      if (u8.length >= 2 && u8[0] === 0x1f && u8[1] === 0x8b) return gunzipSync(buf, opts);
      return inflateSync(buf, opts);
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

    // ---- the stream ------------------------------------------------------
    // A Transform whose `_transform` is one call into the codec: the chunk goes
    // in, whatever the codec could emit comes out. Nothing is accumulated, so a
    // 1 MB file through `createGzip` holds one chunk.
    var Transform = streamModule().Transform;

    function Zlib(opts, kind) {
      if (!(this instanceof Zlib)) return new Zlib(opts, kind);
      var self = this;
      Transform.call(this, opts || {});
      this._kind = kind;
      this._opts = opts || {};
      this._closed = false;
      this._id = N.zlibStreamNew(kind, optsJson(opts));
    }
    Object.setPrototypeOf(Zlib.prototype, Transform.prototype);
    Object.setPrototypeOf(Zlib, Transform);
    Zlib.prototype.constructor = Zlib;
    // On the prototype, where a class made from this one finds and replaces them
    // (`class DeflateCRC32Stream extends zlib.DeflateRaw`).
    Zlib.prototype._transform = function (chunk, enc, done) {
      var out;
      try {
        out = N.zlibStreamWrite(this._id, bytes(chunk), 'none');
      } catch (e) {
        done(e);
        return;
      }
      if (out && out.byteLength) this.push(outBuf(out));
      done();
    };
    Zlib.prototype._flush = function (done) {
      if (this._closed) return done();
      this._closed = true;
      var out;
      try {
        out = N.zlibStreamFinish(this._id);
      } catch (e) {
        done(e);
        return;
      }
      if (out && out.byteLength) this.push(outBuf(out));
      done();
    };
    Zlib.prototype._destroy = function (err, cb) {
      if (!this._closed) {
        this._closed = true;
        try {
          N.zlibStreamFree(this._id);
        } catch (e) {
          /* nothing left to free */
        }
      }
      cb(err || null);
    };
    // Node's `flush(kind, cb)`: everything encoded so far, without ending the
    // stream. A gzip member stays one member; the flush only forces the codec
    // to emit what it was holding.
    Zlib.prototype.flush = function (kind, cb) {
      if (typeof kind === 'function') {
        cb = kind;
        kind = constants.Z_SYNC_FLUSH;
      }
      if (kind === undefined || kind === null) kind = constants.Z_SYNC_FLUSH;
      var out = N.zlibStreamWrite(this._id, '', flushName(kind));
      if (out && out.byteLength) this.push(outBuf(out));
      if (typeof cb === 'function') cb();
    };
    Zlib.prototype.params = function (level, strategy, cb) {
      // Levels are fixed when the codec is made, in this runtime as in zlib's
      // own deflateParams for a stream already in flight.
      if (typeof cb === 'function') cb();
    };
    Zlib.prototype.reset = function () {
      if (this._closed) return;
      N.zlibStreamFinish(this._id);
      this._closed = true;
      this._id = N.zlibStreamNew(this._kind, optsJson(this._opts));
      this._closed = false;
    };
    Zlib.prototype.close = function (cb) {
      if (typeof cb === 'function') streamModule().finished(this, cb);
      this.destroy();
    };

    function codecClass(name, kind) {
      function C(opts) {
        if (!(this instanceof C)) return new C(opts);
        Zlib.call(this, opts, kind);
      }
      Object.setPrototypeOf(C.prototype, Zlib.prototype);
      Object.setPrototypeOf(C, Zlib);
      C.prototype.constructor = C;
      C.prototype._codecName = name;
      return C;
    }
    var Deflate = codecClass('Deflate', 'deflate');
    var Inflate = codecClass('Inflate', 'inflate');
    var Gzip = codecClass('Gzip', 'gzip');
    var Gunzip = codecClass('Gunzip', 'gunzip');
    var DeflateRaw = codecClass('DeflateRaw', 'deflate-raw');
    var InflateRaw = codecClass('InflateRaw', 'inflate-raw');
    var BrotliCompress = codecClass('BrotliCompress', 'brotli-compress');
    var BrotliDecompress = codecClass('BrotliDecompress', 'brotli-decompress');
    var ZstdCompress = codecClass('ZstdCompress', 'zstd-compress');
    var ZstdDecompress = codecClass('ZstdDecompress', 'zstd-decompress');

    // `createUnzip` is the one stream that reads its format off the data, so it
    // cannot name a codec until the first chunk arrives — and the first chunk
    // may be one byte long. It holds the head until the answer is certain.
    function Unzip(opts) {
      if (!(this instanceof Unzip)) return new Unzip(opts);
      var self = this;
      Transform.call(this, opts || {});
      this._opts = opts || {};
      this._id = 0;
      this._head = new Uint8Array(0);
      this._closed = false;
      this._transform = function (chunk, enc, done) {
        var data = toBytesOf(chunk);
        if (self._id === 0) {
          var head = join(self._head, data);
          if (head.length < 2) {
            self._head = head;
            done();
            return;
          }
          self._head = new Uint8Array(0);
          var kind = head[0] === 0x1f && head[1] === 0x8b ? 'gunzip' : 'inflate';
          try {
            self._id = N.zlibStreamNew(kind, optsJson(self._opts));
            var out = N.zlibStreamWrite(self._id, b2s(head), 'none');
            if (out && out.byteLength) self.push(outBuf(out));
          } catch (e) {
            done(e);
            return;
          }
          done();
          return;
        }
        var more;
        try {
          more = N.zlibStreamWrite(self._id, b2s(data), 'none');
        } catch (e) {
          done(e);
          return;
        }
        if (more && more.byteLength) self.push(outBuf(more));
        done();
      };
      this._flush = function () {
        if (self._id !== 0 && !self._closed) {
          self._closed = true;
          var out = N.zlibStreamFinish(self._id);
          if (out && out.byteLength) self.push(outBuf(out));
        }
      };
      this._destroy = function (err, cb) {
        if (self._id !== 0 && !self._closed) {
          self._closed = true;
          N.zlibStreamFree(self._id);
        }
        cb(err || null);
      };
    }
    Object.setPrototypeOf(Unzip.prototype, Transform.prototype);
    Unzip.prototype.constructor = Unzip;

    function make(C, opts) {
      return new C(opts);
    }

    return {
      constants: constants,
      codes: codes,
      crc32: crc32,
      deflate: cbPair(deflateSync), deflateSync: deflateSync,
      inflate: cbPair(inflateSync), inflateSync: inflateSync,
      gzip: cbPair(gzipSync), gzipSync: gzipSync,
      gunzip: cbPair(gunzipSync), gunzipSync: gunzipSync,
      deflateRaw: cbPair(deflateRawSync), deflateRawSync: deflateRawSync,
      inflateRaw: cbPair(inflateRawSync), inflateRawSync: inflateRawSync,
      unzip: cbPair(unzipSync), unzipSync: unzipSync,
      brotliCompress: cbPair(brotliCompressSync), brotliCompressSync: brotliCompressSync,
      brotliDecompress: cbPair(brotliDecompressSync), brotliDecompressSync: brotliDecompressSync,
      zstdCompress: cbPair(zstdCompressSync), zstdCompressSync: zstdCompressSync,
      zstdDecompress: cbPair(zstdDecompressSync), zstdDecompressSync: zstdDecompressSync,
      createDeflate: function (o) { return make(Deflate, o); },
      createInflate: function (o) { return make(Inflate, o); },
      createGzip: function (o) { return make(Gzip, o); },
      createGunzip: function (o) { return make(Gunzip, o); },
      createDeflateRaw: function (o) { return make(DeflateRaw, o); },
      createInflateRaw: function (o) { return make(InflateRaw, o); },
      createUnzip: function (o) { return make(Unzip, o); },
      createBrotliCompress: function (o) { return make(BrotliCompress, o); },
      createBrotliDecompress: function (o) { return make(BrotliDecompress, o); },
      createZstdCompress: function (o) { return make(ZstdCompress, o); },
      createZstdDecompress: function (o) { return make(ZstdDecompress, o); },
      Zlib: Zlib,
      Deflate: Deflate, Inflate: Inflate, Gzip: Gzip, Gunzip: Gunzip,
      DeflateRaw: DeflateRaw, InflateRaw: InflateRaw, Unzip: Unzip,
      BrotliCompress: BrotliCompress, BrotliDecompress: BrotliDecompress,
      ZstdCompress: ZstdCompress, ZstdDecompress: ZstdDecompress,
    };
  }
