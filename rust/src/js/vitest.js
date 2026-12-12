// The vitest API the runtime provides. A test file imports describe/it/expect
// from 'vitest' and this module answers — vitest itself needs a Node process,
// which is the thing this runtime exists to replace.
//
// Registration is synchronous; the driver that imports the test file calls
// __aetoxVitest.run() afterwards and gets one plain object back.

const root = {
  name: '',
  tests: [],
  children: [],
  before: [],
  after: [],
  beforeAll: [],
  afterAll: [],
  parent: null,
}
let current = root

function describe(name, fn) {
  const suite = {
    name: String(name),
    tests: [],
    children: [],
    before: [],
    after: [],
    beforeAll: [],
    afterAll: [],
    parent: current,
  }
  current.children.push(suite)
  const prev = current
  current = suite
  try {
    fn()
  } finally {
    current = prev
  }
}

function register(name, fn, timeout) {
  if (typeof fn !== 'function') {
    throw new Error('test ' + JSON.stringify(String(name)) + ' needs a function')
  }
  current.tests.push({ name: String(name), fn, timeout: timeout || 5000 })
}

// it.each runs the same test once per row, with the row spread into its
// arguments — the table form vitest accepts.
function each(rows) {
  return (name, fn, timeout) => {
    rows.forEach((row, i) => {
      const args = Array.isArray(row) ? row : [row]
      const label = typeof name === 'function' ? name(...args) : name + ' [' + (i + 1) + ']'
      register(label, () => fn(...args), timeout)
    })
  }
}

const it = Object.assign(register, { each, skip: () => {}, only: register })
const test = it

function hook(list) {
  return (fn) => {
    if (typeof fn !== 'function') throw new Error('a hook needs a function')
    current[list].push(fn)
  }
}
const beforeEach = hook('before')
const afterEach = hook('after')
const beforeAll = hook('beforeAll')
const afterAll = hook('afterAll')

// onTestFinished registers a callback on the test that is running; runSuite
// calls it when that test ends, whatever the outcome. onTestFailed is the same
// registration but only fires on a failure. Both are per-test (the real runner
// keeps them on the test task, @vitest/runner chunk-artifact.js:772-801) and
// calling either outside a test is an error there too.
let activeTest = null

function testHook(name, list) {
  return (fn, timeout) => {
    if (typeof fn !== 'function') throw new Error(name + ' needs a function')
    if (!activeTest) throw new Error('Hook ' + name + '() can only be called inside a test')
    activeTest[list].push({ fn, timeout })
  }
}
const onTestFinished = testHook('onTestFinished', 'finished')
const onTestFailed = testHook('onTestFailed', 'failed')

// ---------------------------------------------------------------- expect

function show(v) {
  try {
    if (typeof v === 'string') return JSON.stringify(v)
    if (typeof v === 'function') return v.name ? '[function ' + v.name + ']' : '[function]'
    if (v && typeof v === 'object') {
      const s = JSON.stringify(v)
      return s && s.length > 200 ? s.slice(0, 200) + '…' : s
    }
    return String(v)
  } catch {
    return Object.prototype.toString.call(v)
  }
}

function deepEqual(a, b) {
  if (hasAsym(b)) return matchesAsym(a, b)
  if (hasAsym(a)) return matchesAsym(b, a)
  if (Object.is(a, b)) return true
  if (typeof a !== typeof b) return false
  if (a === null || b === null || typeof a !== 'object') return false
  if (Array.isArray(a) !== Array.isArray(b)) return false
  const ka = Object.keys(a)
  const kb = Object.keys(b)
  if (ka.length !== kb.length) return false
  for (const k of ka) {
    if (!Object.prototype.hasOwnProperty.call(b, k)) return false
    if (!deepEqual(a[k], b[k])) return false
  }
  return true
}

// ------------------------------------------------------- asymmetric matchers
//
// expect.any(String) and its siblings describe a value instead of being one:
// comparing them as objects would fail on the description's own keys, so every
// comparison here asks what the description wants before it compares anything.

