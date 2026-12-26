  // ---------------------------------------------------------------- node:test
  //
  // `node:test` is the runner Node ships in the box: a test file registers
  // suites and tests while it loads, the runner executes them after the module
  // body is done, prints one report and exits 1 when anything failed.
  //
  // Everything here lives in one nested IIFE. The fragments of the prelude all
  // share one scope, so a name declared at this level is a name every other
  // fragment could collide with; `nodeTest` is the only one that escapes, and
  // it is the object `require('node:test')` and the ESM shim both read.
  //
  // Two things are deliberately not guessed at: a name this runner does not
  // implement throws with that name in the message, and a test declared after
  // the run has started throws instead of being dropped.
  var nodeTest = (function () {
    'use strict';

    // ---- output and formatting -------------------------------------------

    // The bridge prints lines: one call, one line of the report.
    function say(text) {
      N.print(String(text));
    }
    function indent(depth) {
      var s = '';
      for (var i = 0; i < depth; i++) s += '  ';
      return s;
    }
    function nowMs() {
      return G.performance.now();
    }
    function fmtMs(ms) {
      if (ms >= 1000) return (ms / 1000).toFixed(2) + 's';
      if (ms >= 1) return ms.toFixed(2) + 'ms';
      return ms.toFixed(3) + 'ms';
    }
    function show(v) {
      if (typeof v === 'string') return JSON.stringify(v);
      if (v === undefined) return 'undefined';
      if (v === null) return 'null';
      if (typeof v === 'function') return '[Function: ' + (v.name || 'anonymous') + ']';
      if (typeof v === 'bigint') return String(v) + 'n';
      if (typeof v === 'symbol') return String(v);
      try {
        var s = JSON.stringify(v);
        if (s !== undefined) return s;
      } catch (e) {
        // a cycle, a BigInt field or a throwing getter: fall through to String
      }
      return String(v);
    }
    // An error as the report prints it: the headline, then the frames below it
    // and not the headline again.
    function errText(e) {
      if (e && typeof e === 'object' && typeof e.message === 'string') {
        var name = e.name || 'Error';
        var head = name + ': ' + e.message;
        var lines = typeof e.stack === 'string' ? String(e.stack).split('\n') : [];
        var frames = [];
        // A V8 stack repeats the headline it belongs to, and an assertion's
        // message can be several lines: the frames start at the first `at`,
        // and everything above it is already in `head`.
        var inFrames = false;
        for (var i = 0; i < lines.length && frames.length < 10; i++) {
          var l = lines[i];
          if (!inFrames) {
            if (!/^\s*at\s/.test(l)) continue;
            inFrames = true;
          }
          if (!l.trim()) continue;
          frames.push(l.replace(/^\s+/, '    '));
        }
        return frames.length ? head + '\n' + frames.join('\n') : head;
      }
      return 'Error: ' + show(e) + ' (a value that is not an Error was thrown)';
    }
    function unsupported(what) {
      return function () {
        throw new Error('AetoxUnsupported: node:test ' + what + ' is not implemented');
      };
    }

    // ---- the tree ---------------------------------------------------------
    //
    // A suite and a test are the same shape of node in one ordered list, so
    // declaration order survives: `items` holds tests and suites interleaved,
    // which is the order Node runs them in.
    function suiteNode(name, parent) {
      return {
        type: 'suite',
        name: name,
        parent: parent,
        items: [],
        before: [],
        after: [],
        beforeEach: [],
        afterEach: [],
        skip: false,
        todo: false,
        only: false,
      };
    }

    var root = suiteNode('', null);
    var current = root;
    var onlyPresent = false;
    var scheduled = false;
    var running = false;
    var finished = false;
    var manual = false;

    function hasOnly(node) {
      if (node.only) return true;
      if (node.type !== 'suite') return false;
      for (var i = 0; i < node.items.length; i++) {
        if (hasOnly(node.items[i])) return true;
      }
      return false;
    }
    function wantsRun(node) {
      return !onlyPresent || hasOnly(node);
    }
    function hookChain(suite) {
      var chain = [];
      var s = suite;
      while (s) {
        chain.unshift(s);
        s = s.parent;
      }
      return chain;
    }

    // `test(fn)`, `test(name, fn)`, `test(name, options, fn)` and their
    // describe twins all fold into this one reading of the arguments.
    function splitArgs(name, options, fn) {
      if (typeof name === 'function' && options === undefined && fn === undefined) {
        fn = name;
        name = fn.name || '';
      } else if (name !== null && typeof name === 'object') {
        options = name;
        name = options.name === undefined ? '' : options.name;
        if (typeof options.fn === 'function') fn = options.fn;
      } else if (typeof options === 'function') {
        fn = options;
        options = {};
      }
      return {
        name: name === undefined || name === null ? '' : String(name),
        options: options || {},
        fn: fn,
      };
    }
    function testNode(a, flavour, parent) {
      var opts = a.options || {};
      return {
        type: 'test',
        name: a.name,
        fn: a.fn,
        options: opts,
        parent: parent,
        skip: flavour === 'skip' || !!opts.skip,
        todo: flavour === 'todo' || !!opts.todo || typeof a.fn !== 'function',
        only: flavour === 'only' || !!opts.only,
        timeout: typeof opts.timeout === 'number' ? opts.timeout : 0,
      };
    }

    function addTest(name, options, fn, flavour) {
      if (running || finished) {
        throw new Error(
          'node:test: ' +
            JSON.stringify(String(name)) +
            ' was registered after the run had started — tests are declared while the file loads'
        );
      }
      var t = testNode(splitArgs(name, options, fn), flavour, current);
      if (t.only) onlyPresent = true;
      current.items.push(t);
      schedule();
      return t;
    }

    function addSuite(name, options, fn, flavour) {
      if (running || finished) {
        throw new Error(
          'node:test: suite ' +
            JSON.stringify(String(name)) +
            ' was registered after the run had started — tests are declared while the file loads'
        );
      }
      var a = splitArgs(name, options, fn);
      var opts = a.options || {};
      var s = suiteNode(a.name, current);
      s.skip = flavour === 'skip' || !!opts.skip;
      s.todo = flavour === 'todo' || !!opts.todo;
      s.only = flavour === 'only' || !!opts.only;
      if (s.only) onlyPresent = true;
      current.items.push(s);
      var prev = current;
      current = s;
      try {
        if (typeof a.fn === 'function') a.fn();
      } catch (e) {
        // A describe body that throws fails its suite, it does not take the
        // file down: Node reports it as one failure inside that suite.
        s.items.push({
          type: 'test',
          name: a.name + ' (suite body)',
          fn: function () {
            throw e;
          },
          options: {},
          parent: s,
          skip: false,
          todo: false,
          only: false,
          timeout: 0,
        });
      } finally {
        current = prev;
      }
      schedule();
      return s;
    }

    function hookFn(list) {
      return function (fn, options) {
        if (typeof fn !== 'function') {
          throw new Error('node:test: ' + list + '() needs a function');
        }
        current[list].push({
          fn: fn,
          timeout: options && typeof options.timeout === 'number' ? options.timeout : 0,
        });
      };
    }
    // ---- mock -------------------------------------------------------------
    //
    // `mock.fn()` and `mock.method()` record what they were called with, which
    // is what a test asserts on; `mock.timers` would replace the clock and is
    // not here, so it says so by name instead of pretending.
    function makeMockFactory() {
      var created = [];

      function track(m) {
        created.push(m);
        return m;
      }

      function makeFn(impl) {
        var calls = [];
        var results = [];
        var body = impl;

        function mocked() {
          var call = {
            arguments: Array.prototype.slice.call(arguments),
            this: this,
          };
          calls.push(call);
          try {
            var value = typeof body === 'function' ? body.apply(this, arguments) : undefined;
            call.result = value;
            results.push({ type: 'return', value: value });
            return value;
          } catch (e) {
            call.error = e;
            results.push({ type: 'throw', value: e, error: e });
            throw e;
          }
        }
        mocked.mock = {
          calls: calls,
          results: results,
          callCount: function () {
            return calls.length;
          },
          resetCalls: function () {
            calls.length = 0;
            results.length = 0;
          },
          restore: function () {},
        };
        Object.defineProperty(mocked.mock, 'lastCall', {
          enumerable: true,
          get: function () {
            return calls.length ? calls[calls.length - 1] : undefined;
          },
        });
        Object.defineProperty(mocked.mock, 'implementation', {
          enumerable: true,
          get: function () {
            return body;
          },
          set: function (f) {
            body = f;
          },
        });
        return mocked;
      }

      function factory(impl) {
        return track(makeFn(impl));
      }

      function propertyOf(object) {
        if (object === null || (typeof object !== 'object' && typeof object !== 'function')) {
          throw new Error('node:test: mock.method/property need an object, got ' + show(object));
        }
      }

      factory.fn = function (impl) {
        return track(makeFn(impl));
      };

      factory.method = function (object, name, impl) {
        propertyOf(object);
        var existed = name in object;
        var had = object[name];
        var m = makeFn(impl === undefined ? had : impl);
        object[name] = m;
        m.mock.restore = function () {
          if (existed) object[name] = had;
          else delete object[name];
        };
        m.mock.original = had;
        return track(m);
      };

      factory.getter = function (object, name, impl) {
        propertyOf(object);
        var desc = Object.getOwnPropertyDescriptor(object, name);
        if (typeof impl !== 'function') {
          throw new Error('node:test: mock.getter(obj, name, impl) needs an implementation');
        }
        var m = makeFn(impl);
        Object.defineProperty(object, name, {
          configurable: true,
          enumerable: desc ? desc.enumerable : false,
          get: m,
        });
        m.mock.restore = function () {
          if (desc) Object.defineProperty(object, name, desc);
          else delete object[name];
        };
        return track(m);
      };

      factory.setter = function (object, name, impl) {
        propertyOf(object);
        var desc = Object.getOwnPropertyDescriptor(object, name);
        if (typeof impl !== 'function') {
          throw new Error('node:test: mock.setter(obj, name, impl) needs an implementation');
        }
        var m = makeFn(impl);
        Object.defineProperty(object, name, {
          configurable: true,
          enumerable: desc ? desc.enumerable : false,
          set: m,
        });
        m.mock.restore = function () {
          if (desc) Object.defineProperty(object, name, desc);
          else delete object[name];
        };
        return track(m);
      };

      factory.property = function (object, name, value) {
        propertyOf(object);
        var desc = Object.getOwnPropertyDescriptor(object, name);
        Object.defineProperty(object, name, {
          configurable: true,
          enumerable: desc ? desc.enumerable : true,
          value: value,
          writable: true,
        });
        return track({
          mock: {
            restore: function () {
              if (desc) Object.defineProperty(object, name, desc);
              else delete object[name];
            },
            resetCalls: function () {},
          },
        });
      };

      factory.restoreAll = function () {
        for (var i = created.length - 1; i >= 0; i--) {
          if (created[i] && created[i].mock && typeof created[i].mock.restore === 'function') {
            created[i].mock.restore();
          }
        }
        created.length = 0;
      };

      factory.reset = function () {
        for (var i = 0; i < created.length; i++) {
          if (created[i] && created[i].mock && typeof created[i].mock.resetCalls === 'function') {
            created[i].mock.resetCalls();
          }
        }
      };

      factory.timers = {
        enable: unsupported('mock.timers.enable'),
        reset: unsupported('mock.timers.reset'),
        tick: unsupported('mock.timers.tick'),
        runAll: unsupported('mock.timers.runAll'),
        setTime: unsupported('mock.timers.setTime'),
      };

      return factory;
    }

    // ---- the test context -------------------------------------------------

    function skipSignal(message) {
      return { __aetoxSkip: true, message: message === undefined ? '' : String(message) };
    }
    function todoSignal(message) {
      return { __aetoxTodo: true, message: message === undefined ? '' : String(message) };
    }

    function callWithTimeout(fn, args, ms, what) {
      var value;
      if (!ms || ms <= 0) {
        value = fn.apply(null, args);
        return value && typeof value.then === 'function' ? value : Promise.resolve(value);
      }
      return new Promise(function (resolve, reject) {
        var id = G.setTimeout(function () {
          reject(new Error('node:test: ' + what + ' timed out after ' + ms + 'ms'));
        }, ms);
        Promise.resolve()
          .then(function () {
            return fn.apply(null, args);
          })
          .then(
            function (v) {
              G.clearTimeout(id);
              resolve(v);
            },
            function (e) {
              G.clearTimeout(id);
              reject(e);
            }
          );
      });
    }
    function makeContext(test, entry, stats, reporter, selected) {
      var assertions = 0;
      var subtests = [];
      var pending = [];
      var afterFns = [];
      var mocks = makeMockFactory();
      var controller = typeof AbortController === 'function' ? new AbortController() : null;

      // `t.assert` is the assert module with a tally in front of it: that tally
      // is what `t.plan(n)` checks. `assert` imported from `node:assert` by the
      // test file itself goes straight to the module and is not seen here,
      // which the plan failure says when it reports the number it did count.
      function counted(impl, self) {
        return function () {
          assertions += 1;
          return impl.apply(self, arguments);
        };
      }
      var assertApi = counted(assertModule(), null);
      var assertNames = Object.keys(assertModule());
      for (var ai = 0; ai < assertNames.length; ai++) {
        var key = assertNames[ai];
        var value = assertModule()[key];
        assertApi[key] = typeof value === 'function' ? counted(value, assertModule()) : value;
      }
      assertApi.strict = assertApi;

      var ctx = {
        name: test.name,
        assert: assertApi,
        mock: mocks,
        signal: controller ? controller.signal : undefined,
        // Kept with the test and printed under it, which is where Node prints
        // one: before the line that would say whether the test passed is not a
        // place a reader looks for it.
        diagnostic: function (message) {
          entry.diagnostics.push(typeof message === 'string' ? message : show(message));
        },
        plan: function (n) {
          if (typeof n !== 'number' || !isFinite(n) || n < 0 || Math.floor(n) !== n) {
            throw new Error('node:test: t.plan(n) needs a whole number, got ' + show(n));
          }
          entry.plan = n;
        },
        skip: function (message) {
          throw skipSignal(message);
        },
        todo: function (message) {
          throw todoSignal(message);
        },
        after: function (fn) {
          if (typeof fn !== 'function') {
            throw new Error('node:test: t.after(fn) needs a function');
          }
          afterFns.push(fn);
        },
        // A subtest starts as soon as it is declared, which is what makes
        // `await t.test(...)` inside a body mean what it reads as; one nobody
        // awaits is still waited for before the parent is done.
        test: function (name, options, fn) {
          var node = testNode(splitArgs(name, options, fn), 'test', test.parent);
          subtests.push(node);
          var settled = runTest(node, test.parent, entry.depth + 1, stats, false, reporter, selected);
          pending.push(settled);
          return settled;
        },
        // A subtest that failed fails the test that declared it, whether or
        // not anything awaited it — that is what Node counts.
        __settle: async function () {
          var failed = [];
          for (var i = 0; i < pending.length; i++) {
            var done = await pending[i];
            if (done && done.status === 'fail') failed.push(done.name || '(unnamed)');
          }
          if (failed.length) {
            throw new Error('node:test: ' + failed.length + ' subtest(s) failed — ' + failed.join(', '));
          }
        },
        __drain: async function () {
          for (var i = 0; i < pending.length; i++) await pending[i];
        },
        __checkPlan: function () {
          if (entry.plan === null) return;
          var got = assertions + subtests.length;
          if (got !== entry.plan) {
            throw new Error(
              'node:test: t.plan(' +
                entry.plan +
                ') but ' +
                got +
                ' ran — plan counts assertions through t.assert and subtests through t.test'
            );
          }
        },
        __flushAfter: async function () {
          for (var i = 0; i < afterFns.length; i++) {
            await callWithTimeout(afterFns[i], [ctx], 0, 'a t.after() callback');
          }
        },
        __restoreMocks: function () {
          mocks.restoreAll();
        },
        __abort: function () {
          if (controller) {
            try {
              controller.abort();
            } catch (e) {
              // an AbortController that refuses to abort is not a test failure
            }
          }
        },
      };
      return ctx;
    }

    // ---- running ----------------------------------------------------------

    function newStats() {
      return {
        tests: 0,
        suites: 0,
        pass: 0,
        fail: 0,
        cancelled: 0,
        skipped: 0,
        todo: 0,
        duration_ms: 0,
        started: nowMs(),
      };
    }

    // One test: its hooks, its body, its subtests, its after hooks and its
    // mocks in that order, with the first thing that went wrong kept as the
    // reason and anything after it kept beside it.
    async function runTest(t, suite, depth, stats, skipAbove, reporter, selected) {
      var entry = {
        type: 'test',
        name: t.name,
        depth: depth,
        status: 'pass',
        ms: 0,
        error: null,
        extra: [],
        diagnostics: [],
        plan: null,
        message: '',
      };
      stats.tests += 1;

      if (!selected || t.skip || skipAbove) {
        entry.status = 'skipped';
        entry.message = typeof t.options.skip === 'string' ? t.options.skip : t.skip ? String(t.skip === true ? '' : t.skip) : '';
        stats.skipped += 1;
        reporter.onTest(entry);
        return entry;
      }
      if (t.todo) {
        entry.status = 'todo';
        entry.message = typeof t.options.todo === 'string' ? t.options.todo : '';
        stats.todo += 1;
        reporter.onTest(entry);
        return entry;
      }

      var ctx = makeContext(t, entry, stats, reporter, selected);
      var chain = hookChain(suite);
      var started = nowMs();
      var outcome = 'pass';
      var error = null;
      var ranHooks = false;

      try {
        ranHooks = true;
        for (var c = 0; c < chain.length; c++) {
          var hooks = chain[c].beforeEach;
          for (var h = 0; h < hooks.length; h++) {
            await callWithTimeout(hooks[h].fn, [ctx], hooks[h].timeout, 'a beforeEach() hook');
          }
        }
        await callWithTimeout(t.fn, [ctx], t.timeout, 'the test');
        await ctx.__settle();
        ctx.__checkPlan();
      } catch (e) {
        if (e && e.__aetoxSkip) {
          outcome = 'skipped';
          entry.message = e.message;
        } else if (e && e.__aetoxTodo) {
          outcome = 'todo';
          entry.message = e.message;
        } else {
          outcome = 'fail';
          error = e;
        }
      }

      // A subtest still running when the body threw is waited for here, so its
      // report lands inside the test it belongs to and not after it.
      await ctx.__drain();

      // A hook that fails after the body has finished still fails the test, and
      // one that fails after another failure joins it rather than replacing it.
      async function cleanup(fn, args, what, ms) {
        try {
          await callWithTimeout(fn, args, ms || 0, what);
        } catch (e) {
          if (outcome === 'pass') {
            outcome = 'fail';
            error = e;
          } else if (outcome === 'fail') {
            entry.extra.push(e);
          }
        }
      }

      if (ranHooks) {
        for (var c2 = chain.length - 1; c2 >= 0; c2--) {
          var afterHooks = chain[c2].afterEach;
          for (var h2 = 0; h2 < afterHooks.length; h2++) {
            await cleanup(afterHooks[h2].fn, [ctx], 'an afterEach() hook', afterHooks[h2].timeout);
          }
        }
        await cleanup(ctx.__flushAfter, [], 'a t.after() callback');
      }
      ctx.__restoreMocks();
      ctx.__abort();

      entry.ms = nowMs() - started;
      entry.status = outcome;
      entry.error = error;
      if (outcome === 'pass') stats.pass += 1;
      else if (outcome === 'fail') stats.fail += 1;
      else if (outcome === 'skipped') stats.skipped += 1;
      else stats.todo += 1;
      reporter.onTest(entry);
      return entry;
    }

    // A suite: its `before` hooks once, its items in declaration order, its
    // `after` hooks last. `depth` is the indent of the suite's own line; the
    // root suite is called with -1 and prints nothing of its own.
    async function runSuite(suite, depth, stats, skipAbove, reporter) {
      var contentDepth = depth + 1;
      var printHeader = depth >= 0 && suite.name !== '';
      var skip = skipAbove || suite.skip;
      var selected = wantsRun(suite);
      var start = nowMs();
      var failuresBefore = stats.fail;

      if (printHeader) {
        stats.suites += 1;
        reporter.onSuiteStart(suite, depth);
      }

      async function hookFailure(what, fn, ms) {
        try {
          await callWithTimeout(fn, [], ms, what);
        } catch (e) {
          var entry = {
            type: 'test',
            name: what,
            depth: contentDepth,
            status: 'fail',
            ms: 0,
            error: e,
            extra: [],
            diagnostics: [],
            plan: null,
            message: '',
          };
          stats.tests += 1;
          stats.fail += 1;
          reporter.onTest(entry);
        }
      }

      if (!skip && selected) {
        for (var b = 0; b < suite.before.length; b++) {
          await hookFailure('before() hook', suite.before[b].fn, suite.before[b].timeout);
        }
      }
      for (var i = 0; i < suite.items.length; i++) {
        var item = suite.items[i];
        var runs = selected && wantsRun(item);
        if (item.type === 'suite') {
          await runSuite(item, contentDepth, stats, skip, reporter);
        } else {
          await runTest(item, suite, contentDepth, stats, skip || !runs, reporter, runs);
        }
      }
      if (!skip && selected) {
        for (var a = 0; a < suite.after.length; a++) {
          await hookFailure('after() hook', suite.after[a].fn, suite.after[a].timeout);
        }
      }
      if (printHeader) {
        reporter.onSuiteEnd(suite, depth, nowMs() - start, stats.fail > failuresBefore);
      }
    }
    // ---- reporters --------------------------------------------------------
    //
    // A reporter is an object of hooks rather than a stream: the run calls
    // onStart, onSuiteStart/onSuiteEnd, onTest and onSummary, and
    // the reporter decides what that looks like. `run(name)` picks one by name,
    // and a reporter object from `node:test/reporters` can be passed instead.

    var specReporter = {
      name: 'spec',
      onStart: function () {},
      onSuiteStart: function (suite, depth) {
        say(indent(depth) + '▶ ' + suite.name);
      },
      onSuiteEnd: function (suite, depth, ms, failed) {
        say(indent(depth) + (failed ? '✖ ' : '✔ ') + suite.name + ' (' + fmtMs(ms) + ')');
      },
      onTest: function (entry) {
        var head;
        if (entry.status === 'pass') head = '✔ ' + entry.name + ' (' + fmtMs(entry.ms) + ')';
        else if (entry.status === 'fail') head = '✖ ' + entry.name + ' (' + fmtMs(entry.ms) + ')';
        else if (entry.status === 'skipped') head = '﹣ ' + entry.name + ' # SKIP' + (entry.message ? ' ' + entry.message : '');
        else head = '✎ ' + entry.name + ' # TODO' + (entry.message ? ' ' + entry.message : '');
        say(indent(entry.depth) + head);
        if (entry.error) {
          var lines = errText(entry.error).split('\n');
          for (var i = 0; i < lines.length; i++) say(indent(entry.depth) + '  ' + lines[i]);
        }
        for (var x = 0; x < entry.extra.length; x++) {
          var more = errText(entry.extra[x]).split('\n');
          for (var m = 0; m < more.length; m++) say(indent(entry.depth) + '  ' + more[m]);
        }
        for (var d = 0; d < entry.diagnostics.length; d++) {
          say(indent(entry.depth) + '  ℹ ' + entry.diagnostics[d]);
        }
      },
      onSummary: function (s) {
        say('ℹ tests ' + s.tests);
        say('ℹ suites ' + s.suites);
        say('ℹ pass ' + s.pass);
        say('ℹ fail ' + s.fail);
        say('ℹ cancelled ' + s.cancelled);
        say('ℹ skipped ' + s.skipped);
        say('ℹ todo ' + s.todo);
        say('ℹ duration_ms ' + s.duration_ms.toFixed(2));
      },
    };

    var tapReporter = {
      name: 'tap',
      onStart: function () {
        tapReporter.__n = 0;
        say('TAP version 13');
      },
      onSuiteStart: function () {},
      onSuiteEnd: function () {},
      onTest: function (entry) {
        tapReporter.__n += 1;
        var line = 'ok ' + tapReporter.__n + ' - ' + (entry.name || '(unnamed test)');
        if (entry.status === 'fail') line = 'not ok ' + tapReporter.__n + ' - ' + (entry.name || '(unnamed test)');
        if (entry.status === 'skipped') line += ' # SKIP' + (entry.message ? ' ' + entry.message : '');
        if (entry.status === 'todo') line += ' # TODO' + (entry.message ? ' ' + entry.message : '');
        say(indent(entry.depth) + line);
        if (entry.error) {
          say(indent(entry.depth) + '  ---');
          say(indent(entry.depth) + '  error: ' + JSON.stringify(errText(entry.error).split('\n')[0]));
          say(indent(entry.depth) + '  ---');
        }
        for (var d = 0; d < entry.diagnostics.length; d++) {
          say(indent(entry.depth) + '  # ' + entry.diagnostics[d]);
        }
      },
      onSummary: function (s) {
        say('1..' + tapReporter.__n);
        say('# tests ' + s.tests);
        say('# suites ' + s.suites);
        say('# pass ' + s.pass);
        say('# fail ' + s.fail);
        say('# cancelled ' + s.cancelled);
        say('# skipped ' + s.skipped);
        say('# todo ' + s.todo);
        say('# duration_ms ' + s.duration_ms.toFixed(2));
      },
    };

    // The dot reporter writes one character per test as it finishes and keeps
    // the line under 72, the way Node's does.
    var dotReporter = {
      name: 'dot',
      __line: '',
      __flush: function () {
        if (dotReporter.__line) {
          say(dotReporter.__line);
          dotReporter.__line = '';
        }
      },
      onStart: function () {
        dotReporter.__line = '';
      },
      onSuiteStart: function () {},
      onSuiteEnd: function () {},
      onTest: function (entry) {
        dotReporter.__line +=
          entry.status === 'pass'
            ? '.'
            : entry.status === 'fail'
              ? 'X'
              : entry.status === 'skipped'
                ? '-'
                : '~';
        if (dotReporter.__line.length >= 72) dotReporter.__flush();
      },
      onSummary: function (s) {
        dotReporter.__flush();
        say('');
        say('tests ' + s.tests + ', pass ' + s.pass + ', fail ' + s.fail + ', skipped ' + s.skipped + ', todo ' + s.todo);
        say('duration_ms ' + s.duration_ms.toFixed(2));
      },
    };

    var reportersByName = { spec: specReporter, tap: tapReporter, dot: dotReporter };
    var defaultReporter = specReporter;

    function resolveReporter(r) {
      if (r === undefined || r === null) return defaultReporter;
      if (typeof r === 'string') {
        var found = reportersByName[r];
        if (!found) {
          throw new Error(
            'node:test: no reporter named ' +
              JSON.stringify(r) +
              ' — this runtime has ' +
              Object.keys(reportersByName).join(', ')
          );
        }
        return found;
      }
      if (typeof r === 'object' && typeof r.onTest === 'function' && typeof r.onSummary === 'function') {
        return r;
      }
      throw new Error('node:test: run(name) takes a reporter name or a reporter object from node:test/reporters');
    }

    // ---- running the tree -------------------------------------------------

    async function execute(reporterArg, auto) {
      var reporter = resolveReporter(reporterArg);
      var stats = newStats();
      running = true;
      reporter.onStart();
      try {
        await runSuite(root, -1, stats, false, reporter);
      } finally {
        running = false;
        finished = true;
        stats.duration_ms = nowMs() - stats.started;
        reporter.onSummary(stats);
      }
      // The exit is deferred off this promise on purpose: `process.exit` throws
      // to stop the program, and a throw inside a settled promise would come
      // back as an unhandled rejection instead of the exit it is.
      if (auto && stats.fail > 0) {
        G.setTimeout(function () {
          G.process.exit(1);
        }, 0);
      }
      return stats;
    }

    // The run the file gets without asking: it starts on the first turn after
    // the module body is done, which is what `node --test` does. A file that
    // calls run() itself is not run twice.
    function schedule() {
      if (scheduled || running || finished || manual) return;
      scheduled = true;
      var kick =
        typeof G.setImmediate === 'function'
          ? G.setImmediate
          : function (fn) {
              G.setTimeout(fn, 0);
            };
      kick(function () {
        scheduled = false;
        if (running || finished || manual) return;
        execute(defaultReporter, true).catch(function (e) {
          N.eprint('node:test: the run failed: ' + errText(e));
          G.setTimeout(function () {
            G.process.exit(1);
          }, 0);
        });
      });
    }

    function run(arg) {
      if (arg && typeof arg === 'object' && typeof arg.onTest !== 'function' && arg.reporter !== undefined) {
        arg = arg.reporter;
      }
      if (running) {
        return Promise.reject(new Error('node:test: run() is already running'));
      }
      if (finished) {
        return Promise.reject(new Error('node:test: run() was called after the tests had already run'));
      }
      manual = true;
      return execute(arg, false);
    }

    // ---- the module -------------------------------------------------------

    var testFn = function (name, options, fn) {
      return addTest(name, options, fn, 'test');
    };
    testFn.skip = function (name, options, fn) {
      return addTest(name, options, fn, 'skip');
    };
    testFn.todo = function (name, options, fn) {
      return addTest(name, options, fn, 'todo');
    };
    testFn.only = function (name, options, fn) {
      return addTest(name, options, fn, 'only');
    };

    var describeFn = function (name, options, fn) {
      return addSuite(name, options, fn, 'describe');
    };
    describeFn.skip = function (name, options, fn) {
      return addSuite(name, options, fn, 'skip');
    };
    describeFn.todo = function (name, options, fn) {
      return addSuite(name, options, fn, 'todo');
    };
    describeFn.only = function (name, options, fn) {
      return addSuite(name, options, fn, 'only');
    };

    testFn.describe = describeFn;
    testFn.suite = describeFn;
    testFn.it = testFn;
    testFn.before = hookFn('before');
    testFn.after = hookFn('after');
    testFn.beforeEach = hookFn('beforeEach');
    testFn.afterEach = hookFn('afterEach');

    // Node's default export is the test function itself, and `require()`
    // hands back that same object, so everything else hangs off it by name.
    testFn.test = testFn;
    testFn.mock = makeMockFactory();
    testFn.run = run;
    var api = testFn;

    return {
      module: api,
      reporters: { spec: specReporter, tap: tapReporter, dot: dotReporter },
    };
  })();
  G.__aetoxBuiltins.test = nodeTest.module;
  G.__aetoxBuiltins['test/reporters'] = nodeTest.reporters;
