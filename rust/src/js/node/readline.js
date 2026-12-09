  // --------------------------------------------------------------- readline
  // No job has a terminal to read from, so the interface never produces a
  // line; what matters is that a module graph that imports readline (vite and
  // the vite plugins do) gets the shape it expects and can finish loading.
  function Interface(opts) {
    EE.call(this);
    this.input = (opts && opts.input) || null;
    this.output = (opts && opts.output) || null;
    this.closed = false;
  }
  Object.setPrototypeOf(Interface.prototype, EE.prototype);
  Interface.prototype.setPrompt = function () {
    return this;
  };
  Interface.prototype.prompt = function () {};
  Interface.prototype.question = function (q, cb) {
    if (typeof cb === 'function') queueMicrotask(cb);
  };
  Interface.prototype.write = function (data) {
    if (this.output && this.output.write) this.output.write(data);
  };
  Interface.prototype.pause = function () {
    return this;
  };
  Interface.prototype.resume = function () {
    return this;
  };
  Interface.prototype.close = function () {
    if (this.closed) return;
    this.closed = true;
    this.emit('close');
  };
  Interface.prototype[Symbol.asyncIterator] = function () {
    return {
      next: function () {
        return Promise.resolve({value: undefined, done: true});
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