function hasAsym(v) {
  return !!(
    v &&
    typeof v === 'object' &&
    (v.__custom ||
      v.__any ||
      v.__anything ||
      v.__arrayContaining ||
      v.__objectContaining ||
      v.__stringContaining ||
      v.__stringMatching)
  )
}

function matchesAsym(actual, want) {
  if (want.__custom) {
    const fn = customMatchers[want.__custom]
    if (typeof fn !== 'function') return false
    const result = fn.call(matcherState(false, ''), actual, ...(want.__sample || []))
    if (result && typeof result.then === 'function') return false
    const pass = !!(result && result.pass)
    return want.__not ? !pass : pass
  }
  if (want.__anything) return actual !== null && actual !== undefined
  if (want.__any) {
    const C = want.__any
    switch (C) {
      case String:
        return typeof actual === 'string' || actual instanceof String
      case Number:
        return typeof actual === 'number' || actual instanceof Number
      case Boolean:
        return typeof actual === 'boolean' || actual instanceof Boolean
      case Function:
        return typeof actual === 'function'
      case Object:
        return typeof actual === 'object' && actual !== null
      case Array:
        return Array.isArray(actual)
      case Symbol:
        return typeof actual === 'symbol'
      case BigInt:
        return typeof actual === 'bigint'
      default:
        return actual instanceof C
    }
  }
  if (want.__stringContaining) {
    return typeof actual === 'string' && actual.includes(want.__stringContaining)
  }
  if (want.__stringMatching) {
    return typeof actual === 'string' && new RegExp(want.__stringMatching).test(actual)
  }
  if (want.__arrayContaining) {
    const items = want.__arrayContaining
    return (
      actual != null &&
      items.every((w) => Array.from(actual).some((a) => deepEqual(a, w)))
    )
  }
  if (want.__objectContaining) {
    const shape = want.__objectContaining
    return (
      actual != null &&
      Object.keys(shape).every((k) => deepEqual(actual[k], shape[k]))
    )
  }
  return false
}

// subset is toMatchObject's rule: every key it names must match, keys it does
// not name are the actual value's own business.
function subset(actual, want) {
  if (hasAsym(want)) return matchesAsym(actual, want)
  if (want === null || typeof want !== 'object') return Object.is(actual, want) || deepEqual(actual, want)
  if (typeof actual !== 'object' || actual === null) return false
  if (Array.isArray(want)) {
    if (!Array.isArray(actual) || actual.length !== want.length) return false
    return want.every((v, i) => subset(actual[i], v))
  }
  return Object.keys(want).every((k) => subset(actual[k], want[k]))
}

function callsOf(actual) {
  if (actual && actual.mock && Array.isArray(actual.mock.calls)) return actual.mock.calls
  throw new Error('expected a spy, got ' + show(actual))
}

// A property path in the form vitest accepts: 'a.b', 'a[0].b', or already an
// array of keys.
function propPath(path) {
  if (Array.isArray(path)) return path
  return String(path)
    .replace(/\[(\d+)\]/g, '.$1')
    .split('.')
    .filter((s) => s !== '')
}

// ------------------------------------------------------- custom matchers
//
// expect.extend is what @testing-library/jest-dom calls while it loads: it
// hands over a name -> function map, and each function is called with the
// actual value and its own arguments, `this` being the state it reads. The
// contract is @vitest/expect/dist/index.js:1821-1949 (getMatcherState and
// JestExtendPlugin): the matcher returns { pass, message }, `pass` is the
// positive verdict, and the runner inverts it for .not.
const customMatchers = Object.create(null)

function matcherHint(name, received, expected, options) {
  const n = String(name || '')
  const call = n.indexOf('(') >= 0 ? n : n + '()'
  const recv = received === undefined || received === '' ? 'received' : String(received)
  const exp = expected === undefined || expected === '' ? '' : ', ' + String(expected)
  let hint = 'expect(' + recv + exp + ')' + call
  if (options && options.isNot) hint += ' // not'
  return hint
}

function printWithType(name, value, print) {
  const type = value === null ? 'null' : Array.isArray(value) ? 'array' : typeof value
  const hasType = type !== 'null' && type !== 'undefined' ? name + ' has type:  ' + type + '\n' : ''
  return hasType + name + ' has value: ' + print(value)
}

