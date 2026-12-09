  // ---- writable ----------------------------------------------------------
  function WritableStream(sink) {
    if (!(this instanceof WritableStream)) return new WritableStream(sink);
    sink = sink || {};
    this._sink = sink;
    this._closed = false;
    this._errored = null;
    this._locked = false;
    this._chain = Promise.resolve();
    var self = this;
    this._controller = {
      error: function (e) {
        self._errored = e;
      },
      get desiredSize() {
        return 1;
      },
    };
    if (typeof sink.start === 'function') {
      try {
        sink.start(this._controller);
      } catch (e) {
        this._errored = e;
      }
    }
  }
  Object.defineProperty(WritableStream.prototype, 'locked', {
    get: function () {
      return this._locked;
    },
  });
  WritableStream.prototype.getWriter = function () {
    if (this._locked) throw new TypeError('WritableStream is locked to another writer');
    this._locked = true;
    return new WritableStreamDefaultWriter(this);
  };
  WritableStream.prototype.abort = function (reason) {
    this._closed = true;
    var sink = this._sink;
    if (typeof sink.abort === 'function') {
      try {
        return Promise.resolve(sink.abort(reason));
      } catch (e) {
        return Promise.reject(e);
      }
    }
    return Promise.resolve();
  };
  WritableStream.prototype.close = function () {
    return this.getWriter().close();
  };

  function WritableStreamDefaultWriter(stream) {
    this._stream = stream;
  }
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'closed', {
    get: function () {
      return this._stream._chain;
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'ready', {
    get: function () {
      return Promise.resolve();
    },
  });
  Object.defineProperty(WritableStreamDefaultWriter.prototype, 'desiredSize', {
    get: function () {
      return 1;
    },
  });
  WritableStreamDefaultWriter.prototype.write = function (chunk) {
    var s = this._stream;
    if (s._errored) return Promise.reject(s._errored);
    var sink = s._sink;
    s._chain = s._chain.then(function () {
      if (typeof sink.write !== 'function') return undefined;
      return sink.write(chunk, s._controller);
    });
    return s._chain;
  };
  WritableStreamDefaultWriter.prototype.close = function () {
    var s = this._stream;
    if (s._closed) return s._chain;
    s._closed = true;
    var sink = s._sink;
    s._chain = s._chain.then(function () {
      if (typeof sink.close === 'function') return sink.close();
      return undefined;
    });
    return s._chain;
  };
  WritableStreamDefaultWriter.prototype.abort = function (reason) {
    return this._stream.abort(reason);
  };
  WritableStreamDefaultWriter.prototype.releaseLock = function () {
    this._stream._locked = false;
  };

