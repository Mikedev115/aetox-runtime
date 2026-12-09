  // --------------------------------------------------------------- readline
  //
  // A line interface over a stream, which is what `node:readline` is: Node's
  // own class does not need a terminal, it needs an input stream, and
  // `createInterface({input: process.stdin})` has to yield the lines that
  // arrive on it — the MCP SDK's stdio transport and every prompt-driven CLI
  // are built on exactly that.
  //
  // The shape here follows Node where it matters to a caller: 'line' per line
  // without its ending, `question()` taking the next line and not emitting it
  // as 'line', `for await` over the interface, and 'close' when the input ends.
  var readlineStreams = null;
  function readlineText(chunk) {
    if (typeof chunk === 'string') return chunk;
    if (G.__aetoxDecodeUtf8 && chunk && chunk.length !== undefined) {
      return G.__aetoxDecodeUtf8(chunk);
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
    this.completer = typeof opts.completer === 'function' ? opts.completer : null;
    this._partial = '';
    this._queue = [];
    this._waiters = [];
    this._question = null;
    var self = this;
    if (this.input && typeof this.input.on === 'function') {
      this.input.on('data', function (chunk) {
        self._feed(chunk);
      });
      this.input.on('end', function () {
        self._finish();
      });
      if (this.input.on && this.input.resume) this.input.resume();
    }
  }
  Object.setPrototypeOf(Interface.prototype, EE.prototype);
  Interface.prototype.constructor = Interface;

  // One chunk of input: append what was left over, take every complete line out
  // of it, and keep the tail for the next chunk. `\r\n` and `\n` both end a
  // line, which is what Node accepts on every platform.
  Interface.prototype._feed = function (chunk) {
    var s = this._partial + readlineText(chunk);
    var lines = s.split(/\r?\n/);
    this._partial = lines.pop();
    for (var i = 0; i < lines.length; i++) this._line(lines[i]);
  };

  Interface.prototype._line = function (line) {
    if (this._question) {
      var q = this._question;
      this._question = null;
      q(line);
      return;
    }
    if (this._waiters.length) {
      this._waiters.shift()({ value: line, done: false });
    } else {
      this._queue.push(line);
    }
    this.emit('line', line);
  };

  // The input ended. A last line with no newline is still a line (a file read
  // through a pipe ends without one), and then the interface closes.
  Interface.prototype._finish = function () {
    if (this._partial.length) {
      var last = this._partial;
      this._partial = '';
      this._line(last);
    }
    this.close();
  };

  Interface.prototype.setPrompt = function (p) {
    this._prompt = p;
    return this;
  };
  Interface.prototype.getPrompt = function () {
    return this._prompt || '';
  };
  Interface.prototype.prompt = function () {
    if (this.output && this.output.write && this._prompt) this.output.write(this._prompt);
  };
  Interface.prototype.write = function (data) {
    if (this.output && this.output.write) this.output.write(data);
  };
  Interface.prototype.question = function (query, cb) {
    var self = this;
    if (this.output && this.output.write && query !== undefined) {
      this.output.write(String(query));
    }
    if (this.closed) {
      if (typeof cb === 'function') queueMicrotask(cb);
      return;
    }
    if (this._queue.length) {
      var line = this._queue.shift();
      if (typeof cb === 'function') queueMicrotask(function () {
        cb(line);
      });
      return;
    }
    this._question = function (line) {
      if (typeof cb === 'function') cb(line);
      else self.emit('line', line);
    };
    if (this.input && this.input.resume) this.input.resume();
  };
  Interface.prototype.pause = function () {
    if (this.input && this.input.pause) this.input.pause();
    return this;
  };
  Interface.prototype.resume = function () {
    if (this.input && this.input.resume) this.input.resume();
    return this;
  };
  Interface.prototype.close = function () {
    if (this.closed) return;
    this.closed = true;
    var w = this._waiters;
    this._waiters = [];
    for (var i = 0; i < w.length; i++) w[i]({ value: undefined, done: true });
    this.emit('close');
  };
  Interface.prototype[Symbol.asyncIterator] = function () {
    var self = this;
    return {
      next: function () {
        if (self._queue.length) {
          return Promise.resolve({ value: self._queue.shift(), done: false });
        }
        if (self.closed) return Promise.resolve({ value: undefined, done: true });
        return new Promise(function (resolve) {
          self._waiters.push(resolve);
        });
      },
      return: function () {
        self.close();
        return Promise.resolve({ value: undefined, done: true });
      },
      throw: function (e) {
        self.close();
        return Promise.reject(e);
      },
      [Symbol.asyncIterator]: function () {
        return this;
      },
    };
  };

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