// matcherState is the `this` a custom matcher reads. The names are the ones
// getMatcherState puts on its state; jest-dom touches isNot, equals and utils
// (matcherHint, printExpected, printReceived, printWithType, RECEIVED_COLOR,
// EXPECTED_COLOR, stringify, diff).
function matcherState(negated, promise) {
  const plain = (v) => String(v)
  return {
    isNot: negated,
    promise: promise || '',
    equals: (a, b) => deepEqual(a, b),
    currentTestName: '',
    testPath: '',
    customTesters: [],
    utils: {
      EXPECTED_COLOR: plain,
      RECEIVED_COLOR: plain,
      INVERTED_COLOR: plain,
      BOLD_WEIGHT: plain,
      DIM_COLOR: plain,
      diff: (a, b) => show(a) + ' !== ' + show(b),
      matcherHint,
      printExpected: show,
      printReceived: show,
      printWithType,
      stringify: show,
      iterableEquality: (a, b) => deepEqual(a, b),
      subsetEquality: (a, b) => subset(a, b),
    },
  }
}

// settleCustom is the source's rule (JestExtendPlugin): throw when the pass
// verdict disagrees with the polarity. A matcher that returns a thenable is
// awaited first; the source does the same.
function settleCustom(actual, negated, result) {
  const pass = !!(result && result.pass)
  if (negated ? pass : !pass) {
    const message =
      result && typeof result.message === 'function'
        ? result.message()
        : result && result.message !== undefined
          ? String(result.message)
          : 'expected ' + show(actual) + (negated ? ' not to match' : ' to match')
    throw new Error(String(message || 'the matcher failed'))
  }
}

function addCustomMatchers(api, actual, negated) {
  for (const name of Object.keys(customMatchers)) {
    api[name] = (...args) => {
      const result = customMatchers[name].call(matcherState(negated, ''), actual, ...args)
      if (result && typeof result.then === 'function') {
        return result.then((settled) => settleCustom(actual, negated, settled))
      }
      settleCustom(actual, negated, result)
    }
  }
}

