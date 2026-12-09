  // ------------------------------------------------------------------ assert
  // Node's assert, in the shape packages use it: ok/equal/deepEqual and the
  // strict family, throws/rejects for tests. The message format is Node's
  // ("Expected values to be strictly equal"), because a test's output is what
  // someone reads.
  function AssertionError(opts) {
    opts = opts || {};
    this.message = opts.message || 'Assertion failed';
    this.actual = opts.actual;
    this.expected = opts.expected;
    this.operator = opts.operator || 'fail';
    this.name = 'AssertionError';
    this.code = 'ERR_ASSERTION';
    if (Error.captureStackTrace) Error.captureStackTrace(this, AssertionError);
  }
  AssertionError.prototype = Object.create(Error.prototype);
  AssertionError.prototype.constructor = AssertionError;
  AssertionError.prototype.toString = function () {
    return this.name + ' [' + this.code + ']: ' + this.message;
  };

  function fail(message, actual, expected, operator) {
    throw new AssertionError({message: message, actual: actual, expected: expected, operator: operator});
  }

  function show(v) {
    return utilInspect(v);
  }

  function assertOk(value, message) {
    if (!value) {
      fail(message || 'The expression evaluated to a falsy value: ' + show(value), true, value, '==');
    }
  }
  assertOk.ok = assertOk;
  assertOk.AssertionError = AssertionError;
  assertOk.fail = function (message) {
    fail(message === undefined ? 'Failed' : String(message), undefined, undefined, 'fail');
  };
  assertOk.equal = function (a, b, message) {
    if (a != b) fail(message || show(a) + ' == ' + show(b), a, b, '==');
  };
  assertOk.notEqual = function (a, b, message) {
    if (a == b) fail(message || show(a) + ' != ' + show(b), a, b, '!=');
  };
  assertOk.strictEqual = function (a, b, message) {
    if (!Object.is(a, b)) {
      fail(message || 'Expected values to be strictly equal:\n\n' + show(a) + ' !== ' + show(b), a, b, 'strictEqual');
    }
  };
  assertOk.notStrictEqual = function (a, b, message) {
    if (Object.is(a, b)) fail(message || 'Expected values to be strictly unequal', a, b, 'notStrictEqual');
  };
  assertOk.deepStrictEqual = function (a, b, message) {
    if (!isDeepStrictEqual(a, b)) {
      fail(message || 'Expected values to be strictly deep-equal:\n\n' + show(a) + '\n' + show(b), a, b, 'deepStrictEqual');
    }
  };
  assertOk.deepEqual = assertOk.deepStrictEqual;
  assertOk.notDeepStrictEqual = function (a, b, message) {
    if (isDeepStrictEqual(a, b)) fail(message || 'Expected values to not be deep-equal', a, b, 'notDeepStrictEqual');
  };
  assertOk.throws = function (fn, expected, message) {
    if (typeof expected === 'string') {
      message = expected;
      expected = null;
    }
    var threw = null;
    try {
      fn();
    } catch (e) {
      threw = e;
    }
    if (!threw) fail(message || 'Missing expected exception.', undefined, undefined, 'throws');
    if (expected instanceof RegExp && !expected.test(String(threw.message))) {
      fail(message || 'The error message "' + threw.message + '" does not match ' + String(expected), threw, expected, 'throws');
    }
    if (expected instanceof Function && !(threw instanceof expected)) {
      fail(message || 'The error is not an instance of ' + expected.name, threw, expected, 'throws');
    }
    return threw;
  };
  assertOk.rejects = function (promiseOrFn, expected, message) {
    if (typeof expected === 'string') {
      message = expected;
      expected = null;
    }
    var p = typeof promiseOrFn === 'function' ? promiseOrFn() : promiseOrFn;
    if (!p || typeof p.then !== 'function') {
      return Promise.reject(new AssertionError({message: 'The argument must be a promise', operator: 'rejects'}));
    }
    return p.then(
      function () {
        fail(message || 'Missing expected rejection.', undefined, undefined, 'rejects');
      },
      function (err) {
        if (expected instanceof RegExp && !expected.test(String(err && err.message))) {
          fail(message || 'The error message does not match ' + String(expected), err, expected, 'rejects');
        }
        return err;
      }
    );
  };
  assertOk.doesNotThrow = function (fn, message) {
    try {
      fn();
    } catch (e) {
      fail(message || 'Got unwanted exception: ' + (e && e.message), e, undefined, 'doesNotThrow');
    }
  };
  assertOk.match = function (s, re, message) {
    if (!re.test(String(s))) fail(message || 'The input did not match ' + String(re), s, re, 'match');
  };
  assertOk.ifError = function (err) {
    if (err) throw err instanceof Error ? err : new Error(String(err));
  };
  assertOk.strict = assertOk;
  var assertMod = assertOk;

