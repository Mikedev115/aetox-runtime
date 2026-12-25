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
  // Node's `readableLength`: the bytes buffered and not yet taken by a reader.
  // A stream nobody is reading grows; a stream being read stays near zero, and
  // that is the number a ceiling on a pipe has to be measured against.
  Object.defineProperty(Readable.prototype, 'readableLength', {
    get: function () {
      var st = this._readableState;
      return st ? st.length : 0;
    },
  });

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
  //
  // `write()` answering false means "stop until 'drain'", and the pause below
  // is what turns that into backpressure. It is applied only while the
  // destination still owes a drain: a Transform whose `_transform` answers
  // immediately finishes its write inside this call, so its 'drain' has already
  // fired by the time `write()` returns and resuming on it is over. Pausing
  // after that leaves the source stopped with nobody left to start it again —
  // a 64 kB chunk into a synchronous Transform stalled the pipe for good.
  Readable.prototype.__deliver = function (c) {
    var st = this._readableState;
    var paused = false;
    for (var i = 0; i < st.pipes.length; i++) {
      var dest = st.pipes[i];
      if (!dest.write(c)) {
        var wst = dest._writableState;
        if (!wst || wst.needDrain) paused = true;
      }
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
        // `_read(n)` takes the number of items the consumer has room for, and
        // Node passes the high-water mark. A `_read` that loops `n` times
        // (`readdirp` does: `while (n > 0)`) is a stream that never pushes and
        // never ends when it is called with nothing — which is what chokidar
        // waiting for a directory listing forever looked like.
        self._read(self._readableState.highWaterMark);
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
    // Resume unconditionally on a drain. `ended` says nothing more will be
    // pushed; it does not say the buffer is empty, and chunks already read from
    // the source still have to reach this destination. Refusing to resume an
    // ended source is how fifteen buffered chunks of a sixteen-chunk file were
    // stranded while the sink waited for a write that would never come.
    var onDrain = function () {
      if (!self._readableState.endEmitted) self.resume();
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
    // Not `Writable.call(this, opts)`: that guard answers a new `Writable` to
    // anything that is not `instanceof Writable`, and a Duplex is not — its
    // prototype chains through `Readable`. The call initialised nothing and
    // left every plain Duplex without a writable half, which is why a composed
    // stream swallowed its input and never finished.
    this.__duplexOpts = opts;
    initWritable(this, opts);
  }
  Object.setPrototypeOf(Duplex.prototype, Readable.prototype);
  Object.setPrototypeOf(Duplex, Readable);
  Object.keys(Writable.prototype).forEach(function (k) {
    Duplex.prototype[k] = Writable.prototype[k];
  });
  // The writable half's buffer. Defined here rather than on `Writable.prototype`
  // because the loop above copies enumerable names by value, and a getter read
  // off the prototype itself would say zero. `readableLength` comes down the
  // chain from `Readable.prototype`.
  Object.defineProperty(Duplex.prototype, 'writableLength', {
    get: function () {
      var st = this._writableState;
      return st ? st.length : 0;
    },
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
  // The module is the old Stream class, and packages still inherit from it:
  // util.inherits(Parser, require('stream')).
  return Object.assign(Stream, stream);
  }
  var streamBuilt = null;
  function streamModule() {
    if (streamBuilt === null) built('stream', (streamBuilt = makeStream()));
    return streamBuilt;
  }

