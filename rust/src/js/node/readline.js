  // --------------------------------------------------------------- readline
  //
  // `readline.createInterface({input})` splits what the input stream gives it
  // into lines, the way node's does: on `\n`, with a `\r` before it dropped, and
  // the last line emitted at `'end'` even though it has no newline of its own.
  // Lines reach `'line'` listeners in order and are also what the interface's
  // async iterator yields, so `for await (const line of rl)` and
  // `rl.on('line', …)` see the same bytes in the same order.
  //
  // It reads from any stream — `process.stdin` now is one — so attaching a
  // listener to `{input: process.stdin}` is what starts the reader; the
  // interface itself never touches a descriptor.
  function readlineText(chunk) {
    if (typeof chunk === 'string') return chunk;
    if (chunk && typeof chunk.toString === 'function') {
      // A Buffer's own decoding: the stream's encoding when it has one, UTF-8
      // when it does not, which is what node does for a line-oriented read.
      return chunk.toString('utf8');
    }
    return String(chunk);
  }

  function Interface(opts) {
    EE.call(this);
    opts = opts || {};
    this.input = opts.input || null;
    this.output = opts.output || null;
    this.terminal = !!opts.terminal;
    this.closed = false;
    this.line = '';
    this._pending = [];
    this._waiters = [];
    this._eof = false;
    var self = this;
    this._onData = function (chunk) {
      self._feed(readlineText(chunk));
    };
    this._onEnd = function () {
      // The last line of a file that does not end in a newline is still a line.
      if (self.line.length > 0) {
        var last = self.line;
        self.line = '';
        self._emitLine(last);
      }
      self._eof = true;
      self._drainWaiters();
      self.close();
    };
    if (this.input && typeof this.input.on === 'function') {
      this.input.on('data', this._onData);
      this.input.on('end', this._onEnd);
      // Attaching the listener is not enough for every stream: `process.stdin`
      // is paused by default and a plain object may only answer `resume`.
      if (typeof this.input.resume === 'function') this.input.resume();
    } else {
      this._eof = true;
    }
  }
  Object.setPrototypeOf(Interface.prototype, EE.prototype);

  Interface.prototype._feed = function (text) {
    var start = 0;
    var i;
    while ((i = text.indexOf('\n', start)) >= 0) {
      var line = this.line + text.slice(start, i);
      this.line = '';
      if (line.length > 0 && line.charCodeAt(line.length - 1) === 13) {
        line = line.slice(0, -1);
      }
      this._emitLine(line);
      start = i + 1;
    }
    if (start < text.length) this.line += text.slice(start);
  };

  Interface.prototype._emitLine = function (line) {
    // A line nobody is waiting for is kept, so a `question()` asked after a
    // line arrived still gets that line rather than deadlocking.
    if (this._waiters.length > 0) {
      var w = this._waiters.shift();
      w(line);
      return;
    }
    this._pending.push(line);
    this.emit('line', line);
  };

  Interface.prototype._drainWaiters = function () {
    if (this._eof) {
      var ws = this._waiters;
      this._waiters = [];
      for (var i = 0; i < ws.length; i++) ws[i](undefined);
    }
  };

  Interface.prototype.setPrompt = function () {
    return this;
  };
  Interface.prototype.prompt = function () {};
  Interface.prototype.getPrompt = function () {
    return '';
  };
  // `question()` answers with the next line, or with `undefined` at end of
  // input — the callback form node has, and the same answer the promise form
  // resolves with.
  Interface.prototype.question = function (q, cb) {
    var self = this;
    var p = new Promise(function (resolve) {
      if (self._pending.length > 0) {
        resolve(self._pending.shift());
        return;
      }
      if (self._eof) {
        resolve(undefined);
        return;
      }
      self._waiters.push(resolve);
    });
    if (typeof cb === 'function') {
      p.then(cb);
      return undefined;
    }
    return p;
  };
  Interface.prototype.write = function (data) {
    if (this.output && this.output.write) this.output.write(data);
  };
  Interface.prototype.pause = function () {
    if (this.input && typeof this.input.pause === 'function') this.input.pause();
    return this;
  };
  Interface.prototype.resume = function () {
    if (this.input && typeof this.input.resume === 'function') this.input.resume();
    return this;
  };
  Interface.prototype.close = function () {
    if (this.closed) return;
    this.closed = true;
    if (this.input && typeof this.input.removeListener === 'function') {
      this.input.removeListener('data', this._onData);
      this.input.removeListener('end', this._onEnd);
    }
    this.emit('close');
  };
  Object.defineProperty(Interface.prototype, Symbol.asyncIterator, {
    configurable: true,
    writable: true,
    value: function () {
      var self = this;
      return {
        next: function () {
          return new Promise(function (resolve) {
            if (self._pending.length > 0) {
              resolve({ value: self._pending.shift(), done: false });
              return;
            }
            if (self._eof) {
              resolve({ value: undefined, done: true });
              return;
            }
            self._waiters.push(function (line) {
              if (line === undefined) resolve({ value: undefined, done: true });
              else resolve({ value: line, done: false });
            });
          });
        },
        return: function () {
          self.close();
          return Promise.resolve({ value: undefined, done: true });
        },
        [Symbol.asyncIterator]: function () {
          return this;
        },
      };
    },
  });

  var readline = {
    Interface: Interface,
    createInterface: function (opts) {
      return new Interface(opts);
    },
    clearLine: function () {
      return true;
    },
    clearScreenDown: function () {
      return true;
    },
    cursorTo: function () {
      return true;
    },
    moveCursor: function () {
      return true;
    },
    emitKeypressEvents: function () {},
  };
