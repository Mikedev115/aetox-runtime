  // ---------------------------------------------------------------- console
  // `log` and its kin go straight to the host's lines (prelude.js). What keeps a
  // state or draws (`group`, `time`, `count`, `table` ...) is Node's own Console
  // (`js/node-lib/`), made when first asked for, over the same lines.
  var consoleWhole = null;
  function lineStream(print) {
    return {
      write: function (text) {
        G.__aetoxLine(print, text.charAt(text.length - 1) === '\n' ? text.slice(0, -1) : text);
        return true;
      },
      on: function () {
        return this;
      },
      once: function () {
        return this;
      },
      removeListener: function () {
        return this;
      },
      listenerCount: function () {
        return 0;
      },
    };
  }
  function wholeConsole() {
    if (!consoleWhole) {
      var Console = nodeRequire('internal/console/constructor').Console;
      consoleWhole = new Console({ stdout: lineStream(N.print), stderr: lineStream(N.eprint) });
    }
    return consoleWhole;
  }
  (function () {
    var plain = {};
    ['log', 'info', 'debug', 'warn', 'error'].forEach(function (name) {
      plain[name] = G.console[name];
    });
    [
      'assert', 'clear', 'count', 'countReset', 'dir', 'dirxml', 'group', 'groupCollapsed', 'groupEnd', 'table', 'time', 'timeEnd',
      'timeLog', 'trace',
    ].forEach(function (name) {
      G.console[name] = {
        [name]: function () {
          var whole = wholeConsole();
          var out = whole[name].apply(whole, arguments);
          // Inside a group every line is moved in.
          if (name === 'group' || name === 'groupCollapsed') Object.assign(G.console, inGroup);
          return out;
        },
      }[name];
    });
    var inGroup = {};
    Object.keys(plain).forEach(function (name) {
      inGroup[name] = {
        [name]: function () {
          var whole = wholeConsole();
          return whole[name].apply(whole, arguments);
        },
      }[name];
    });
    // For the inspector, and there is none.
    ['profile', 'profileEnd', 'timeStamp'].forEach(function (name) {
      G.console[name] = function () {};
    });
    G.console.createTask = function () {
      return {
        run: function (fn) {
          return fn();
        },
      };
    };
    G.console.context = function () {
      return new (nodeRequire('internal/console/constructor').Console)(G.process.stdout, G.process.stderr);
    };
    Object.defineProperty(G.console, 'Console', {
      configurable: true,
      enumerable: true,
      get: function () {
        return nodeRequire('internal/console/constructor').Console;
      },
    });
    Object.defineProperty(G.console, 'console', { configurable: true, get: function () { return G.console; } });
  })();
  // `require('node:console')` is the global console, as in Node.
  function consoleModule() {
    return G.console;
  }

  Object.defineProperty(G.__aetoxBuiltins, 'v8', {
    configurable: true,
    enumerable: true,
    get: v8Module,
  });
  Object.defineProperty(G.__aetoxBuiltins, 'console', {
    configurable: true,
    enumerable: true,
    get: consoleModule,
  });