function matchers(actual, negated) {
  const verdict = (ok, message) => {
    if (negated ? ok : !ok) {
      throw new Error((negated ? 'expected not: ' : '') + message)
    }
  }
  const capture = (fn) => {
    try {
      fn()
      return null
    } catch (e) {
      return e
    }
  }
  const api = {
    toBe: (want) => verdict(Object.is(actual, want), 'expected ' + show(actual) + ' to be ' + show(want)),
    toEqual: (want) => verdict(deepEqual(actual, want), 'expected ' + show(actual) + ' to equal ' + show(want)),
    toBeTruthy: () => verdict(!!actual, 'expected ' + show(actual) + ' to be truthy'),
    toBeFalsy: () => verdict(!actual, 'expected ' + show(actual) + ' to be falsy'),
    toBeNull: () => verdict(actual === null, 'expected ' + show(actual) + ' to be null'),
    toBeUndefined: () => verdict(actual === undefined, 'expected ' + show(actual) + ' to be undefined'),
    toBeDefined: () => verdict(actual !== undefined, 'expected value to be defined'),
    toBeNaN: () => verdict(Number.isNaN(actual), 'expected ' + show(actual) + ' to be NaN'),
    toBeGreaterThan: (n) => verdict(actual > n, 'expected ' + show(actual) + ' > ' + show(n)),
    toBeGreaterThanOrEqual: (n) => verdict(actual >= n, 'expected ' + show(actual) + ' >= ' + show(n)),
    toBeLessThan: (n) => verdict(actual < n, 'expected ' + show(actual) + ' < ' + show(n)),
    toBeLessThanOrEqual: (n) => verdict(actual <= n, 'expected ' + show(actual) + ' <= ' + show(n)),
    toContain: (x) =>
      verdict(
        actual != null && (typeof actual === 'string' ? actual.includes(x) : Array.from(actual).some((v) => deepEqual(v, x))),
        'expected ' + show(actual) + ' to contain ' + show(x),
      ),
    toHaveLength: (n) =>
      verdict(actual != null && actual.length === n, 'expected length ' + show(n) + ', got ' + show(actual && actual.length)),
    toMatch: (re) => verdict(typeof actual === 'string' && new RegExp(re).test(actual), 'expected ' + show(actual) + ' to match ' + String(re)),
    toBeInstanceOf: (c) => verdict(actual instanceof c, 'expected ' + show(actual) + ' to be an instance of ' + (c && c.name)),
    toThrow: (want) => {
      const err = capture(actual)
      if (want === undefined) {
        verdict(err !== null, 'expected the function to throw')
        return
      }
      const message = err ? String(err.message || err) : ''
      const ok = err !== null && (typeof want === 'string' ? message.includes(want) : want instanceof RegExp ? want.test(message) : err === want)
      verdict(ok, 'expected the function to throw ' + show(want) + ', got ' + (err ? show(message) : 'no error'))
    },
    toThrowError: (want) => matchers(actual, negated).toThrow(want),
    toStrictEqual: (want) => matchers(actual, negated).toEqual(want),
    toMatchObject: (want) => verdict(subset(actual, want), 'expected ' + show(actual) + ' to match ' + show(want)),
    toContainEqual: (x) =>
      verdict(
        actual != null && Array.from(actual).some((v) => deepEqual(v, x)),
        'expected ' + show(actual) + ' to contain an item equal to ' + show(x),
      ),
    toBeCloseTo: (n, digits) => {
      const d = digits === undefined ? 2 : digits
      verdict(Math.abs(actual - n) < Math.pow(10, -d) / 2, 'expected ' + show(actual) + ' to be close to ' + show(n))
    },
    toBeTypeOf: (t) => verdict(typeof actual === t, 'expected ' + show(actual) + ' to be of type ' + t),
    toHaveProperty: (path, ...want) => {
      let cur = actual
      let found = true
      for (const k of propPath(path)) {
        if (cur === null || cur === undefined || !(k in Object(cur))) {
          found = false
          break
        }
        cur = cur[k]
      }
      if (!found) {
        verdict(false, 'expected ' + show(actual) + ' to have property ' + show(path))
        return
      }
      if (want.length > 0) {
        verdict(deepEqual(cur, want[0]), 'expected property ' + show(path) + ' to be ' + show(want[0]) + ', got ' + show(cur))
      } else {
        verdict(true, '')
      }
    },
    toHaveBeenCalled: () => {
      const calls = callsOf(actual)
      verdict(calls.length > 0, 'expected the spy to have been called, it was not')
    },
    toHaveBeenCalledTimes: (n) => {
      const calls = callsOf(actual)
      verdict(calls.length === n, 'expected ' + n + ' call(s), got ' + calls.length)
    },
    toHaveBeenCalledOnce: () => {
      const calls = callsOf(actual)
      verdict(calls.length === 1, 'expected 1 call, got ' + calls.length)
    },
    toHaveBeenCalledWith: (...want) => {
      const calls = callsOf(actual)
      verdict(calls.some((c) => deepEqual(c, want)), 'expected a call with ' + show(want) + ', calls were ' + show(calls))
    },
    toHaveBeenLastCalledWith: (...want) => {
      const calls = callsOf(actual)
      verdict(calls.length > 0 && deepEqual(calls[calls.length - 1], want), 'expected the last call to be ' + show(want) + ', got ' + show(calls[calls.length - 1]))
    },
    toHaveBeenNthCalledWith: (n, ...want) => {
      const calls = callsOf(actual)
      verdict(!!calls[n - 1] && deepEqual(calls[n - 1], want), 'expected call ' + n + ' to be ' + show(want) + ', got ' + show(calls[n - 1]))
    },
    toHaveBeenCalledExactlyOnceWith: (...want) => {
      const calls = callsOf(actual)
      verdict(calls.length === 1 && deepEqual(calls[0], want), 'expected exactly one call with ' + show(want) + ', got ' + show(calls))
    },
    get not() {
      return matchers(actual, !negated)
    },
    get resolves() {
      return asyncMatchers(actual, negated, false)
    },
    get rejects() {
      return asyncMatchers(actual, negated, true)
    },
  }
  addCustomMatchers(api, actual, negated)
  return api
}

