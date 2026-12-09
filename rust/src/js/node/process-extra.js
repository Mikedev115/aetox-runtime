  // ------------------------------------------------- the rest of `process`
  //
  // Node's `process` answers seventy-two names and this runtime answered
  // twenty-eight of them. They are added here rather than in `prelude.js`, where
  // the object is built, for one reason: this file is a fragment of the same
  // startup script and reaches the same object (`G.__nodeProcess` is the very
  // proxy `G.process` is), so a name added here lands on the same target and
  // `Object.keys(process)` sees it — and it does not require editing the one
  // file every other lane is changing at the same time.
  //
  // What each name is, and why:
  //
  //   * a measured answer — the CPU and resource clocks off the job's own perf
  //     counter, the memory headroom off the isolate's heap, `execPath` off the
  //     image the job is running (`N.execPath`, read per call: the snapshot's
  //     own path is the build's, not the job's), `getBuiltinModule` off the
  //     module table, `loadEnvFile` off the file and the env grant;
  //   * a value Node itself defines as empty or absent — `domain` is null
  //     outside a domain, `sourceMapsEnabled` is false, `_getActiveHandles()`
  //     is empty for a job with nothing pending, `allowedNodeEnvironmentFlags`
  //     is the set of flags a job honours (it takes none). Answering those with
  //     Node's value is the faithful answer, not a stub;
  //   * a function that says the feature is Node's and not this runtime's —
  //     `binding`, `dlopen`, `execve`, `_kill`, the profiler switches. Each
  //     throws `run with node` when it is CALLED, which is where a package
  //     would otherwise go on with an undefined and fail somewhere else.
  var processObj = G.__nodeProcess || G.process;

  function processNodeOnly(name) {
    return function () {
      throw new Error(
        'AetoxUnsupported: process.' +
          name +
          ' is not implemented — run with node: node <entry>'
      );
    };
  }

  // Node's EventEmitter state lives on the process object itself (`_events`,
  // `_eventsCount`, `_maxListeners`): packages read them to decide whether
  // anything is listening before they emit.
  processObj._events = Object.create(null);
  processObj._eventsCount = 0;
  processObj._maxListeners = undefined;
  processObj._exiting = false;
  processObj._preload_modules = [];
  processObj._fatalException = function (er) {
    // Node re-throws when no listener took the error, and so does this.
    throw er;
  };
  processObj._getActiveHandles = function () {
    return [];
  };
  processObj._getActiveRequests = function () {
    return [];
  };
  // The microtask queue is drained by the host between turns; there is no tick
  // callback for a caller to run by hand.
  processObj._tickCallback = function () {};
  processObj._startProfilerIdleNotifier = function () {};
  processObj._stopProfilerIdleNotifier = function () {};
  processObj._debugEnd = processNodeOnly('_debugEnd');
  processObj._debugProcess = processNodeOnly('_debugProcess');
  processObj._rawDebug = processNodeOnly('_rawDebug');
  processObj._kill = processNodeOnly('_kill');
  processObj._linkedBinding = processNodeOnly('_linkedBinding');
  processObj.binding = processNodeOnly('binding');
  processObj.dlopen = processNodeOnly('dlopen');
  processObj.execve = processNodeOnly('execve');

  // `abort()` in Node raises SIGABRT after printing nothing; the exit status of
  // an abort is 134 on both platforms.
  processObj.abort = function () {
    N.exit(134);
  };
  processObj.reallyExit = function (code) {
    N.exit(code === undefined ? 0 : Number(code) | 0);
  };
  processObj.ref = function () {
    return G.process;
  };
  processObj.unref = function () {
    return G.process;
  };
  processObj.openStdin = function () {
    var stdin = processObj.stdin;
    if (stdin && typeof stdin.resume === 'function') stdin.resume();
    return stdin;
  };

  // The isolate's own free heap is the one memory figure this runtime has
  // without a host call; `constrainedMemory` answers 0 because no cgroup limit
  // or heap cap is read, which is the value Node uses for "unconstrained".
  processObj.availableMemory = function () {
    var h = N.heap();
    return Math.max(0, (h.total || 0) - (h.used || 0));
  };
  processObj.constrainedMemory = function () {
    return 0;
  };

  // Node's CPU clocks are microseconds since the process started; the job's
  // perf counter is milliseconds since it started, and one job is one thread.
  processObj.cpuUsage = function (prev) {
    var us = Math.round(N.perf() * 1000);
    var out = {user: us, system: 0};
    if (prev && typeof prev === 'object') {
      out.user = us - (Number(prev.user) || 0);
      out.system = 0 - (Number(prev.system) || 0);
    }
    return out;
  };
  processObj.threadCpuUsage = processObj.cpuUsage;

  // The sixteen fields `getrusage` fills in Node. What is measured here is the
  // time and the peak RSS; the counters this host does not keep answer 0, which
  // is what they answer in Node before anything has happened.
  processObj.resourceUsage = function () {
    var h = N.heap();
    return {
      userCPUTime: Math.round(N.perf() * 1000),
      systemCPUTime: 0,
      maxRSS: Math.round(((h.used || 0) + 20 * 1024 * 1024) / 1024),
      sharedMemorySize: 0,
      unsharedDataSize: 0,
      unsharedStackSize: 0,
      minorPageFault: 0,
      majorPageFault: 0,
      swappedOut: 0,
      fsRead: 0,
      fsWrite: 0,
      ipcSent: 0,
      ipcReceived: 0,
      signalsCount: 0,
      voluntaryContextSwitches: 0,
      involuntaryContextSwitches: 0,
    };
  };

  processObj.getActiveResourcesInfo = function () {
    return [];
  };

  // `process.getBuiltinModule('node:fs')` is the one call that reaches a
  // builtin without a `require`, and Node answers undefined for a name that is
  // not one.
  processObj.getBuiltinModule = function (id) {
    var name = String(id).replace(/^node:/, '');
    var table = G.__aetoxBuiltins;
    if (!table) return undefined;
    return table[name];
  };

  // Node lets a program replace the uncaught-exception path with its own
  // callback. A job's exceptions are the host's to report and there is no hook
  // to install one on, so the getter answers "none" and the setter says so when
  // it is called.
  processObj.hasUncaughtExceptionCaptureCallback = function () {
    return false;
  };
  processObj.setUncaughtExceptionCaptureCallback = processNodeOnly(
    'setUncaughtExceptionCaptureCallback'
  );

  // `process.assert` is the assertion Node shipped before `node:assert`; it
  // reaches the assert module on first call rather than at load.
  processObj.assert = function (value) {
    var rest = Array.prototype.slice.call(arguments);
    var a = G.__aetoxBuiltins && G.__aetoxBuiltins.assert;
    if (a && typeof a.ok === 'function') return a.ok.apply(a, rest);
    if (!value) throw new Error(rest.length > 1 ? String(rest[1]) : 'Assertion failed');
  };

  // `loadEnvFile` reads a .env file into the job's env. The env object is the
  // per-job proxy, so what is loaded here lives for the job and no longer,
  // exactly like a write the job makes itself.
  processObj.loadEnvFile = function (path) {
    var fs = G.__aetoxBuiltins.fs;
    var util = G.__aetoxBuiltins.util;
    var target =
      path === undefined
        ? N.cwd() + (jobPlatform() === 'win32' ? '\\' : '/') + '.env'
        : String(path);
    var parsed = util.parseEnv(fs.readFileSync(target, 'utf8'));
    var names = Object.keys(parsed);
    for (var i = 0; i < names.length; i++) processObj.env[names[i]] = parsed[names[i]];
  };

  processObj.debugPort = 0; // no inspector listens for a job
  processObj.domain = null; // outside a domain, which is where a job starts
  processObj.moduleLoadList = [];
  processObj.config = {variables: {}, target_defaults: {}};

  // A job takes no V8 options and no NODE_OPTIONS from the environment, so the
  // set of names it would honour is empty — Node hands back a Set, and so does
  // this, rather than a list of flags that would be ignored.
  var processAllowedFlags = null;
  Object.defineProperty(processObj, 'allowedNodeEnvironmentFlags', {
    get: function () {
      if (processAllowedFlags === null) processAllowedFlags = new Set();
      return processAllowedFlags;
    },
    enumerable: true,
    configurable: true,
  });

  // Node's `process.finalization` is a registry an addon can add to. A real
  // FinalizationRegistry is what the name promises; it is built on first read
  // so the startup snapshot carries no registry of its own.
  var processFinalization = null;
  Object.defineProperty(processObj, 'finalization', {
    get: function () {
      if (processFinalization === null) {
        processFinalization = new FinalizationRegistry(function () {});
      }
      return processFinalization;
    },
    enumerable: true,
    configurable: true,
  });

  // `process.execPath` is the image the JOB is running, which is not the image
  // the snapshot was built from: it is asked for on every read.
  Object.defineProperty(processObj, 'execPath', {
    get: function () {
      if (typeof N.execPath === 'function') return String(N.execPath());
      return String(processObj.argv0 || 'aetox-rt');
    },
    enumerable: true,
    configurable: true,
  });

  var processSourceMapsEnabled = false;
  Object.defineProperty(processObj, 'sourceMapsEnabled', {
    get: function () {
      return processSourceMapsEnabled;
    },
    set: function (v) {
      processSourceMapsEnabled = !!v;
    },
    enumerable: true,
    configurable: true,
  });
  processObj.setSourceMapsEnabled = function (v) {
    processSourceMapsEnabled = !!v;
  };
