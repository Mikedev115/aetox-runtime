  // --------------------------------------------------------------- module
  // `builtinModules` is what `module.isBuiltin` and every "is this a builtin?"
  // check in the wild read, so it is the runtime's own list of names, kept
  // beside the resolver's (`loader.rs::BUILTINS`) and updated with it.
  var builtinList = [
    'assert', 'assert/strict', 'async_hooks', 'buffer', 'child_process',
    'cluster', 'console', 'constants', 'crypto', 'dgram', 'diagnostics_channel',
    'dns', 'dns/promises', 'domain', 'events', 'fs', 'fs/promises', 'http',
    'http2', 'https', 'module', 'net', 'os', 'path', 'path/posix',
    'path/win32', 'perf_hooks', 'process', 'punycode', 'querystring',
    'readline', 'readline/promises', 'repl', 'stream', 'stream/consumers', 'stream/promises',
    'string_decoder', 'test', 'test/reporters', 'timers', 'timers/promises',
    'tls', 'tty', 'url', 'util', 'util/types', 'v8', 'vm', 'worker_threads',
    'zlib',
    // Not a Node builtin, but a name this runtime answers as one — the test API
    // a project's own tests import — and it was in the list before this change,
    // so it stays.
    'vitest',
  ];

  function createRequire(from) {
    var p = String(from);
    if (p.indexOf('file://') === 0) {
      p = G.__aetoxBuiltins.url.fileURLToPath(p);
    }
    var dir = p;
    // A filename is a path whose last segment names a file that exists; a
    // directory is what a caller wants when they pass a folder.
    var fs = G.__aetoxBuiltins.fs;
    if (!(fs.existsSync && fs.statSync && isDir(p))) {
      var cut = Math.max(dir.lastIndexOf('/'), dir.lastIndexOf('\\'));
      if (cut > 0) dir = dir.slice(0, cut);
    }
    return N.makeRequire(dir);
  }
  function isDir(p) {
    try {
      return G.__aetoxBuiltins.fs.statSync(p).isDirectory();
    } catch (e) {
      return false;
    }
  }

  function Module(id, parent) {
    this.id = id || '';
    this.path = id ? id.slice(0, Math.max(id.lastIndexOf('/'), id.lastIndexOf('\\'))) : '';
    this.exports = {};
    this.parent = parent || null;
    this.filename = this.id;
    this.loaded = false;
    this.children = [];
    this.paths = [];
  }
  Module.builtinModules = builtinList.slice();
  Module.isBuiltin = function (name) {
    return builtinList.indexOf(String(name).replace(/^node:/, '')) >= 0;
  };
  Module._cache = Object.create(null);
  Module.createRequire = createRequire;
  Module.syncBuiltinESMExports = function () {};
  Module.prototype.require = function (spec) {
    return N.makeRequire(this.path)(spec);
  };

  // ---- the `_`-prefixed resolver internals --------------------------------
  //
  // Node's own `module` object carries the pieces its loader is built from, and
  // the tools that patch resolution (ts-node, `require-in-the-middle`,
  // `pirates`, vite's CJS interop) call them through `Module._…`:
  // `_resolveFilename` to ask what a specifier resolves to, `_load` to run one,
  // `_nodeModulePaths` to find out where a package could be.
  //
  // Each is the resolver this runtime already has, reached through
  // `createRequire`, so a patched `_resolveFilename` and a plain `require`
  // cannot answer differently for the same specifier.

  var MODULE_SEP = jobPlatform() === 'win32' ? '\\' : '/';

  function moduleParentPath(parent) {
    var from =
      (parent && (parent.filename || parent.id)) ||
      G.process.cwd() + MODULE_SEP + 'x.js';
    return String(from);
  }

  function moduleNodePaths(from) {
    var p = String(from || '').replace(/[\\/]+$/, '');
    var out = [];
    for (;;) {
      if (!/(^|[\\/])node_modules$/.test(p)) out.push(p + MODULE_SEP + 'node_modules');
      // A Windows path stops at the drive root: `D:\node_modules` is the last
      // candidate Node offers, not `D:\..\node_modules`, so the root is joined
      // and the walk ends there.
      if (/^[A-Za-z]:$/.test(p)) {
        out.push(p + MODULE_SEP + 'node_modules');
        break;
      }
      var cut = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'));
      if (cut < 0) break;
      if (cut === 0) {
        out.push(MODULE_SEP + 'node_modules');
        break;
      }
      p = p.slice(0, cut);
    }
    return out;
  }

  function moduleResolveFilename(request, parent, isMain, options) {
    return createRequire(moduleParentPath(parent)).resolve(String(request));
  }

  function moduleFindPath(request, paths) {
    var list = Array.isArray(paths) ? paths : [];
    for (var i = 0; i < list.length; i++) {
      try {
        return createRequire(String(list[i]).replace(/[\\/]+$/, '') + MODULE_SEP + 'x.js').resolve(
          String(request)
        );
      } catch (e) {
        /* the next path is the next candidate */
      }
    }
    // Node answers `false` here, not "Cannot find module".
    return false;
  }

  function moduleLoad(request, parent, isMain) {
    var filename = moduleResolveFilename(request, parent, isMain);
    var hit = Module._cache[filename];
    if (hit) return hit.exports;
    var m = new Module(filename, parent || null);
    m.filename = filename;
    m.paths = moduleNodePaths(filename);
    Module._cache[filename] = m;
    try {
      m.exports = createRequire(filename)(filename);
      m.loaded = true;
    } catch (e) {
      delete Module._cache[filename];
      throw e;
    }
    return m.exports;
  }

  // Node's answer here is two-shaped: a relative specifier answers `['.']` and
  // anything else answers the *global* folders, which are the ones outside the
  // project that a bare specifier could still come from. A job has none, so the
  // second shape is the empty list — the same shape, truthfully empty.
  function moduleResolveLookupPaths(request, parent) {
    var spec = String(request);
    var isRel = spec.startsWith('./') || spec.startsWith('../') || spec === '.' || spec === '..';
    if (isRel) return ['.'];
    return moduleMod.globalPaths.slice();
  }

  // `module.findPackageJSON(specifier, base)` — the package.json that governs a
  // path. The walk is the filesystem's, not the resolver's: a bare specifier
  // needs its `base`, which is how Node documents it too.
  function moduleFindPackageJSON(specifier, base) {
    var fs = G.__aetoxBuiltins.fs;
    function toPath(v) {
      var s = String(v);
      if (s.indexOf('file://') === 0) s = G.__aetoxBuiltins.url.fileURLToPath(s);
      return s;
    }
    var start;
    if (base !== undefined) start = toPath(base);
    else if (specifier !== undefined && specifier !== null && String(specifier) !== '') {
      start = toPath(specifier);
    } else return undefined;
    var p = start;
    try {
      if (fs.statSync(p).isFile()) {
        p = p.slice(0, Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\')));
      }
    } catch (e) {
      /* a path that is not there is walked as a directory name */
    }
    for (;;) {
      var candidate = p + MODULE_SEP + 'package.json';
      try {
        if (fs.existsSync(candidate)) return candidate;
      } catch (e) {
        /* a directory that cannot be read holds no package.json */
      }
      var cut = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'));
      if (cut <= 0) return undefined;
      p = p.slice(0, cut);
      if (/^[A-Za-z]:$/.test(p)) {
        var rooted = p + MODULE_SEP + 'package.json';
        try {
          return fs.existsSync(rooted) ? rooted : undefined;
        } catch (e) {
          return undefined;
        }
      }
    }
  }

  // ---- source-map and cache switches --------------------------------------
  //
  // Neither a source-map directory nor a V8 compile cache is kept by this
  // runtime, so what these report is the state of a switch that is off: the
  // shape Node documents, with the truthful values.
  var moduleSourceMaps = {enabled: false, nodeModules: false, generatedCode: false};

  function moduleGetSourceMapsSupport() {
    return {
      enabled: moduleSourceMaps.enabled,
      nodeModules: moduleSourceMaps.nodeModules,
      generatedCode: moduleSourceMaps.generatedCode,
    };
  }

  function moduleSetSourceMapsSupport(enabled, options) {
    if (typeof enabled !== 'boolean') {
      throw new TypeError('The "enabled" argument must be of type boolean');
    }
    var o = options || {};
    moduleSourceMaps.enabled = enabled;
    moduleSourceMaps.nodeModules = !!o.nodeModules;
    moduleSourceMaps.generatedCode = !!o.generatedCode;
  }

  function moduleEnableCompileCache() {
    // Node's compile cache is V8 code cache for the modules it compiled. This
    // runtime compiles a job's modules from source each time and keeps no
    // cache across jobs, so the status is Node's own "disabled" — 3 in
    // `module.constants.compileCacheStatus` — and the message says why.
    return {
      status: 3,
      message:
        'compile cache is not supported by aetox-rt — run with node: node <entry>',
    };
  }

  // The four things a loader hook needs and this runtime cannot give: an ESM
  // loader URL to register, a hooks object to chain resolution through, the
  // main module to run by hand, and a TypeScript stripper. Each is a function
  // that says so when it is called, rather than a name that answers undefined.
  function moduleUnsupported(name) {
    return function () {
      throw new Error(
        'AetoxUnsupported: module.' +
          name +
          ' is not implemented — run with node: node <entry>'
      );
    };
  }

  // Runs text as a CommonJS file would run (`require-from-string` and its like).
  Module.prototype._compile = function (content, filename) {
    var file = String(filename || '');
    var cut = Math.max(file.lastIndexOf('/'), file.lastIndexOf('\\'));
    var dir = cut < 0 ? '.' : file.slice(0, cut);
    var text = String(content).replace(/^#!.*/, '');
    var run = G.__aetoxBuiltins.vm.compileFunction(text, ['exports', 'require', 'module', '__filename', '__dirname'], { filename: file });
    var require = createRequire(cut < 0 ? G.process.cwd() + MODULE_SEP + 'x.js' : file);
    return run.call(this.exports, this.exports, require, this, file, dir);
  };

  // The module is the class itself, as in Node: `new (require('module'))(id)`.
  var moduleMod = Object.assign(Module, {
    Module: Module,
    builtinModules: builtinList.slice(),
    isBuiltin: Module.isBuiltin,
    createRequire: createRequire,
    syncBuiltinESMExports: Module.syncBuiltinESMExports,
    findSourceMap: function () {
      return undefined;
    },
    SourceMap: function SourceMap() {},
    // The loader internals, as above.
    _cache: Module._cache,
    _extensions: {
      '.js': function (m, filename) {
        m._compile(G.__aetoxBuiltins.fs.readFileSync(filename, 'utf8'), filename);
      },
      '.json': function (m, filename) {
        m.exports = JSON.parse(G.__aetoxBuiltins.fs.readFileSync(filename, 'utf8').replace(/^\ufeff/, ''));
      },
      '.node': function (m, filename) {
        m.exports = createRequire(filename)(filename);
      },
    },
    _pathCache: Object.create(null),
    _debug: function () {},
    _initPaths: function () {},
    _preloadModules: function () {},
    _nodeModulePaths: moduleNodePaths,
    _resolveFilename: moduleResolveFilename,
    _resolveLookupPaths: moduleResolveLookupPaths,
    _findPath: moduleFindPath,
    _load: moduleLoad,
    globalPaths: [],
    constants: {
      compileCacheStatus: {
        FAILED: 0,
        ENABLED: 1,
        ALREADY_ENABLED: 2,
        DISABLED: 3,
      },
    },
    findPackageJSON: moduleFindPackageJSON,
    getSourceMapsSupport: moduleGetSourceMapsSupport,
    setSourceMapsSupport: moduleSetSourceMapsSupport,
    enableCompileCache: moduleEnableCompileCache,
    // Node answers `undefined` here until a cache is enabled, which is the
    // state this runtime is permanently in.
    getCompileCacheDir: function () {
      return undefined;
    },
    flushCompileCache: function () {},
    register: moduleUnsupported('register'),
    registerHooks: moduleUnsupported('registerHooks'),
    runMain: moduleUnsupported('runMain'),
    stripTypeScriptTypes: moduleUnsupported('stripTypeScriptTypes'),
  });