// resolves/rejects settle the promise first and hand the value — or the
// rejection — to the same matchers; only the timing differs, so a test that
// awaits the assertion reads the same as the synchronous kind.
function asyncMatchers(thenable, negated, wantRejection) {
  return new Proxy(
    {},
    {
      get(_target, name) {
        if (typeof name !== 'string') return undefined
        return async (...args) => {
          let value
          let err = null
          try {
            value = await thenable
          } catch (e) {
            err = e
          }
          if (wantRejection) {
            if (negated) {
              if (err !== null) throw new Error('expected the promise not to reject')
              return
            }
            if (err === null) throw new Error('expected the promise to reject, it resolved to ' + show(value))
            // .rejects.toThrow(msg) asks about the rejection reason, not about a
            // function: toThrow's own contract is "this call throws", so the
            // reason is handed to it as a call that does exactly that.
            const target = name === 'toThrow' || name === 'toThrowError' ? () => { throw err } : err
            return matchers(target, false)[name](...args)
          }
          if (err !== null) throw err
          return matchers(value, negated)[name](...args)
        }
      },
    },
  )
}

function expect(actual) {
  return matchers(actual, false)
}
expect.any = (ctor) => ({ __any: ctor })
expect.anything = () => ({ __anything: true })
expect.objectContaining = (obj) => ({ __objectContaining: obj })
expect.arrayContaining = (arr) => ({ __arrayContaining: arr })
expect.stringContaining = (s) => ({ __stringContaining: String(s) })
expect.stringMatching = (re) => ({ __stringMatching: re })
expect.not = {}

// extend installs a custom matcher under its own name, and beside it the
// asymmetric form the source also installs (expect.toBeFoo(sample) inside
// toEqual, and expect.not.toBeFoo).
function extend(extensions) {
  if (!extensions || typeof extensions !== 'object') {
    throw new Error('expect.extend needs an object of matchers')
  }
  for (const name of Object.keys(extensions)) {
    const fn = extensions[name]
    if (typeof fn !== 'function') {
      throw new Error('expect.extend: ' + JSON.stringify(name) + ' is not a function')
    }
    customMatchers[name] = fn
    Object.defineProperty(expect, name, {
      configurable: true,
      enumerable: true,
      value: (...sample) => ({ __custom: name, __sample: sample, __not: false }),
      writable: true,
    })
    expect.not[name] = (...sample) => ({ __custom: name, __sample: sample, __not: true })
  }
}
expect.extend = extend

// ---------------------------------------------------------------- mocks

// Every mock this file hands out, which is what makes the three all-mocks
// calls in vi possible: @vitest/spy registers each one the same way (:36-37)
// and walks the set (:467-477).
const registeredMocks = new Set()

// The restore callbacks spyOn registers, which is what vi.restoreAllMocks walks
// (@vitest/spy/dist/index.js:12-14, 467-472). It puts the method back and leaves
// the spy's history alone — unlike mockRestore on the mock itself.
const MOCK_RESTORE = new Set()

function makeSpy(impl) {
  const calls = []
  const results = []
  // once is the queue mockImplementationOnce fills: one implementation, used by
  // the next call and dropped (@vitest/spy/dist/index.js:90-97, 118-125).
  const once = []
  let current = impl
  const spy = function (...args) {
    calls.push(args)
    const next = once.length ? once.shift() : current
    try {
      const value = next ? next.apply(this, args) : undefined
      results.push({ type: 'return', value })
      return value
    } catch (e) {
      results.push({ type: 'throw', value: e })
      throw e
    }
  }
  spy.mock = { calls, results }
  spy._isMockFunction = true
  registeredMocks.add(spy)
  spy.mockImplementation = (fn) => {
    current = fn
    return spy
  }
  spy.mockImplementationOnce = (fn) => {
    once.push(fn)
    return spy
  }
  spy.mockReturnValue = (v) => spy.mockImplementation(() => v)
  spy.mockReturnValueOnce = (v) => spy.mockImplementationOnce(() => v)
  spy.mockResolvedValue = (v) => spy.mockImplementation(() => Promise.resolve(v))
  spy.mockResolvedValueOnce = (v) => spy.mockImplementationOnce(() => Promise.resolve(v))
  // Rejected takes the value as it stands, the way the source does: an Error
  // stays an Error and anything else is the rejection reason.
  spy.mockRejectedValue = (v) => spy.mockImplementation(() => Promise.reject(v))
  spy.mockRejectedValueOnce = (v) => spy.mockImplementationOnce(() => Promise.reject(v))
  spy.mockReturnThis = () => spy.mockImplementation(function () { return this })
  spy.mockClear = () => {
    calls.length = 0
    results.length = 0
    return spy
  }
  // vitest keeps a vi.fn(impl)'s implementation through a reset: measured on
  // vitest 4.1.12, a vi.fn(() => 7) still answers 7 after resetAllMocks, which
  // is what @vitest/spy/dist/index.js:151-157 decides through
  // resetToMockImplementation. Clearing it here made the suite's resets a lie.
  spy.mockReset = () => {
    spy.mockClear()
    once.length = 0
    current = impl
    return spy
  }
  return spy
}

