  // ------------------------------------------------------------------ repl
  //
  // `node:repl` is three parts: a line reader (readline's `Interface`, which
  // this runtime already has — a second reader would disagree with the first),
  // an evaluator that runs each line in a context object, and `Recoverable`, an
  // error that means "not finished — read another line". Node's own file adds a
  // terminal UI on top (previews, completion, history keys, colours); the
  // contract a *program* uses is those three, and this fragment is those.
  //
  // It deliberately does not do: tab completion, incremental previews,
  // `NODE_REPL_HISTORY` navigation, `.editor`, colourised output, and
  // top-level `await`. Each is terminal UI or wants a module parser this
  // runtime does not hand to script; line in, answer out, is complete without
  // them, and COMPAT says so rather than a caller discovering it.
  // `vm` is reached through its factory when a REPL evaluates, not read here:
  // reading `__aetoxBuiltins.vm` at load would build the module inside the
  // startup snapshot for every job, REPL or not.

  var REPL_MODE_SLOPPY = Symbol('repl-sloppy');
  var REPL_MODE_STRICT = Symbol('repl-strict');

  // Node's class exactly: an `Error` that is a `SyntaxError` and carries the
  // error that caused the recovery. `catch (e) { if (e instanceof
  // repl.Recoverable) }` inside a custom `eval` is how "incomplete, read
  // another line" is said, so the prototype chain is the API.
  function Recoverable(err) {
    this.err = err;
  }
  Object.setPrototypeOf(Recoverable.prototype, SyntaxError.prototype);
  Object.setPrototypeOf(Recoverable, SyntaxError);
  Recoverable.prototype.constructor = Recoverable;

  // What a REPL's own scope starts with. Node builds its context as a proxy
  // over the real global; `vm` here copies own properties into the realm, so
  // the list is written out. A name not here is undefined inside the REPL
  // rather than borrowed through a prototype from the caller's realm, which is
  // what `useGlobal: false` is supposed to mean.
  var replGlobalNames = [
    'process', 'console', 'Buffer', 'setTimeout', 'setInterval', 'setImmediate',
    'clearTimeout', 'clearInterval', 'clearImmediate', 'queueMicrotask',
    'structuredClone', 'URL', 'URLSearchParams', 'TextEncoder', 'TextDecoder',
    'AbortController', 'AbortSignal', 'Event', 'EventTarget', 'Blob',
    'atob', 'btoa', 'crypto', 'performance', 'fetch', 'Headers', 'Request',
    'Response', 'FormData', 'MessageChannel', 'MessagePort',
  ];

  function replQuoteString(s) {
    var out = "'";
    for (var i = 0; i < s.length; i++) {
      var c = s.charAt(i);
      if (c === "'") out += "\\'";
      else if (c === '\\') out += '\\\\';
      else if (c === '\n') out += '\\n';
      else if (c === '\r') out += '\\r';
      else if (c === '\t') out += '\\t';
      else out += c;
    }
    return out + "'";
  }

  // Node's default writer, which is also the module's `writer` export:
  // `util.inspect` for everything except a string, which the REPL shows quoted
  // (`'tacos'`) because that is how the value would have been typed.
  function replWriter(value) {
    if (typeof value === 'string') return replQuoteString(value);
    return util.inspect(value);
  }

  function replContext(useGlobal) {
    if (useGlobal) return globalThis;
    var sandbox = {};
    for (var i = 0; i < replGlobalNames.length; i++) {
      var name = replGlobalNames[i];
      if (name in globalThis) sandbox[name] = globalThis[name];
    }
    // `require('./x')` in a REPL resolves from the working directory — never
    // from this fragment's file, which is inside the runtime itself.
    try {
      var modules = G.__aetoxBuiltins.module;
      if (modules && typeof modules.createRequire === 'function') {
        sandbox.require = modules.createRequire(process.cwd() + '/[repl]');
      }
    } catch (e) {}
    var ctx = vmModule().createContext(sandbox);
    // `global` inside the REPL is the REPL's own global object, not this one.
    try {
      vmModule().runInContext('var global = globalThis;', ctx);
    } catch (e) {}
    return ctx;
  }

  // An unfinished line: the parser said the input stopped in the middle rather
  // than being wrong, so the REPL keeps it and asks for the rest.
  function replIsRecoverable(err) {
    if (err instanceof Recoverable) return true;
    var msg = err && err.message !== undefined ? String(err.message) : String(err);
    return /Unexpected end of input|Unterminated template|Unterminated string/.test(msg);
  }

  var replServers = [];
  var replUncaughtInstalled = false;

  // One handler for the whole job, as Node has one domain per REPL: an async
  // throw while a REPL is open is that REPL's error to print, not the job's
  // reason to die. With no REPL open the throw is re-thrown untouched, so a
  // program that never started one behaves exactly as before.
  function replOnUncaught(err) {
    for (var i = replServers.length - 1; i >= 0; i--) {
      if (!replServers[i].closed) {
        replServers[i]._domain.emit('error', err);
        return;
      }
    }
    throw err;
  }

  function replInstallUncaught() {
    if (replUncaughtInstalled || typeof process.on !== 'function') return;
    replUncaughtInstalled = true;
    process.on('uncaughtException', replOnUncaught);
  }

  function REPLServer(opts) {
    if (!(this instanceof REPLServer)) return new REPLServer(opts);
    var o = opts && typeof opts === 'object' ? opts : {};

    var input = o.input || process.stdin;
    var output = o.output || process.stdout;
    var terminal = o.terminal === undefined ? !!output.isTTY : !!o.terminal;

    Interface.call(this, { input: input, output: output, terminal: terminal });

    this.useGlobal = !!o.useGlobal;
    this.useColors = !!o.useColors;
    this.ignoreUndefined = !!o.ignoreUndefined;
    this.replMode = o.replMode === REPL_MODE_STRICT || o.replMode === REPL_MODE_SLOPPY ?
      o.replMode : REPL_MODE_SLOPPY;
    this.historySize = typeof o.historySize === 'number' ? o.historySize : 30;
    this.history = [];
    this.writer = typeof o.writer === 'function' ? o.writer : replWriter;
    this.context = replContext(this.useGlobal);
    this.editorMode = false;
    this._evalFn = typeof o.eval === 'function' ? o.eval : null;
    this._explicitWriter = typeof o.writer === 'function';
    this._bufferedCommand = '';
    this._continuationPrompt = '... ';
    this._commands = Object.create(null);
    this._setupDefaultCommands();

    var self = this;
    // Node's REPL is a domain: an error thrown after the line returned lands
    // here instead of in the process. The printing listener is installed
    // first so a caller's own `_domain.on('error')` sees it too, as with
    // Node's.
    this._domain = new EE();
    this._domain.on('error', function (err) {
      self._writeError(err);
      self.displayPrompt();
    });

    this.on('line', function (line) {
      self._processLine(line);
    });
    this.on('close', function () {
      self.closed = true;
    });

    this.setPrompt(o.prompt === undefined ? '> ' : String(o.prompt));
    replServers.push(this);
    replInstallUncaught();
    this.displayPrompt();
  }
  Object.setPrototypeOf(REPLServer.prototype, Interface.prototype);
  REPLServer.prototype.constructor = REPLServer;

  // The deprecated aliases Node keeps answering (`repl.inputStream`).
  Object.defineProperty(REPLServer.prototype, 'inputStream', {
    configurable: true,
    enumerable: false,
    get: function () { return this.input; },
  });
  Object.defineProperty(REPLServer.prototype, 'outputStream', {
    configurable: true,
    enumerable: false,
    get: function () { return this.output; },
  });

  REPLServer.prototype._setupDefaultCommands = function () {
    var self = this;
    this.defineCommand('break', {
      help: 'Sometimes you get stuck, this gets you out',
      action: function () { self.clearBufferedCommand(); },
    });
    this.defineCommand('clear', {
      help: 'Alias for .break',
      action: function () { self.clearBufferedCommand(); },
    });
    this.defineCommand('exit', {
      help: 'Exit the REPL',
      action: function () { self.close(); },
    });
    this.defineCommand('help', {
      help: 'Print this help message',
      action: function () {
        var lines = [];
        var names = Object.keys(self._commands).sort();
        for (var i = 0; i < names.length; i++) {
          var name = names[i];
          var help = self._commands[name].help || '';
          lines.push('.' + name + '    ' + help);
        }
        self.output.write(lines.join('\n') + '\n');
      },
    });
    this.defineCommand('load', {
      help: 'Load JS from a file into the REPL session',
      action: function (arg) {
        if (!arg) {
          self.output.write('Usage: .load <file>\n');
          return;
        }
        var fs = G.__aetoxBuiltins.fs;
        var text = fs.readFileSync(String(arg).trim(), 'utf8');
        var lines = String(text).split(/\r?\n/);
        for (var i = 0; i < lines.length; i++) self._line(lines[i]);
      },
    });
    this.defineCommand('save', {
      help: 'Save all evaluated commands in this REPL to a file',
      action: function (arg) {
        if (!arg) {
          self.output.write('Usage: .save <file>\n');
          return;
        }
        var fs = G.__aetoxBuiltins.fs;
        fs.writeFileSync(String(arg).trim(), self.history.join('\n') + '\n');
      },
    });
  };

  REPLServer.prototype.defineCommand = function (name, opts) {
    var key = String(name).replace(/^\./, '');
    this._commands[key] = {
      help: opts && opts.help ? String(opts.help) : '',
      action: opts && typeof opts.action === 'function' ? opts.action : function () {},
    };
    return this;
  };

  REPLServer.prototype.clearBufferedCommand = function () {
    this._bufferedCommand = '';
    return this;
  };

  REPLServer.prototype.setupContext = function (context) {
    if (context !== undefined && context !== null) this.context = context;
    return this.context;
  };

  REPLServer.prototype.resetContext = function () {
    this.context = replContext(this.useGlobal);
    this.emit('reset', this.context);
    return this.context;
  };

  REPLServer.prototype.displayPrompt = function () {
    if (this.closed) return;
    var prompt = this._bufferedCommand ? this._continuationPrompt : this.getPrompt();
    if (prompt && this.output && typeof this.output.write === 'function') {
      this.output.write(prompt);
    }
  };

  // One line in. `write()` and `'data'` both arrive here through `_line`, and
  // so does a caller's `replServer.emit('line', code)` — which is how Node's
  // own tests drive a REPL, so it has to be the same path a keystroke takes.
  REPLServer.prototype._processLine = function (line) {
    var self = this;
    var text = line === null || line === undefined ? '' : String(line);
    // A terminal hands the REPL keypresses as data: ^D ends the session and
    // ^C drops what is half-typed. Node's keypress handler does the same for a
    // real TTY, and a caller driving a terminal-mode REPL with `emit('data')`
    // is emulating exactly that.
    if (this.terminal) {
      if (text === '\u0004') {
        this.close();
        return;
      }
      if (text === '\u0003') {
        this.clearBufferedCommand();
        this.displayPrompt();
        return;
      }
    }
    if (this._bufferedCommand) {
      text = this._bufferedCommand + '\n' + text;
      this._bufferedCommand = '';
    }
    if (text.trim() === '' && !this._evalFn) {
      this.displayPrompt();
      return;
    }
    if (text.charAt(0) === '.') {
      this._runCommand(text);
      return;
    }
    if (this.historySize) {
      this.history.push(text);
      while (this.history.length > this.historySize) this.history.shift();
    }
    this._evaluate(text, function (err, value, more) {
      if (more) {
        self._bufferedCommand = text;
        self.displayPrompt();
        return;
      }
      if (err) self._writeError(err);
      else self._writeResult(value);
      self.displayPrompt();
    });
  };

  REPLServer.prototype._runCommand = function (text) {
    var parts = String(text).trim().split(/\s+/);
    var name = parts[0].replace(/^\./, '');
    var command = this._commands[name];
    if (!command) {
      this.output.write('Invalid REPL keyword\n');
      this.displayPrompt();
      return;
    }
    try {
      command.action.call(this, parts.slice(1).join(' '));
    } catch (e) {
      this._writeError(e);
    }
    this.displayPrompt();
  };

  REPLServer.prototype._evaluate = function (code, cb) {
    var self = this;
    if (this._evalFn) {
      var answered = false;
      try {
        // Node hands a custom `eval` the line with its ending (`'1+1\n'`), so
        // an eval that looks at the raw text sees what a terminal sent.
        this._evalFn(code + '\n', this.context, 'repl', function (err, value) {
          if (answered) return;
          answered = true;
          if (err) {
            if (replIsRecoverable(err)) return cb(null, undefined, true);
            return cb(err);
          }
          cb(null, value);
        });
      } catch (e) {
        if (!answered) {
          answered = true;
          cb(e);
        }
      }
      return;
    }
    var source = this.replMode === REPL_MODE_STRICT ? '"use strict";\n' + code : code;
    try {
      var value;
      if (this.useGlobal) value = vmModule().runInThisContext(source, { filename: 'repl' });
      else value = vmModule().runInContext(source, this.context, { filename: 'repl' });
      cb(null, value);
    } catch (e) {
      if (replIsRecoverable(e)) return cb(null, undefined, true);
      cb(e);
    }
  };

  REPLServer.prototype._writeResult = function (value) {
    // `_` is the last value, the way a REPL has always kept it: it is a
    // property of the context, so the next line can read it.
    try {
      this.context._ = value;
    } catch (e) {}
    if (value === undefined && this.ignoreUndefined) return;
    var text;
    if (this._explicitWriter) {
      text = this.writer.call(this.context, value);
    } else {
      text = replWriter(value);
    }
    if (text === undefined || text === null) return;
    this.output.write(String(text) + '\n');
  };

  // Node writes an `Error` as its stack and anything else as `Uncaught <value>`
  // — a thrown string quoted, a thrown `null` as the word.
  REPLServer.prototype._writeError = function (err) {
    try {
      this.context._error = err;
    } catch (e) {}
    var text;
    if (err instanceof Error || (err && typeof err.stack === 'string')) {
      text = String(err.stack || err);
    } else if (typeof err === 'string') {
      text = 'Uncaught ' + replQuoteString(err);
    } else {
      text = 'Uncaught ' + String(util.inspect(err));
    }
    if (this.output && typeof this.output.write === 'function') {
      this.output.write(text + '\n');
    }
  };

  // `write()` on a REPL is input, not output: it is `Interface.write` in Node
  // too, but a REPL's interface is what the lines go through, so a caller that
  // writes `'1+1\n'` to the server expects it evaluated. Same split-and-feed
  // the input stream uses, so both paths agree on `\r\n` and a trailing partial
  // line.
  REPLServer.prototype.write = function (data) {
    this._feed(data);
    return true;
  };

  REPLServer.prototype.close = function () {
    if (this.closed) return;
    Interface.prototype.close.call(this);
    if (this.input && typeof this.input.pause === 'function') this.input.pause();
    this.emit('exit');
  };

  // `isValidSyntax(code, isModule)` — can this be compiled? A `Script` here
  // stores text rather than compiling it, so the check is the Function
  // constructor: it compiles and runs nothing. The one place it differs from
  // Node is a top-level `return`, which compiles as a function body and so
  // answers true where Node answers false.
  function isValidSyntax(source, isModule) {
    var code = String(source);
    try {
      if (isModule) {
        // A module body may `await` at its top level and may not `return`; an
        // async arrow is the closest shape the Function constructor compiles.
        new Function('return (async () => {\n' + code + '\n});');
      } else {
        new Function(code);
      }
      return true;
    } catch (e) {
      return false;
    }
  }

  function replStart(opts, input, evalFn) {
    var options;
    if (typeof opts === 'string' || opts === undefined || opts === null) {
      // The legacy signature `start(prompt, input, eval)`, where the second
      // argument is both input and output — `repl.start('', stream, fn)` has
      // meant that since long before the options object existed.
      options = {
        prompt: opts === undefined || opts === null ? '> ' : String(opts),
        terminal: false,
        useColors: false,
      };
      if (input !== undefined && input !== null) {
        options.input = input;
        if (typeof input.write === 'function') options.output = input;
      }
      if (typeof evalFn === 'function') options.eval = evalFn;
    } else {
      options = {};
      for (var key in opts) options[key] = opts[key];
    }
    if (options.breakEvalOnSigint && options.eval !== undefined) {
      var configErr = new TypeError(
        'Cannot specify both "breakEvalOnSigint" and "eval" for REPL');
      configErr.code = 'ERR_INVALID_REPL_EVAL_CONFIG';
      throw configErr;
    }
    if (options.eval !== undefined && typeof options.eval !== 'function') {
      var evalErr = new TypeError(
        'The "eval" option must be a function. Received ' + typeof options.eval);
      evalErr.code = 'ERR_INVALID_ARG_TYPE';
      throw evalErr;
    }
    return new REPLServer(options);
  }

  var repl = {
    start: replStart,
    writer: replWriter,
    REPLServer: REPLServer,
    REPL_MODE_SLOPPY: REPL_MODE_SLOPPY,
    REPL_MODE_STRICT: REPL_MODE_STRICT,
    Recoverable: Recoverable,
    isValidSyntax: isValidSyntax,
  };
