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
    (v.__any ||
      v.__anything ||
      v.__arrayContaining ||
      v.__objectContaining ||
      v.__stringContaining ||
      v.__stringMatching)
  )
}

function matchesAsym(actual, want) {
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
  return {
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

// ---------------------------------------------------------------- mocks

function makeSpy(impl) {
  const calls = []
  const results = []
  let current = impl
  const spy = function (...args) {
    calls.push(args)
    try {
      const value = current ? current.apply(this, args) : undefined
      results.push({ type: 'return', value })
      return value
    } catch (e) {
      results.push({ type: 'throw', value: e })
      throw e
    }
  }
  spy.mock = { calls, results }
  spy.mockImplementation = (fn) => {
    current = fn
    return spy
  }
  spy.mockReturnValue = (v) => {
    current = () => v
    return spy
  }
  spy.mockResolvedValue = (v) => {
    current = () => Promise.resolve(v)
    return spy
  }
  spy.mockClear = () => {
    calls.length = 0
    results.length = 0
    return spy
  }
  spy.mockReset = () => {
    spy.mockClear()
    current = impl
    return spy
  }
  return spy
}

function spyOn(obj, key) {
  const original = obj[key]
  const spy = makeSpy(original)
  spy.mockRestore = () => {
    obj[key] = original
  }
  obj[key] = spy
  return spy
}

// ------------------------------------------------------------ fake timers
//
// A test that waits on a timer would take real seconds; with the clock under
// the test's control it takes none. setTimeout, clearTimeout and Date.now are
// swapped for the duration and put back by useRealTimers.

let clock = null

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

function useRealTimers() {
  if (!clock) return
  globalThis.setTimeout = clock.real.setTimeout
  globalThis.clearTimeout = clock.real.clearTimeout
  Date.now = clock.real.now
  clock = null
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
  clearAllMocks: () => {},
  resetAllMocks: () => {},
  useFakeTimers: installFakeTimers,
  advanceTimersByTime: advanceTimers,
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

async function runSuite(suite, inherited, out) {
  for (const fn of suite.beforeAll) await fn()
  const before = inherited.concat(suite.before)
  for (const t of suite.tests) {
    const name = fullName(suite, t.name)
    try {
      for (const fn of before) await fn()
      await withTimeout(t.fn, t.timeout)
      for (const fn of suite.after) await fn()
      out.passed++
      out.flat.push({ name, ok: true })
    } catch (e) {
      out.failed++
      const message = String((e && e.message) || e)
      out.failures.push({ name, message })
      out.flat.push({ name, ok: false, message })
    }
  }
  for (const child of suite.children) await runSuite(child, before, out)
  for (const fn of suite.afterAll) await fn()
}

// A mocked module is built as CommonJS and reads vi from here: the factory a
// test wrote runs inside that module, and a vi.mock factory is expected to be
// able to call vi.fn().
globalThis.__aetoxVi = { vi }

globalThis.__aetoxVitest = {
  run: async () => {
    const out = { passed: 0, failed: 0, failures: [], flat: [] }
    await runSuite(root, [], out)
    return out
  },
}

export { describe, it, test, expect, beforeEach, afterEach, beforeAll, afterAll, vi }
export default { describe, it, test, expect, beforeEach, afterEach, beforeAll, afterAll, vi }