function spyOn(obj, key) {
  const original = obj[key]
  const spy = makeSpy(original)
  // mockRestore is mockReset first, then the original back in place
  // (@vitest/spy/dist/index.js:158-161). vi.restoreAllMocks() is a different
  // path: it runs the restore callback alone (:467-472), so a spy keeps the
  // call history it collected — measured on vitest 4.1.12.
  spy.mockRestore = () => {
    spy.mockReset()
    obj[key] = original
  }
  MOCK_RESTORE.add(() => {
    obj[key] = original
  })
  obj[key] = spy
  return spy
}

// ------------------------------------------------------------ fake timers
//
// A test that waits on a timer would take real seconds; with the clock under
// the test's control it takes none. setTimeout, clearTimeout and Date.now are
// swapped for the duration and put back by useRealTimers.

let clock = null

// fakeDate is set by setSystemTime when only Date is faked; useRealTimers puts
// the real Date.now back and clears it.
let fakeDate = null

function installFakeTimers() {
  if (clock) return
  const real = {
    setTimeout: globalThis.setTimeout,
    clearTimeout: globalThis.clearTimeout,
    now: Date.now,
  }
  const queue = new Map()
  let seq = 0
  let now = Date.now()
  globalThis.setTimeout = (fn, ms, ...args) => {
    const id = ++seq
    queue.set(id, { id, at: now + (ms || 0), fn, args })
    return id
  }
  globalThis.clearTimeout = (id) => {
    queue.delete(id)
  }
  Date.now = () => now
  clock = { real, queue, read: () => now, write: (v) => (now = v) }
}

function advanceTimers(ms) {
  if (!clock) throw new Error('vi.advanceTimersByTime needs vi.useFakeTimers first')
  const target = clock.read() + ms
  for (;;) {
    let next = null
    for (const t of clock.queue.values()) {
      if (t.at <= target && (!next || t.at < next.at || (t.at === next.at && t.id < next.id))) next = t
    }
    if (!next) break
    clock.queue.delete(next.id)
    clock.write(next.at)
    next.fn(...next.args)
  }
  clock.write(target)
}

// advanceTimersByTimeAsync is not a faster advanceTimers: the real vitest runs
// each callback and then waits on originalSetTimeout before the next one
// (vitest/dist/chunks/test.DNmyFkvJ.js:2541-2553, 3273-3275), so a promise a
// callback awaited settles before the following timer fires.
async function advanceTimersAsync(ms) {
  if (!clock) throw new Error('vi.advanceTimersByTimeAsync needs vi.useFakeTimers first')
  const target = clock.read() + ms
  const yieldTurn = () => new Promise((resolve) => clock.real.setTimeout(resolve, 0))
  for (;;) {
    let next = null
    for (const t of clock.queue.values()) {
      if (t.at <= target && (!next || t.at < next.at || (t.at === next.at && t.id < next.id))) next = t
    }
    if (!next) break
    clock.queue.delete(next.id)
    clock.write(next.at)
    next.fn(...next.args)
    await yieldTurn()
  }
  clock.write(target)
}

