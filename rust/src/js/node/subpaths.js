  // ------------------------------------------------- builtin sub-paths
  // Four of Node's builtin names are not modules of their own: they are views
  // of a module already registered above, published under a second specifier.
  // `require('path/posix') === require('path').posix` holds in Node, and a
  // package that imports the sub-path compares them or patches one and expects
  // the other to see it — so these return the same objects rather than copies.
  //
  // This fragment loads after assert, dns and readline for that reason, and
  // before `registrations-final.js`.

  // `node:assert/strict` is the assertion set with every comparison strict.
  // Node's own `assert.strict` is that object; this runtime's `assert.strict`
  // is the loose module itself (`assert.deepEqual` already means the strict
  // one), so the four loose names are remapped here rather than inherited.
  var assertStrictBuilt = null;
  function assertStrictModule() {
    if (assertStrictBuilt !== null) return assertStrictBuilt;
    var base = G.__aetoxBuiltins.assert;
    var out = {};
    var keys = Object.keys(base);
    for (var i = 0; i < keys.length; i++) out[keys[i]] = base[keys[i]];
    if (base.strictEqual) out.equal = base.strictEqual;
    if (base.deepStrictEqual) out.deepEqual = base.deepStrictEqual;
    if (base.notStrictEqual) out.notEqual = base.notStrictEqual;
    if (base.notDeepStrictEqual) out.notDeepEqual = base.notDeepStrictEqual;
    // Node's `assert.strict.strict` is itself, which is how a module written
    // against either spelling finds the strict API from the other.
    out.strict = out;
    assertStrictBuilt = out;
    return out;
  }

  // `node:readline/promises` — the same interface with `question()` returning a
  // promise and an async line iterator. A job has no terminal to read, so a
  // question resolves with no line, exactly as the callback interface calls
  // back with none.
  var readlinePromisesBuilt = null;
  function readlinePromisesModule() {
    if (readlinePromisesBuilt !== null) return readlinePromisesBuilt;
    var base = G.__aetoxBuiltins.readline;
    function Interface(opts) {
      base.Interface.call(this, opts);
    }
    Object.setPrototypeOf(Interface.prototype, base.Interface.prototype);
    Interface.prototype.question = function () {
      return new Promise(function (resolve) {
        queueMicrotask(function () {
          resolve(undefined);
        });
      });
    };
    Interface.prototype[Symbol.asyncIterator] = function () {
      return {
        next: function () {
          // Nothing is ever read from a terminal here, so the iterator ends
          // at once rather than hanging a job that awaits it.
          return Promise.resolve({value: undefined, done: true});
        },
        return: function () {
          return Promise.resolve({value: undefined, done: true});
        },
        [Symbol.asyncIterator]: function () {
          return this;
        },
      };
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
    get: assertStrictModule,
  });
  // Node's two path implementations point at each other (`path.posix.win32`
  // and `path.win32.posix`), which is how a module written against one flavour
  // reaches the other without a second import. The pair this runtime built had
  // only one of the two links, so the missing one is added here — on the same
  // objects, additively.
  (function linkPathFlavours() {
    var p = G.__aetoxBuiltins.path;
    if (p && p.posix && p.win32) {
      if (!p.posix.win32) p.posix.win32 = p.win32;
      if (!p.win32.posix) p.win32.posix = p.posix;
    }
  })();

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
