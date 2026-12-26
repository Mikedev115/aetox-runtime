  // --------------------------------------------------------- crypto as streams
  // A hash, a cipher and a signer are streams too: `file.pipe(createHash('sha256'))`.
  // Most are only ever told `update` and `digest`, so what makes one a stream is put
  // under them all when the first is used as one.
  (function () {
    var crypto = G.__aetoxBuiltins.crypto;
    var kinds = [];
    [crypto.Hash, crypto.Hmac, crypto.Cipheriv, crypto.Sign].forEach(function (C) {
      if (C && kinds.indexOf(C) < 0) kinds.push(C);
    });

    function link() {
      var S = streamModule();
      var lazy = Object.create(S.Transform.prototype);
      // Node's LazyTransform: the state is made when it is first looked at.
      ['_readableState', '_writableState'].forEach(function (name) {
        Object.defineProperty(lazy, name, {
          configurable: true,
          enumerable: true,
          get: function () {
            S.Transform.call(this, {});
            this._writableState.decodeStrings = false;
            return this[name];
          },
          set: function (v) {
            Object.defineProperty(this, name, { value: v, enumerable: true, configurable: true, writable: true });
          },
        });
      });
      var hashed = {
        _transform: function (chunk, enc, cb) {
          this.update(chunk, enc === 'buffer' ? undefined : enc);
          cb();
        },
        _flush: function (cb) {
          this.push(this.digest());
          cb();
        },
      };
      var ciphered = {
        _transform: function (chunk, enc, cb) {
          this.push(this.update(chunk, enc === 'buffer' ? undefined : enc));
          cb();
        },
        _flush: function (cb) {
          try {
            this.push(this.final());
          } catch (e) {
            return cb(e);
          }
          cb();
        },
      };
      var signed = {
        _transform: hashed._transform,
        _flush: function (cb) {
          cb();
        },
      };
      kinds.forEach(function (C) {
        var own = C === crypto.Cipheriv ? ciphered : C === crypto.Sign ? signed : hashed;
        Object.setPrototypeOf(C.prototype, Object.assign(Object.create(lazy), own));
        // `end()` of a signer is the stream's, once it is one.
        if (C === crypto.Sign) delete C.prototype.end;
      });
    }

    var first = {};
    [
      'on', 'once', 'off', 'addListener', 'removeListener', 'removeAllListeners', 'prependListener', 'prependOnceListener', 'emit',
      'listenerCount', 'listeners', 'pipe', 'unpipe', 'write', 'end', 'read', 'resume', 'pause', 'setEncoding', 'destroy', 'cork', 'uncork',
      Symbol.asyncIterator,
    ].forEach(function (name) {
      Object.defineProperty(first, name, {
        configurable: true,
        writable: true,
        value: function () {
          link();
          return this[name].apply(this, arguments);
        },
      });
    });
    kinds.forEach(function (C) {
      Object.setPrototypeOf(C.prototype, first);
    });
  })();