// setSystemTime moves the clock when time is faked, and otherwise fakes Date
// alone (vitest/dist/chunks/test.DNmyFkvJ.js:3316-3322): measured, Date.now()
// answers the fixed date after a bare setSystemTime with real timers.
function setSystemTime(value) {
  const ms = value instanceof Date ? value.getTime() : Number(value)
  if (!Number.isFinite(ms)) return
  if (clock) {
    clock.write(ms)
    return
  }
  if (!fakeDate) fakeDate = { real: Date.now }
  Date.now = () => ms
}

function useRealTimers() {
  if (clock) {
    globalThis.setTimeout = clock.real.setTimeout
    globalThis.clearTimeout = clock.real.clearTimeout
    Date.now = clock.real.now
    clock = null
  }
  if (fakeDate) {
    Date.now = fakeDate.real
    fakeDate = null
  }
}

// vi.mock replaces a module before it is imported. Our loader is static, so a
// registration that arrives while the file is being evaluated is too late to
// change what was already imported; the runner hoists these by pre-scanning the
// file, and this registry is where the answer lands.
const mockRegistry = new Map()

// stubGlobal puts a global in place and unstubAllGlobals puts it back. "It was
// not there at all" is remembered as well as its value: code that asks
// `name in globalThis` sees a different world from code that reads undefined.
const stubs = new Map()
function unstub() {
  for (const [name, was] of stubs) {
    if (was.had) globalThis[name] = was.was
    else delete globalThis[name]
  }
  stubs.clear()
}

// poll is waitFor and waitUntil: the callback is retried until the wait's own
// timeout runs out. Under fake timers the clock is moved by hand, because
// waiting on a timer that only the test can advance would hang that test.
async function poll(fn, opts, untilTruthy) {
  const timeout = (opts && opts.timeout) || 1000
  const interval = (opts && opts.interval) || 50
  const deadline = Date.now() + timeout
  let last = null
  for (;;) {
    try {
      const v = await fn()
      if (!untilTruthy || v) return v
      last = new Error('waitUntil: the callback kept returning a falsy value')
    } catch (e) {
      last = e
    }
    if (Date.now() >= deadline) throw last
    if (clock) {
      advanceTimers(interval)
      await Promise.resolve()
    } else {
      await new Promise((r) => setTimeout(r, interval))
    }
  }
}

const vi = {
  fn: (impl) => makeSpy(impl),
  spyOn,
  mock: (spec, factory) => {
    mockRegistry.set(spec, factory)
  },
  doMock: (spec, factory) => {
    mockRegistry.set(spec, factory)
  },
  unmock: (spec) => {
    mockRegistry.delete(spec)
  },
  mocked: (v) => v,
  isMockFunction: (fn) => typeof fn === 'function' && fn._isMockFunction === true,
  clearAllMocks: () => {
    for (const m of registeredMocks) m.mockClear()
  },
  resetAllMocks: () => {
    for (const m of registeredMocks) m.mockReset()
  },
  restoreAllMocks: () => {
    for (const restore of MOCK_RESTORE) restore()
    MOCK_RESTORE.clear()
  },
  importActual: (path) => import(path),
  setSystemTime,
  useFakeTimers: installFakeTimers,
  advanceTimersByTime: advanceTimers,
  advanceTimersByTimeAsync: advanceTimersAsync,
  runOnlyPendingTimers: () => advanceTimers(0),
  useRealTimers,
  stubGlobal: (name, value) => {
    if (!stubs.has(name)) stubs.set(name, { had: name in globalThis, was: globalThis[name] })
    globalThis[name] = value
    return vi
  },
  unstubGlobals: () => unstub(),
  unstubAllGlobals: () => unstub(),
  hoisted: (fn) => fn(),
  waitFor: (fn, opts) => poll(fn, opts, false),
  waitUntil: (fn, opts) => poll(fn, opts, true),
  // A file's module graph is evaluated once and stays; re-running a module
  // inside the file would keep the old state and make the next assertion a lie,
  // so this names the limit instead of pretending to reset anything.
  resetModules: () => {
    throw new Error(
      "vi.resetModules: this runtime evaluates a file's module graph once. Run the file on its own instead of re-importing a module inside it.",
    )
  },
}

