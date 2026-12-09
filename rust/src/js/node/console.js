  // ---------------------------------------------------------------- console
  // `require('node:console')` is the global console: Node hands out the same
  // function objects the global object carries, so a package that takes one and
  // a page that uses the other write to the same stream in the same shape.
  //
  // The global console here was missing eight of Node's twenty-five names.
  // Every one of them is terminal control or inspector work — `clear` writes an
  // ANSI erase, `profile`/`profileEnd` drive the inspector, `timeStamp` records
  // a performance mark — and a job has neither a terminal to control nor an
  // inspector to drive, so each exists and does nothing. That is what Node's
  // own does when its stream is not a TTY, which is the case here.
  var consoleBuilt = null;

  var consoleFills = {
    // No TTY, so nothing to erase — Node's clear() is the same no-op then.
    clear: function () {},
    // `count` keeps no state in this runtime, so there is no counter to reset.
    countReset: function () {},
    // The collapsed group prints its label like `group`; the fold is the
    // terminal's business and there is no terminal.
    groupCollapsed: function () {
      return G.console.group.apply(G.console, arguments);
    },
    // `dirxml` is `log` for XML trees in Node's documentation; the formatter is
    // the same one.
    dirxml: function () {
      return G.console.log.apply(G.console, arguments);
    },
    profile: function () {},
    profileEnd: function () {},
    // `timeLog` prints an elapsed line where `time`/`timeEnd` bracket; with no
    // clock kept there is nothing elapsed to print.
    timeLog: function () {},
    timeStamp: function () {},
  };
  for (var consoleFillName in consoleFills) {
    if (typeof G.console[consoleFillName] !== 'function') {
      G.console[consoleFillName] = consoleFills[consoleFillName];
    }
  }

  // Every name Node's `node:console` exports, in its order. `Console` and
  // `createTask` are classes, `context` is the console object itself, and the
  // rest are the global console's methods.
  var CONSOLE_METHODS = [
    'assert', 'clear', 'count', 'countReset', 'debug', 'dir', 'dirxml', 'error',
    'group', 'groupCollapsed', 'groupEnd', 'info', 'log', 'profile', 'profileEnd',
    'table', 'time', 'timeEnd', 'timeLog', 'timeStamp', 'trace', 'warn',
  ];

  function consoleModule() {
    if (consoleBuilt !== null) return consoleBuilt;
    consoleBuilt = makeConsole();
    return consoleBuilt;
  }

  function makeConsole() {
    // A Console writes to its own streams in Node. This one delegates to the
    // global console, which is what the module's methods are too: the two
    // cannot disagree about ordering or formatting, and a job's only streams
    // are the global ones anyway.
    function Console(stdout, stderr) {
      this._stdout = stdout;
      this._stderr = stderr;
      this._name = undefined;
    }
    for (var i = 0; i < CONSOLE_METHODS.length; i++) {
      (function (name) {
        Console.prototype[name] = function () {
          return G.console[name].apply(G.console, arguments);
        };
      })(CONSOLE_METHODS[i]);
    }

    var mod = {
      Console: Console,
      // Node's `context` is a bound function that builds a Console on the same
      // streams the global one writes to; the shape (a function of one argument
      // returning a Console) is what a caller uses it for.
      context: function context(name) {
        var c = new Console(G.process.stdout, G.process.stderr);
        c._name = name;
        return c;
      },
      // A task is a console bound to a name, for grouping async work. Nothing
      // is captured about the task here, so `run` calls through.
      createTask: function (name) {
        return {
          run: function (fn) {
            return fn();
          },
        };
      },
      // Kept from the first version of this module: `require('node:console')
      // .console` is the global object, which some shims read by that name.
      console: G.console,
    };
    for (var j = 0; j < CONSOLE_METHODS.length; j++) {
      mod[CONSOLE_METHODS[j]] = G.console[CONSOLE_METHODS[j]];
    }
    return mod;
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
