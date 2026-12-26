  // ------------------------------------------------- builtin sub-paths
  // Four of Node's builtin names are not modules of their own: they are views
  // of a module already registered above, published under a second specifier.
  // `require('path/posix') === require('path').posix` holds in Node, and a
  // package that imports the sub-path compares them or patches one and expects
  // the other to see it — so these return the same objects rather than copies.
  //
  // This fragment loads after assert, dns and readline for that reason, and
  // before `registrations-final.js`.

  // `node:readline/promises` — the same interface as `node:readline` with
  // `question()` returning a promise. Everything that reads bytes (the line
  // splitting, 'line', the async iterator, close on end) is the callback
  // interface's own implementation, inherited here.
  var readlinePromisesBuilt = null;
  function readlinePromisesModule() {
    if (readlinePromisesBuilt !== null) return readlinePromisesBuilt;
    var base = G.__aetoxBuiltins.readline;
    function Interface(opts) {
      base.Interface.call(this, opts);
    }
    Object.setPrototypeOf(Interface.prototype, base.Interface.prototype);
    // `question()` here is the same question as the callback interface asks,
    // answered by the same line: only the shape of the answer differs
    // (`node:readline/promises` returns a promise). `for await` and 'line'
    // are inherited from `readline.Interface`, which reads the stream.
    Interface.prototype.question = function (query) {
      var self = this;
      return new Promise(function (resolve) {
        base.Interface.prototype.question.call(self, query, resolve);
      });
    };
    readlinePromisesBuilt = {
      Interface: Interface,
      // Node publishes its own low-level readline class under both names; here
      // the callback interface is that class.
      Readline: base.Interface,
      createInterface: function (opts) {
        return new Interface(opts);
      },
    };
    return readlinePromisesBuilt;
  }

  Object.defineProperty(G.__aetoxBuiltins, 'assert/strict', {
    configurable: true,
    enumerable: true,
    get: function () {
      return assertModule().strict;
    },
  });
  Object.defineProperty(G.__aetoxBuiltins, 'path/posix', {
    configurable: true,
    enumerable: true,
    get: function () {
      return G.__aetoxBuiltins.path.posix;
    },
  });
  Object.defineProperty(G.__aetoxBuiltins, 'path/win32', {
    configurable: true,
    enumerable: true,
    get: function () {
      return G.__aetoxBuiltins.path.win32;
    },
  });
  Object.defineProperty(G.__aetoxBuiltins, 'dns/promises', {
    configurable: true,
    enumerable: true,
    get: function () {
      return G.__aetoxBuiltins.dns.promises;
    },
  });
  Object.defineProperty(G.__aetoxBuiltins, 'readline/promises', {
    configurable: true,
    enumerable: true,
    get: readlinePromisesModule,
  });

  // `stream/web` is a module in Node and a set of globals here: the prelude
  // installs `ReadableStream`, `WritableStream`, `TransformStream` and the two
  // queuing strategies on the global object, and a package that imports the
  // module reaches for the same constructors. The view is built from what the
  // prelude actually defines, so a stream class this runtime does not ship is
  // absent from it rather than a stub that fails later with a different error.
  var streamWebBuilt = null;
  function streamWebModule() {
    if (streamWebBuilt !== null) return streamWebBuilt;
    var names = [
      'ReadableStream',
      'ReadableStreamDefaultReader',
      'ReadableStreamDefaultController',
      'ReadableStreamBYOBReader',
      'ReadableStreamBYOBRequest',
      'ReadableByteStreamController',
      'WritableStream',
      'WritableStreamDefaultWriter',
      'WritableStreamDefaultController',
      'TransformStream',
      'TransformStreamDefaultController',
      'ByteLengthQueuingStrategy',
      'CountQueuingStrategy',
      'TextEncoderStream',
      'TextDecoderStream',
      'CompressionStream',
      'DecompressionStream',
    ];
    var mod = {};
    for (var i = 0; i < names.length; i++) {
      if (typeof G[names[i]] === 'function') mod[names[i]] = G[names[i]];
    }
    streamWebBuilt = mod;
    return mod;
  }
  Object.defineProperty(G.__aetoxBuiltins, 'stream/web', {
    configurable: true,
    enumerable: true,
    get: streamWebModule,
  });