// ---------------------------------------------------------------- running

function label(t, name) {
  return t.parent && t.parent.name ? label(t.parent, t.parent.name + ' > ' + name) : name
}

function fullName(suite, testName) {
  const parts = [testName]
  let s = suite
  while (s && s.name) {
    parts.unshift(s.name)
    s = s.parent
  }
  return parts.join(' > ')
}

// The guard around one test must not be a fake timer. A test that calls
// vi.useFakeTimers and then waits forever would freeze the very clock that is
// meant to end it, and the run hangs with no name on it — captured here, at
// load, so the swap cannot reach it.
const realSetTimeout = globalThis.setTimeout

function withTimeout(fn, ms) {
  return new Promise((resolve, reject) => {
    const timer = realSetTimeout(() => reject(new Error('timed out after ' + ms + ' ms')), ms)
    Promise.resolve()
      .then(fn)
      .then(
        (v) => {
          clearTimeout(timer)
          resolve(v)
        },
        (e) => {
          clearTimeout(timer)
          reject(e)
        },
      )
  })
}

// runSuite carries both hook chains down: beforeEach outermost first, afterEach
// innermost first, which is the order vitest runs them in. The before chain used
// to be inherited and the after chain not, so a hook registered at the top of a
// file — @testing-library/svelte's cleanup is one — never ran inside a describe:
// the previous test's DOM stayed in the document and the next getByText found two.
// afterEach also runs when the test failed, or a cleanup hook is skipped exactly
// when the DOM is already dirty.
async function runSuite(suite, inheritedBefore, inheritedAfter, out) {
  for (const fn of suite.beforeAll) await fn()
  const before = inheritedBefore.concat(suite.before)
  const after = suite.after.concat(inheritedAfter)
  for (const t of suite.tests) {
    const name = fullName(suite, t.name)
    let failure = null
    // The test's own end hooks: onTestFinished runs after afterEach whatever
    // the outcome, onTestFailed only when the test failed, and both newest
    // first ("stack") — @vitest/runner chunk-artifact.js:2939-2990, 2573-2605.
    const hooks = { finished: [], failed: [] }
    activeTest = hooks
    try {
      for (const fn of before) await fn()
      await withTimeout(t.fn, t.timeout)
    } catch (e) {
      failure = String((e && e.message) || e)
    }
    for (const fn of after) {
      try {
        await fn()
      } catch (e) {
        if (!failure) failure = 'afterEach: ' + String((e && e.message) || e)
      }
    }
    for (const h of hooks.finished.slice().reverse()) {
      try {
        await withTimeout(h.fn, h.timeout || 5000)
      } catch (e) {
        if (!failure) failure = 'onTestFinished: ' + String((e && e.message) || e)
      }
    }
    if (failure) {
      for (const h of hooks.failed.slice().reverse()) {
        try {
          await withTimeout(h.fn, h.timeout || 5000)
        } catch (e) {
          // the test has already failed; a throwing onTestFailed must not
          // replace the reason the test failed
        }
      }
    }
    activeTest = null
    if (failure) {
      out.failed++
      out.failures.push({ name, message: failure })
      out.flat.push({ name, ok: false, message: failure })
    } else {
      out.passed++
      out.flat.push({ name, ok: true })
    }
  }
  for (const child of suite.children) await runSuite(child, before, after, out)
  for (const fn of suite.afterAll) await fn()
}

// A mocked module is built as CommonJS and reads vi from here: the factory a
// test wrote runs inside that module, and a vi.mock factory is expected to be
// able to call vi.fn().
globalThis.__aetoxVi = { vi }

globalThis.__aetoxVitest = {
  run: async () => {
    const out = { passed: 0, failed: 0, failures: [], flat: [] }
    await runSuite(root, [], [], out)
    return out
  },
}

export {
  describe,
  it,
  test,
  expect,
  beforeEach,
  afterEach,
  beforeAll,
  afterAll,
  vi,
  onTestFinished,
  onTestFailed,
}
export default {
  describe,
  it,
  test,
  expect,
  beforeEach,
  afterEach,
  beforeAll,
  afterAll,
  vi,
  onTestFinished,
  onTestFailed,
}
