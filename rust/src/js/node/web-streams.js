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

