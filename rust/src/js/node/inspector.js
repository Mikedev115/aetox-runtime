  // ------------------------------------------------------------- inspector
  // `node:inspector` is a client for the V8 inspector protocol, and this host
  // runs no inspector: there is no debugger port to connect to, no session to
  // post CDP messages into, and no CPU profile to hand back. A file that
  // imports it at module scope (a private, opt-in profiling path is the usual
  // shape) must still load, so the module exists — but every entry point that
  // would need the protocol throws, naming itself and this host. An empty
  // profile returned by a stub would be a measurement somebody acts on, which
  // is worse than a load failure: the one thing this must not do is answer a
  // number that was never measured.
  var inspectorUnavailable = function (what) {
    var e = new Error(
      'node:inspector: ' + what + ' is not available in aetox-rt — this host runs no V8 inspector session',
    );
    e.code = 'ERR_AETOX_INSPECTOR_UNAVAILABLE';
    return e;
  };
  function InspectorSession() {}
  InspectorSession.prototype.connect = function () {
    throw inspectorUnavailable('Session.connect()');
  };
  InspectorSession.prototype.connectToMainThread = function () {
    throw inspectorUnavailable('Session.connectToMainThread()');
  };
  InspectorSession.prototype.disconnect = function () {
    throw inspectorUnavailable('Session.disconnect()');
  };
  InspectorSession.prototype.post = function () {
    throw inspectorUnavailable('Session.post()');
  };
  var inspectorConsole = {};
  (function () {
    var names = ['log', 'info', 'warn', 'error', 'dir', 'table', 'group', 'groupEnd', 'time', 'timeEnd', 'trace', 'profile', 'profileEnd'];
    for (var i = 0; i < names.length; i++) {
      (function (name) {
        inspectorConsole[name] = function () {
          throw inspectorUnavailable('console.' + name + '()');
        };
      })(names[i]);
    }
    inspectorConsole.assert = function () {
      throw inspectorUnavailable('console.assert()');
    };
  })();
  // `url()` is the one call that answers instead of throwing: Node answers
  // `undefined` when no inspector is listening, and none ever is here.
  var inspectorModule = {
    Session: InspectorSession,
    console: inspectorConsole,
    open: function () {
      throw inspectorUnavailable('open()');
    },
    close: function () {
      throw inspectorUnavailable('close()');
    },
    url: function () {
      return undefined;
    },
    waitForDebugger: function () {
      throw inspectorUnavailable('waitForDebugger()');
    },
  };
  G.__aetoxBuiltins.inspector = inspectorModule;
  // The promises variant is the same session with promise-returning members;
  // under a host with no protocol the members throw before their shape matters,
  // so it publishes the same class rather than a copy that could drift.
  G.__aetoxBuiltins['inspector/promises'] = { Session: InspectorSession };
