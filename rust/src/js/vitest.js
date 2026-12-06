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
    get not() {
      return matchers(actual, !negated)
    },
  }
}

function expect(actual) {
  return matchers(actual, false)
}
expect.any = (ctor) => ({ __any: ctor })
expect.anything = () => ({ __anything: true })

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

function withTimeout(fn, ms) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('timed out after ' + ms + ' ms')), ms)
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

globalThis.__aetoxVitest = {
  run: async () => {
    const out = { passed: 0, failed: 0, failures: [], flat: [] }
    await runSuite(root, [], out)
    return out
  },
}

export { describe, it, test, expect, beforeEach, afterEach, beforeAll, afterAll, vi }
export default { describe, it, test, expect, beforeEach, afterEach, beforeAll, afterAll, vi }
