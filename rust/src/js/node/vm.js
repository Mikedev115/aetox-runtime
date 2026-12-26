  // -------------------------------------------------------------------- vm
  // `vm.runInThisContext` is one eval in the job's single realm, which is
  // exactly what it is in Node. `createContext` is not: a second realm needs a
  // second V8 context, and this runtime gives a job one. It says so on use
  // rather than handing back a sandbox that shares every global and quietly
  // runs the code somewhere else than the caller asked.
  var vmBuilt = null;
  function vmModule() {
    if (vmBuilt === null) built('vm', (vmBuilt = makeVm()));
    return vmBuilt;
  }
  function makeVm() {
    var N = G.__aetox;
    var ids = new WeakMap();
    // jsdom 29 asks for a context it owns: Node's DONT_CONTEXTIFY makes
    // createContext hand back the real global object instead of a sandbox.
    var DONT_CONTEXTIFY = {};
    function no() {
      throw new Error(
        'AetoxUnsupported: vm.Module needs --experimental-vm-modules in Node and a module carrier here'
      );
    }
    function createContext(sandbox) {
      if (sandbox === DONT_CONTEXTIFY) {
        var pair = N.vmContextRaw();
        ids.set(pair[0], pair[1]);
        return pair[0];
      }
      var box = sandbox === undefined || sandbox === null ? {} : sandbox;
      if (typeof box !== 'object' && typeof box !== 'function') {
        throw new TypeError('The "sandbox" argument must be an object');
      }
      ids.set(box, N.vmContextNew(box));
      return box;
    }
    function idOf(ctx) {
      var id = ctx !== null && typeof ctx === 'object' ? ids.get(ctx) : undefined;
      if (id === undefined) {
        throw new TypeError('The "contextifiedObject" argument must be a vm.Context');
      }
      return id;
    }
    function fileOf(opts, fallback) {
      return (opts && opts.filename) || fallback || 'evalmachine.<anonymous>';
    }
    function runInContext(code, ctx, opts) {
      return N.vmRunInContext(idOf(ctx), String(code), fileOf(opts));
    }
    function runInThisContext(code, opts) {
      return N.vmRunHere(String(code), fileOf(opts));
    }
    function runInNewContext(code, sandbox, opts) {
      return runInContext(code, createContext(sandbox), opts);
    }
    function Script(code, opts) {
      if (!(this instanceof Script)) {
        return new Script(code, opts);
      }
      this._code = String(code);
      this._file = fileOf(opts);
    }
    Script.prototype.runInContext = function (ctx, opts) {
      return N.vmRunInContext(idOf(ctx), this._code, fileOf(opts, this._file));
    };
    Script.prototype.runInNewContext = function (sandbox, opts) {
      return N.vmRunInContext(idOf(createContext(sandbox)), this._code, fileOf(opts, this._file));
    };
    Script.prototype.runInThisContext = function (opts) {
      return N.vmRunHere(this._code, fileOf(opts, this._file));
    };
    Script.prototype.createCachedData = function () {
      return G.Buffer.alloc(0);
    };
    return {
      runInThisContext: runInThisContext,
      runInNewContext: runInNewContext,
      runInContext: runInContext,
      createContext: createContext,
      isContext: function (v) {
        return v !== null && typeof v === 'object' && ids.has(v);
      },
      compileFunction: function (code, params, opts) {
        // On one line with the head, so that a line number stays the text's own.
        var head = '(function (' + (params || []).join(', ') + ') {';
        return N.vmRunHere(head + String(code) + '\n})', fileOf(opts));
      },
      Script: Script,
      Module: no,
      SourceTextModule: no,
      SyntheticModule: no,
      measureMemory: function () {
        return Promise.resolve({total: {}, current: {}, other: {}});
      },
      constants: {
        USE_MAIN_CONTEXT_DEFAULT_LOADER: 0,
        DONT_CONTEXTIFY: DONT_CONTEXTIFY,
      },
    };
  }
  Object.defineProperty(G.__aetoxBuiltins, 'vm', {
    configurable: true,
    enumerable: true,
    get: vmModule,
  });

