  // -------------------------------------------------------------------- os
  // The machine's facts come from one native call (`N.osInfo`, native.rs):
  // env vars alone cannot tell free memory or CPU count, and a subprocess per
  // question would cost more than the job it answers for.
  var osCache = null;
  function osInfo() {
    if (osCache === null) {
      try {
        osCache = JSON.parse(N.osInfo());
      } catch (e) {
        osCache = {};
      }
    }
    return osCache;
  }
  var os = {
    constants: {
      signals: {
        SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGTRAP: 5, SIGABRT: 6,
        SIGBUS: 7, SIGFPE: 8, SIGKILL: 9, SIGUSR1: 10, SIGSEGV: 11, SIGUSR2: 12,
        SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15,
      },
      errno: {},
      priority: {PRIORITY_LOW: 19, PRIORITY_BELOW_NORMAL: 10, PRIORITY_NORMAL: 0, PRIORITY_ABOVE_NORMAL: -7, PRIORITY_HIGH: -14, PRIORITY_HIGHEST: -20},
    },
    arch: function () {
      return osInfo().arch || 'x64';
    },
    platform: function () {
      return jobPlatform();
    },
    type: function () {
      return osInfo().type || (jobPlatform() === 'win32' ? 'Windows_NT' : 'Linux');
    },
    release: function () {
      return osInfo().release || '';
    },
    version: function () {
      return osInfo().version || '';
    },
    machine: function () {
      return osInfo().machine || osInfo().arch || '';
    },
    hostname: function () {
      return osInfo().hostname || 'localhost';
    },
    homedir: function () {
      return osInfo().homedir || '/';
    },
    tmpdir: function () {
      return osInfo().tmpdir || '/tmp';
    },
    endianness: function () {
      return osInfo().endianness || 'LE';
    },
    cpus: function () {
      var n = osInfo().cpus || 1;
      var model = osInfo().cpuModel || 'unknown';
      var out = [];
      for (var i = 0; i < n; i++) {
        out.push({
          model: model,
          speed: 0,
          times: {user: 0, nice: 0, sys: 0, idle: 0, irq: 0},
        });
      }
      return out;
    },
    availableParallelism: function () {
      return osInfo().cpus || 1;
    },
    totalmem: function () {
      return osInfo().totalmem || 0;
    },
    freemem: function () {
      return osInfo().freemem || 0;
    },
    uptime: function () {
      return osInfo().uptime || 0;
    },
    loadavg: function () {
      return osInfo().loadavg || [0, 0, 0];
    },
    userInfo: function () {
      return {
        uid: -1,
        gid: -1,
        username: osInfo().username || 'aetox',
        homedir: osInfo().homedir || '/',
        shell: null,
      };
    },
    // No socket table is exposed to the host, so the honest answer is an empty
    // one: a package that enumerates interfaces to bind to falls back, where a
    // fabricated lo0 would make it bind somewhere that cannot accept.
    networkInterfaces: function () {
      return {};
    },
  };
  // EOL and devNull are platform facts, but they are still answers to an
  // access rather than load-time values, so that loading this file needs
  // nothing from the bridge. Both are enumerable, as Node's are.
  Object.defineProperty(os, 'EOL', {
    enumerable: true,
    configurable: true,
    get: function () {
      return jobPlatform() === 'win32' ? '\r\n' : '\n';
    },
  });
  Object.defineProperty(os, 'devNull', {
    enumerable: true,
    configurable: true,
    get: function () {
      return jobPlatform() === 'win32' ? '\\\\.\\nul' : '/dev/null';
    },
  });

