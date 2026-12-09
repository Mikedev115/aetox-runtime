  // ---- MessageChannel ----------------------------------------------------
  // A port pair inside one isolate: `postMessage` hands the message to the
  // peer as a 'message' event on the next microtask, which is what
  // `undici`'s WebSocket transport and `structuredClone`-carrying callers
  // need of it. Nothing here crosses a thread.
  function MessagePort() {
    this._peer = null;
    this._listeners = [];
    this.onmessage = null;
    this.onmessageerror = null;
  }
  MessagePort.prototype.postMessage = function (data) {
    var peer = this._peer;
    if (!peer) return;
    queueMicrotask(function () {
      var ev = {data: data, type: 'message', target: peer};
      if (peer.onmessage) peer.onmessage(ev);
      for (var i = 0; i < peer._listeners.length; i++) peer._listeners[i].call(peer, ev);
    });
  };
  MessagePort.prototype.addEventListener = function (type, fn) {
    if (type === 'message') this._listeners.push(fn);
  };
  MessagePort.prototype.removeEventListener = function (type, fn) {
    this._listeners = this._listeners.filter(function (f) {
      return f !== fn;
    });
  };
  MessagePort.prototype.start = function () {};
  MessagePort.prototype.close = function () {
    this._peer = null;
    this._listeners = [];
  };
  MessagePort.prototype.ref = function () {
    return this;
  };
  MessagePort.prototype.unref = function () {
    return this;
  };
  function MessageChannel() {
    if (!(this instanceof MessageChannel)) return new MessageChannel();
    this.port1 = new MessagePort();
    this.port2 = new MessagePort();
    this.port1._peer = this.port2;
    this.port2._peer = this.port1;
  }
  G.MessagePort = G.MessagePort || MessagePort;
  G.MessageChannel = G.MessageChannel || MessageChannel;

  G.ReadableStream = G.ReadableStream || ReadableStream;
  G.WritableStream = G.WritableStream || WritableStream;
  G.TransformStream = G.TransformStream || TransformStream;
  G.CountQueuingStrategy = G.CountQueuingStrategy || CountQueuingStrategy;
  G.ByteLengthQueuingStrategy = G.ByteLengthQueuingStrategy || ByteLengthQueuingStrategy;
  G.ReadableStreamDefaultReader = G.ReadableStreamDefaultReader || ReadableStreamDefaultReader;
  G.WritableStreamDefaultWriter = G.WritableStreamDefaultWriter || WritableStreamDefaultWriter;

