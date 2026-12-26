// The vitest API the runtime provides. A test file imports describe/it/expect
// from 'vitest' and this module answers — vitest itself needs a Node process,
// which is the thing this runtime exists to replace.
//
// Registration is synchronous; the driver that imports the test file calls
// __aetoxVitest.run() afterwards and gets one plain object back.

// ------------------------------------------------------------- the test tree
//
// Names and modes are the ones @vitest/runner 4.1.12 gives them. A suite and a
// test both carry a mode (run / only / skip / todo) taken from the chainable
// they were registered through, and `only` is settled after collection the way
// interpretTaskModes does it (chunk-artifact.js:920-1010).

// The runner's console is its own: a test that watches `process.stdout` does not see it.
globalThis.__aetoxStd = null

const MODE_RUN = 'run'
const MODE_ONLY = 'only'
const MODE_SKIP = 'skip'
const MODE_TODO = 'todo'

const root = {
  name: '',
  mode: MODE_RUN,
  tests: [],
  children: [],
  // tasks is tests and child suites in the order the file declared them, which
  // is the order vitest runs them in (runSuite, chunk-artifact.js:3104-3200).
  tasks: [],
  before: [],
  after: [],
  beforeAll: [],
  afterAll: [],
  parent: null,
}
let current = root

// parseArguments is the source's own reader (chunk-artifact.js:1680-1698): the
// handler may come second with options third, options may come second, and a
// third number is the older timeout spelling, which still works.
function parseArguments(optionsOrFn, timeoutOrTest) {
  if (timeoutOrTest != null && typeof timeoutOrTest === 'object') {
    throw new TypeError(
      'Signature "test(name, fn, { ... })" was deprecated in Vitest 3 and removed in Vitest 4. Please, provide options as a second argument instead.',
    )
  }
  let options = {}
  let handler
  if (typeof timeoutOrTest === 'number') options = { timeout: timeoutOrTest }
  else if (optionsOrFn && typeof optionsOrFn === 'object') options = optionsOrFn
  if (typeof optionsOrFn === 'function') {
    if (typeof timeoutOrTest === 'function') {
      throw new TypeError('Cannot use two functions as arguments. Please use the second argument for options.')
    }
    handler = optionsOrFn
  } else if (typeof timeoutOrTest === 'function') {
    handler = timeoutOrTest
  }
  return { options, handler }
}

function formatName(name) {
  return typeof name === 'string' ? name : typeof name === 'function' ? name.name || '<anonymous>' : String(name)
}

// ------------------------------------------------------------ each titles
//
// formatTitle (chunk-artifact.js:2169-2233) is the whole title rule, and this
// is it: `%s %d %i %f %j %o %O %c %%` consume the row's items in order, `%#`
// is the row index and `%$` the index + 1, `$name` / `$a.b` / `$0` read the
// row itself. A title with no placeholder is left exactly as written; a `%`
// placeholder with no item prints `undefined` (or `NaN` for the numeric ones).
// The printing itself is @vitest/utils (display.js:641-737).

const TITLE_PLACEHOLDER = /%[sdjifoOc%]/g

function isNegativeNaN(val) {
  if (!Number.isNaN(val)) return false
  const f64 = new Float64Array(1)
  f64[0] = val
  const u32 = new Uint32Array(f64.buffer)
  return u32[1] >>> 31 === 1
}

// objectAttr is the source's path reader (@vitest/utils/dist/helpers.js:213-226):
// 'a[3].b' walks a.3.b, and a missing step answers the fallback.
function objectAttr(source, path, fallback) {
  const paths = String(path).replace(/\[(\d+)\]/g, '.$1').split('.')
  let result = source
  for (const p of paths) {
    result = new Object(result)[p]
    if (result === undefined) return fallback
  }
  return result
}

function quoteString(s) {
  return (
    "'" +
    s
      .replace(/\\/g, '\\\\')
      .replace(/'/g, "\\'")
      .replace(/\n/g, '\\n')
      .replace(/\r/g, '\\r')
      .replace(/\t/g, '\\t') +
    "'"
  )
}

const IDENT_KEY = /^[A-Za-z_$][A-Za-z0-9_$]*$/

// inspectValue is util.inspect as far as a test title needs it: strings quoted
// with single quotes, arrays and objects with the spaces Node puts in, -0 and
// bigint spelled the way Node spells them.
function inspectValue(v, depth) {
  const d = depth || 0
  if (v === null) return 'null'
  const t = typeof v
  if (t === 'string') return quoteString(v)
  if (t === 'number') return Object.is(v, -0) ? '-0' : String(v)
  if (t === 'bigint') return String(v) + 'n'
  if (t === 'boolean' || t === 'undefined') return String(v)
  if (t === 'symbol') return String(v)
  if (t === 'function') return v.name ? '[Function: ' + v.name + ']' : '[Function]'
  if (v instanceof Date) return v.toISOString()
  if (v instanceof RegExp) return String(v)
  if (v instanceof Error) return '[' + (v.name || 'Error') + ': ' + v.message + ']'
  if (d > 2) return Array.isArray(v) ? '[Array]' : '[Object]'
  if (Array.isArray(v)) {
    if (v.length === 0) return '[]'
    if (v.length > 6) return '[ ' + v.slice(0, 6).map((x) => inspectValue(x, d + 1)).join(', ') + ', ... 1 more item ]'
    return '[ ' + v.map((x) => inspectValue(x, d + 1)).join(', ') + ' ]'
  }
  if (v instanceof Map) {
    if (v.size === 0) return 'Map(0) {}'
    return 'Map(' + v.size + ') ' + inspectValue(Array.from(v.entries()), d)
  }
  if (v instanceof Set) {
    if (v.size === 0) return 'Set(0) {}'
    return 'Set(' + v.size + ') ' + inspectValue(Array.from(v.values()), d)
  }
  const keys = Object.keys(v)
  if (keys.length === 0) return '{}'
  return (
    '{ ' +
    keys
      .map((k) => (IDENT_KEY.test(k) ? k : quoteString(k)) + ': ' + inspectValue(v[k], d + 1))
      .join(', ') +
    ' }'
  )
}

// objDisplay is the source's truncating printer (@vitest/utils/dist/display.js:
// 741-765): past 40 characters a function, array or plain object is summarised
// instead of printed, a string never is.
function objDisplay(v, truncate) {
  const limit = truncate === undefined ? 40 : truncate
  const str = inspectValue(v)
  if (limit && str.length >= limit) {
    if (typeof v === 'function') return v.name ? '[Function: ' + v.name + ']' : '[Function]'
    if (Array.isArray(v)) return '[ Array(' + v.length + ') ]'
    if (v && Object.prototype.toString.call(v) === '[object Object]') {
      const keys = Object.keys(v)
      const kstr = keys.length > 2 ? keys.slice(0, 2).join(', ') + ', ...' : keys.join(', ')
      return '{ Object (' + kstr + ') }'
    }
  }
  return str
}

// printf is the source's one-placeholder format (@vitest/utils/dist/display.js:
// 641-737). Only the placeholder is passed in; the item is the argument.
function printf(placeholder, value) {
  switch (placeholder) {
    case '%%':
      return '%'
    case '%s': {
      if (typeof value === 'bigint') return value.toString() + 'n'
      if (typeof value === 'number' && value === 0 && 1 / value < 0) return '-0'
      if (value !== null && typeof value === 'object') {
        if (typeof value.toString === 'function' && value.toString !== Object.prototype.toString) {
          return value.toString()
        }
        return inspectValue(value)
      }
      return String(value)
    }
    case '%d': {
      if (typeof value === 'bigint') return value.toString() + 'n'
      if (typeof value === 'symbol') return 'NaN'
      return Number(value).toString()
    }
    case '%i': {
      if (typeof value === 'bigint') return value.toString() + 'n'
      return Number.parseInt(String(value)).toString()
    }
    case '%f':
      return Number.parseFloat(String(value)).toString()
    case '%o':
    case '%O':
      return inspectValue(value)
    case '%c':
      return ''
    case '%j':
      try {
        return JSON.stringify(value)
      } catch (e) {
        const m = String((e && e.message) || '')
        if (m.includes('circular structure') || m.includes('cyclic structures') || m.includes('cyclic object')) {
          return '[Circular]'
        }
        throw e
      }
    default:
      return placeholder
  }
}

// jsFormat is `format(template, argument)` from the source: one placeholder
// template with the row item as the only argument, and — because baseFormat
// appends arguments it never consumed — a template like "%%" comes back as
// "% item". That is why "100%% %s" prints the value twice
// (@vitest/utils/dist/display.js:660-737).
function jsFormat(template, args) {
  let i = 0
  let str = String(template).replace(TITLE_PLACEHOLDER, (x) => {
    if (x === '%%') return '%'
    if (i >= args.length) return x
    return printf(x, args[i++])
  })
  for (; i < args.length; i++) {
    const x = args[i]
    if (x === null || typeof x !== 'object') str += ' ' + (typeof x === 'symbol' ? x.toString() : String(x))
    else str += ' ' + inspectValue(x)
  }
  return str
}

function isObjectRow(v) {
  return v != null && typeof v === 'object' && !Array.isArray(v)
}

function formatTitle(template, items, idx) {
  let tpl = String(template)
  if (tpl.includes('%#') || tpl.includes('%$')) {
    tpl = tpl
      .replace(/%%/g, '__aetox_escaped_%__')
      .replace(/%#/g, String(idx))
      .replace(/%\$/g, String(idx + 1))
      .replace(/__aetox_escaped_%__/g, '%%')
  }
  const count = tpl.split('%').length - 1
  if (tpl.includes('%f')) {
    const placeholders = tpl.match(/%f/g) || []
    placeholders.forEach((_, i) => {
      if (isNegativeNaN(items[i]) || Object.is(items[i], -0)) {
        let occurrence = 0
        tpl = tpl.replace(/%f/g, (match) => {
          occurrence++
          return occurrence === i + 1 ? '-%f' : match
        })
      }
    })
  }
  const isObjectItem = isObjectRow(items[0])
  function formatAttribute(chunk) {
    return chunk.replace(/\$([$\w.]+)/g, (_, key) => {
      const isArrayKey = /^\d+$/.test(key)
      if (!isObjectItem && !isArrayKey) return '$' + key
      const arrayElement = isArrayKey ? objectAttr(items, key) : undefined
      const value = isObjectItem ? objectAttr(items[0], key, arrayElement) : arrayElement
      return objDisplay(value)
    })
  }
  let output = ''
  let i = 0
  let last = 0
  for (const match of tpl.matchAll(TITLE_PLACEHOLDER)) {
    if (last < match.index) output += formatAttribute(tpl.slice(last, match.index))
    if (i < count) output += jsFormat(match[0], [items[i++]])
    else output += match[0]
    last = match.index + match[0].length
  }
  if (last < tpl.length) output += formatAttribute(tpl.slice(last))
  return output
}

// formatTemplateString is the tagged-template table form
// (chunk-artifact.js:2235-2249): the first line is the header, the rest are
// rows of arguments.
function formatTemplateString(cases, args) {
  const header = cases
    .join('')
    .trim()
    .replace(/ /g, '')
    .split('\n')
    .map((i) => i.split('|'))[0]
  const res = []
  for (let i = 0; i < Math.floor(args.length / header.length); i++) {
    const oneCase = {}
    for (let j = 0; j < header.length; j++) {
      oneCase[header[j]] = args[i * header.length + j]
    }
    res.push(oneCase)
  }
  return res
}

// ------------------------------------------------------------ registration

function resolveMode(context, options) {
  if (context.only ?? options.only) return MODE_ONLY
  if (context.skip ?? options.skip) return MODE_SKIP
  if (context.todo ?? options.todo) return MODE_TODO
  return MODE_RUN
}

// What a suite is told holds for what is in it (`describe('x', { timeout }, ...)`),
// unless that says otherwise. Whether it runs is the mode's business.
function inherited(options) {
  const { only, skip, todo, shuffle, ...rest } = options
  return { ...current.options, ...rest }
}

function addSuite(context, name, factoryOrOptions, optionsOrFactory) {
  const { options, handler } = parseArguments(factoryOrOptions, optionsOrFactory)
  let mode = resolveMode(context, options)
  // passed as describe(name), assume it is a "todo" (chunk-artifact.js:1935-1937)
  if (mode === MODE_RUN && !handler) mode = MODE_TODO
  const suite = {
    name: formatName(name),
    mode,
    options: inherited(options),
    tests: [],
    children: [],
    tasks: [],
    before: [],
    after: [],
    beforeAll: [],
    afterAll: [],
    parent: current,
  }
  current.children.push(suite)
  current.tasks.push({ type: 'suite', task: suite })
  const prev = current
  current = suite
  try {
    // The body runs while collecting whatever the mode is — that is what
    // registers the tests a skipped or todo suite reports
    // (chunk-artifact.js:1880-1888 runs the factory with no mode check).
    if (handler) suite.async = typeof handler()?.then === 'function'
  } finally {
    current = prev
  }
  return suite
}

function addTest(context, name, optionsOrFn, fnOrOptions) {
  const { options, handler } = parseArguments(optionsOrFn, fnOrOptions)
  if (handler !== undefined && typeof handler !== 'function') {
    throw new Error('test ' + JSON.stringify(String(name)) + ' needs a function')
  }
  let mode = resolveMode(context, options)
  // passed as test(name), assume it is a "todo" (chunk-artifact.js:1768-1770)
  if (mode === MODE_RUN && !handler) mode = MODE_TODO
  const all = inherited(options)
  const task = {
    name: formatName(name),
    fn: handler,
    // null is the project's, which the driver hands over at the start.
    timeout: all.timeout ?? null,
    retry: all.retry ?? null,
    repeats: all.repeats ?? 0,
    fixtures: context[FIXTURES],
    mode,
    fails: !!(context.fails ?? all.fails),
  }
  current.tests.push(task)
  current.tasks.push({ type: 'test', task })
}

// each is the source's table form (chunk-artifact.js:1954-1994, 2010-2050).
// When every row is an array its items are spread into the handler; as soon as
// one row is an object the row itself is the single argument, which is what
// makes `({ favicon, src }) => …` and `$name` titles work.
const CHAIN_CONTEXT = Symbol('aetox.chainable')
const FIXTURES = Symbol('aetox.fixtures')

function makeEach(register) {
  return function (cases, ...args) {
    let table = cases
    if (Array.isArray(cases) && args.length) table = formatTemplateString(cases, args)
    const context = (this && this[CHAIN_CONTEXT]) || {}
    return (name, optionsOrFn, fnOrOptions) => {
      const arrayOnlyCases = table.every(Array.isArray)
      const { options, handler } = parseArguments(optionsOrFn, fnOrOptions)
      table.forEach((row, idx) => {
        const items = Array.isArray(row) ? row : [row]
        const title = formatTitle(formatName(name), items, idx)
        let run
        if (handler) run = arrayOnlyCases ? () => handler(...items) : () => handler(row)
        register(context, title, options, run)
      })
    }
  }
}

// createChainable is the source's builder (chunk-artifact.js:592-635): a
// callable that carries every helper of the function it wraps, with one getter
// per modifier returning the same callable with that flag set. skipIf/runIf
// therefore answer a callable that still has .each, which is the contract.
function createChainable(keys, fn) {
  function create(context) {
    const chain = function (...args) {
      return fn.apply(context, args)
    }
    Object.assign(chain, fn)
    Object.defineProperty(chain, CHAIN_CONTEXT, { value: context, enumerable: false })
    for (const key of keys) {
      Object.defineProperty(chain, key, {
        get() {
          return create({ ...context, [key]: true })
        },
      })
    }
    return chain
  }
  const made = create({})
  Object.defineProperty(made, 'with', { value: create })
  return made
}

function suiteFn(name, factoryOrOptions, optionsOrFactory) {
  return addSuite(this && typeof this === 'object' ? this : {}, name, factoryOrOptions, optionsOrFactory)
}

function testFn(name, optionsOrFn, fnOrOptions) {
  return addTest(this && typeof this === 'object' ? this : {}, name, optionsOrFn, fnOrOptions)
}

suiteFn.each = makeEach(addSuite)
testFn.each = makeEach(addTest)

// `for` hands the row over whole, and a test its context after it.
function makeFor(register) {
  return function (cases) {
    const context = (this && this[CHAIN_CONTEXT]) || {}
    return (name, optionsOrFn, fnOrOptions) => {
      const { options, handler } = parseArguments(optionsOrFn, fnOrOptions)
      cases.forEach((row, idx) => {
        const title = formatTitle(formatName(name), Array.isArray(row) ? row : [row], idx)
        register(context, title, options, handler && ((ctx) => handler(row, ctx)))
      })
    }
  }
}
suiteFn.for = makeFor(addSuite)
testFn.for = makeFor(addTest)

// extend answers the same chainable with more in its context: values, or
// functions that give theirs with `use` and tidy up when it returns. One runs
// for a test that takes it out of its first argument, or for all with `auto`.
testFn.extend = function (more, value) {
  const context = (this && this[CHAIN_CONTEXT]) || {}
  const given = typeof more === 'string' ? { [more]: value } : more
  return it.with({ ...context, [FIXTURES]: { ...context[FIXTURES], ...given } })
}

function wanted(fn) {
  const m = /^(?:async\s*)?(?:function\s*\w*\s*)?\(\s*\{([^}]*)\}/.exec(String(fn))
  return m ? m[1].split(',').map((p) => p.split(/[:=]/)[0].trim()).filter(Boolean) : []
}

async function withFixtures(t, ctx, body) {
  if (!t.fixtures) return body()
  const made = new Set()
  const need = async (names, then) => {
    const name = names.find((n) => n in t.fixtures && !made.has(n))
    if (!name) return then()
    made.add(name)
    const spec = t.fixtures[name]
    const make = Array.isArray(spec) ? spec[0] : spec
    if (typeof make !== 'function') {
      ctx[name] = make
      return need(names, then)
    }
    return need(wanted(make), async () => {
      let used = false
      await make(ctx, async (v) => {
        used = true
        ctx[name] = v
        await need(names, then)
      })
      if (!used) throw new Error('the fixture ' + JSON.stringify(name) + ' never called use()')
    })
  }
  const auto = Object.keys(t.fixtures).filter((n) => Array.isArray(t.fixtures[n]) && t.fixtures[n][1] && t.fixtures[n][1].auto)
  return need([...auto, ...wanted(t.fn)], body)
}

// skipIf/runIf answer the chainable itself, so .each still exists on the
// answer (chunk-artifact.js:1996-1997, 2062-2067).
suiteFn.skipIf = function (condition) {
  return condition ? this.skip : this
}
suiteFn.runIf = function (condition) {
  return condition ? this : this.skip
}
testFn.skipIf = suiteFn.skipIf
testFn.runIf = suiteFn.runIf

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

// the task chainable carries the hooks too (chunk-artifact.js:2151-2156)
testFn.beforeEach = beforeEach
testFn.afterEach = afterEach
testFn.beforeAll = beforeAll
testFn.afterAll = afterAll

const describe = createChainable(['concurrent', 'sequential', 'shuffle', 'skip', 'only', 'todo'], suiteFn)
const it = createChainable(['concurrent', 'sequential', 'skip', 'only', 'todo', 'fails'], testFn)
const test = it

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

// deepEqual is vitest's own rule (@vitest/expect, `equals` with iterableEquality,
// index.js:211-394, 482-577), because every kind of value it does not know is a
// test that passes on two different ones: a Set, a Map, a Date and an Error have
// no keys of their own to tell them apart. `strict` is toStrictEqual's: a key
// that is undefined counts, and so do the constructor and a hole in an array.
const tagOf = (v) => Object.prototype.toString.call(v)
const isErr = (v) => v instanceof Error || tagOf(v) === '[object Error]' || tagOf(v) === '[object DOMException]'
const isNode = (v) => typeof v.nodeType === 'number' && typeof v.nodeName === 'string' && typeof v.isEqualNode === 'function'
const iterates = (v) => !Array.isArray(v) && typeof v[Symbol.iterator] === 'function'

function deepEqual(a, b, strict = false, seen = []) {
  if (hasAsym(b)) return matchesAsym(a, b)
  if (hasAsym(a)) return matchesAsym(b, a)
  if (Object.is(a, b)) return true
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false
  const tag = tagOf(a)
  if (tag !== tagOf(b)) return false
  if (strict && a.constructor !== b.constructor) return false
  if (typeof URL === 'function' && a instanceof URL && b instanceof URL) return a.href === b.href
  switch (tag) {
    case '[object Boolean]':
    case '[object String]':
    case '[object Number]':
      return Object.is(a.valueOf(), b.valueOf())
    case '[object Date]':
      return Object.is(+a, +b)
    case '[object RegExp]':
      return a.source === b.source && a.flags === b.flags
  }
  if (isNode(a) && isNode(b)) return a.isEqualNode(b)
  // A value inside itself equals one that is inside itself at the same depth.
  for (const [x, y] of seen) {
    if (x === a) return y === b
    if (y === b) return false
  }
  const below = seen.concat([[a, b]])
  const same = (x, y) => deepEqual(x, y, strict, below)
  if (strict && tag === '[object ArrayBuffer]') {
    if (a.byteLength !== b.byteLength) return false
    const other = new Uint8Array(b)
    return new Uint8Array(a).every((x, n) => x === other[n])
  }
  if (Array.isArray(a) && a.length !== b.length) return false
  if (isErr(a) && isErr(b)) {
    if (a.name !== b.name || a.message !== b.message) return false
    if (b.cause !== undefined && !same(a.cause, b.cause)) return false
    if (Array.isArray(a.errors) && Array.isArray(b.errors) && !same(a.errors, b.errors)) return false
    return sameKeys(a, b, strict, same)
  }
  if (iterates(a) && iterates(b)) {
    if (a.constructor !== b.constructor) return false
    if (tag === '[object Set]') {
      if (a.size !== b.size) return false
      for (const x of a) if (!b.has(x) && !Array.from(b).some((y) => same(x, y))) return false
      return true
    }
    if (tag === '[object Map]') {
      if (a.size !== b.size) return false
      for (const [k, x] of a) {
        if (b.has(k) && same(x, b.get(k))) continue
        if (!Array.from(b).some(([l, y]) => same(k, l) && same(x, y))) return false
      }
      return true
    }
    const xs = Array.from(a)
    const ys = Array.from(b)
    return xs.length === ys.length && xs.every((x, n) => same(x, ys[n])) && sameKeys(a, b, strict, same)
  }
  return sameKeys(a, b, strict, same)
}

function sameKeys(a, b, strict, same) {
  const keys = (o) =>
    Object.keys(o)
      .concat(Object.getOwnPropertySymbols(o).filter((k) => Object.getOwnPropertyDescriptor(o, k).enumerable))
      .filter((k) => strict || o[k] !== undefined)
  const ka = keys(a)
  if (ka.length !== keys(b).length) return false
  return ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && same(a[k], b[k]))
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
      v.__test ||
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
  if (want.__test) return want.__test(actual)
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
  if (want === null || typeof want !== 'object') return Object.is(actual, want)
  // Only what has keys can name some of them; a Date or an Error is equal or not.
  if (!Array.isArray(want) && (isErr(want) || /^\[object (Date|Set|Map|RegExp)\]$/.test(tagOf(want)))) return deepEqual(actual, want)
  if (typeof actual !== 'object' || actual === null) return false
  if (Array.isArray(want)) {
    if (!Array.isArray(actual) || actual.length !== want.length) return false
    return want.every((v, i) => subset(actual[i], v))
  }
  return Object.keys(want).every((k) => k in actual && subset(actual[k], want[k]))
}

// toContain asks for the item itself, or for a node or a class name of the page.
function holds(actual, x) {
  if (typeof Node === 'function' && actual instanceof Node) return actual.contains(x)
  if (typeof DOMTokenList === 'function' && actual instanceof DOMTokenList) return actual.contains(x)
  return Array.from(actual).indexOf(x) >= 0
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
  if (activeTest) activeTest.asserted++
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
    if (activeTest) activeTest.asserted++
    if (negated ? ok : !ok) {
      throw new Error((negated ? 'expected not: ' : '') + message)
    }
  }
  // What `fn` threw, in a box: null and undefined can be thrown too.
  const capture = (fn) => {
    try {
      fn()
      return null
    } catch (e) {
      return { e }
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
        actual != null && (typeof actual === 'string' ? actual.includes(x) : holds(actual, x)),
        'expected ' + show(actual) + ' to contain ' + show(x),
      ),
    toHaveLength: (n) =>
      verdict(actual != null && actual.length === n, 'expected length ' + show(n) + ', got ' + show(actual && actual.length)),
    toMatch: (re) => verdict(typeof actual === 'string' && new RegExp(re).test(actual), 'expected ' + show(actual) + ' to match ' + String(re)),
    toBeInstanceOf: (c) => verdict(actual instanceof c, 'expected ' + show(actual) + ' to be an instance of ' + (c && c.name)),
    toThrow: (want) => {
      const threw = capture(actual)
      if (want === undefined) {
        verdict(threw !== null, 'expected the function to throw')
        return
      }
      const err = threw ? threw.e : undefined
      const message = threw ? String((err && err.message) || err) : ''
      let ok = false
      if (threw) {
        if (typeof want === 'string') ok = want === '' ? message === '' : message.includes(want)
        else if (want instanceof RegExp) ok = want.test(message)
        else if (typeof want === 'function') ok = err instanceof want
        else ok = deepEqual(err, want)
      }
      const wanted = isErr(want) ? String(want) : show(want)
      verdict(ok, 'expected the function to throw ' + wanted + ', got ' + (threw ? show(message) : 'no error'))
    },
    toThrowError: (want) => matchers(actual, negated).toThrow(want),
    toStrictEqual: (want) =>
      verdict(deepEqual(actual, want, true), 'expected ' + show(actual) + ' to strictly equal ' + show(want)),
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
    toBeNullable: () => verdict(actual === null || actual === undefined, 'expected ' + show(actual) + ' to be null or undefined'),
    toBeOneOf: (list) => verdict(Array.from(list).some((v) => deepEqual(actual, v)), 'expected ' + show(actual) + ' to be one of ' + show(list)),
    toSatisfy: (fn, why) => verdict(!!fn(actual), 'expected ' + show(actual) + ' to satisfy ' + (why || show(fn))),
    toHaveReturned: () => verdict(outcomes(actual).length > 0, 'expected the spy to have returned'),
    toHaveReturnedTimes: (n) => verdict(outcomes(actual).length === n, 'expected ' + n + ' return(s), got ' + outcomes(actual).length),
    toHaveReturnedWith: (v) => verdict(outcomes(actual).some((r) => deepEqual(r.value, v)), 'expected the spy to have returned ' + show(v)),
    toHaveLastReturnedWith: (v) => {
      const r = actual.mock.results.at(-1)
      verdict(!!r && r.type === 'return' && deepEqual(r.value, v), 'expected the last call to return ' + show(v) + ', got ' + show(r && r.value))
    },
    toHaveNthReturnedWith: (n, v) => {
      const r = callsOf(actual) && actual.mock.results[n - 1]
      verdict(!!r && r.type === 'return' && deepEqual(r.value, v), 'expected call ' + n + ' to return ' + show(v) + ', got ' + show(r && r.value))
    },
    toHaveResolved: () => verdict(settled(actual).length > 0, 'expected the spy to have resolved'),
    toHaveResolvedTimes: (n) => verdict(settled(actual).length === n, 'expected ' + n + ' resolved call(s), got ' + settled(actual).length),
    toHaveResolvedWith: (v) => verdict(settled(actual).some((r) => deepEqual(r.value, v)), 'expected the spy to have resolved to ' + show(v)),
    toHaveLastResolvedWith: (v) => {
      const r = actual.mock.settledResults.at(-1)
      verdict(!!r && r.type === 'fulfilled' && deepEqual(r.value, v), 'expected the last call to resolve to ' + show(v))
    },
    toHaveNthResolvedWith: (n, v) => {
      const r = actual.mock.settledResults[n - 1]
      verdict(!!r && r.type === 'fulfilled' && deepEqual(r.value, v), 'expected call ' + n + ' to resolve to ' + show(v))
    },
    toHaveBeenCalledBefore: (other, evenIfNever = true) => {
      const [a, b] = [callsOf(actual) && actual.mock.invocationCallOrder, callsOf(other) && other.mock.invocationCallOrder]
      verdict(a.length > 0 && (b.length > 0 ? a[0] < b.at(-1) : !evenIfNever), 'expected the spy to have been called before the other')
    },
    toHaveBeenCalledAfter: (other, evenIfNever = true) => {
      const [a, b] = [callsOf(actual) && actual.mock.invocationCallOrder, callsOf(other) && other.mock.invocationCallOrder]
      verdict(a.length > 0 && (b.length > 0 ? a.at(-1) > b[0] : !evenIfNever), 'expected the spy to have been called after the other')
    },
    toMatchSnapshot: (a, b) => {
      const [shape, hint] = typeof a === 'string' ? [undefined, a] : [a, b]
      if (shape && !subset(actual, shape)) verdict(false, 'expected ' + show(actual) + ' to match ' + show(shape))
      const count = (activeTest.shots[hint || ''] = (activeTest.shots[hint || ''] || 0) + 1)
      const key = activeTest.name + (hint ? ' > ' + hint : '') + ' ' + count
      againstSnapshot(shape ? { ...actual, ...shape } : actual, keptSnapshots()[key], key)
    },
    toMatchInlineSnapshot: (a, b) => {
      const [shape, kept] = a !== null && typeof a === 'object' ? [a, b] : [undefined, a]
      if (shape && !subset(actual, shape)) verdict(false, 'expected ' + show(actual) + ' to match ' + show(shape))
      againstSnapshot(shape ? { ...actual, ...shape } : actual, kept === undefined ? undefined : unindent(kept), 'inline')
    },
    toThrowErrorMatchingInlineSnapshot: (kept) => {
      const threw = capture(typeof actual === 'function' ? actual : () => { throw actual })
      if (!threw) verdict(false, 'expected the function to throw')
      againstSnapshot(threw.e, kept === undefined ? undefined : unindent(kept), 'inline')
    },
    toThrowErrorMatchingSnapshot: (hint) => {
      const threw = capture(typeof actual === 'function' ? actual : () => { throw actual })
      if (!threw) verdict(false, 'expected the function to throw')
      matchers(threw.e, false).toMatchSnapshot(hint)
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
  for (const [name, as] of Object.entries(ALIASES)) api[name] = api[as]
  addCustomMatchers(api, actual, negated)
  return api
}

const ALIASES = {
  toBeCalled: 'toHaveBeenCalled', toBeCalledTimes: 'toHaveBeenCalledTimes', toBeCalledWith: 'toHaveBeenCalledWith',
  lastCalledWith: 'toHaveBeenLastCalledWith', nthCalledWith: 'toHaveBeenNthCalledWith', toReturn: 'toHaveReturned',
  toReturnTimes: 'toHaveReturnedTimes', toReturnWith: 'toHaveReturnedWith', lastReturnedWith: 'toHaveLastReturnedWith',
  nthReturnedWith: 'toHaveNthReturnedWith',
}
const outcomes = (spy) => callsOf(spy) && spy.mock.results.filter((r) => r.type === 'return')
const settled = (spy) => callsOf(spy) && spy.mock.settledResults.filter((r) => r.type === 'fulfilled')

// ------------------------------------------------------------- snapshots
//
// They are compared and never written: a new one, or one that is to change, is
// vitest's to keep (`vitest -u`), and the message says so.

let testPath = ''
let kept = null
function keptSnapshots() {
  if (kept) return kept
  kept = {}
  const at = Math.max(testPath.lastIndexOf('/'), testPath.lastIndexOf('\\'))
  const file = testPath.slice(0, at + 1) + '__snapshots__/' + testPath.slice(at + 1) + '.snap'
  const fs = globalThis.__aetoxBuiltins && globalThis.__aetoxBuiltins.fs
  if (fs && fs.existsSync(file)) new Function('exports', fs.readFileSync(file, 'utf8'))(kept)
  return kept
}

function againstSnapshot(value, want, name) {
  if (activeTest) activeTest.asserted++
  const got = pretty(value, '')
  const clean = (t) => t.replace(/\r\n/g, '\n').replace(/^\n|\n\s*$/g, '')
  if (want === undefined) throw new Error('there is no snapshot for ' + JSON.stringify(name) + ' yet; vitest writes it. Now it is:\n' + got)
  if (clean(got) !== clean(want)) throw new Error('snapshot ' + JSON.stringify(name) + ' is another one (vitest -u keeps the new one)\nkept:\n' + clean(want) + '\nnow:\n' + got)
}

function unindent(text) {
  const by = /^([^\S\n]*)\S/m.exec(text)
  const lines = text.split('\n')
  if (!by || !by[1] || lines.length <= 2 || lines[0].trim() !== '' || lines.at(-1).trim() !== '') return text
  const inner = lines.slice(1, -1)
  if (inner.some((l) => l !== '' && !l.startsWith(by[1]))) return text
  return ['', ...inner.map((l) => l.slice(by[1].length)), ''].join('\n')
}

// The words of pretty-format as vitest sets it for a snapshot: keys in order,
// no class for a plain object or array, no escapes in a string.
function pretty(v, pad, seen = []) {
  if (typeof v === 'string') return '"' + v + '"'
  if (typeof v === 'bigint') return v + 'n'
  if (typeof v === 'function') return '[Function ' + (v._isMockFunction ? '' : v.name || 'anonymous') + ']'
  if (typeof v === 'symbol') return String(v)
  if (Object.is(v, -0)) return '-0'
  if (v === null || typeof v !== 'object') return String(v)
  if (seen.includes(v)) return '[Circular]'
  if (isErr(v)) return '[' + (v.name || 'Error') + (v.message ? ': ' + v.message : '') + ']'
  if (isNode(v)) throw new Error('a snapshot of a DOM node is not supported here: run this file with vitest')
  const tag = tagOf(v)
  if (tag === '[object Date]') return Number.isNaN(+v) ? 'Date { NaN }' : v.toISOString()
  if (tag === '[object RegExp]') return String(v)
  if (hasAsym(v)) return asymName(v)
  const below = pad + '  '
  const inner = seen.concat([v])
  const list = (items, open, close) => (items.length ? open + '\n' + items.map((i) => below + i + ',\n').join('') + pad + close : open + close)
  const p = (x) => pretty(x, below, inner)
  if (Array.isArray(v)) return list(v.map(p), '[', ']')
  if (tag === '[object Map]') return list([...v].map(([k, x]) => p(k) + ' => ' + p(x)), 'Map {', '}')
  if (tag === '[object Set]') return list([...v].map(p), 'Set {', '}')
  if (ArrayBuffer.isView(v)) return list([...v].map(p), v.constructor.name + ' [', ']')
  if (typeof v.toJSON === 'function') return pretty(v.toJSON(), pad, inner)
  const keys = Object.keys(v).sort().concat(Object.getOwnPropertySymbols(v))
  const name = v.constructor && v.constructor !== Object && v.constructor.name ? v.constructor.name + ' ' : ''
  return list(keys.map((k) => (typeof k === 'symbol' ? String(k) : '"' + k + '"') + ': ' + p(v[k])), name + '{', '}')
}
function asymName(v) {
  if (v.__any) return 'Any<' + v.__any.name + '>'
  if (v.__anything) return 'Anything'
  for (const [k, n] of [['__objectContaining', 'ObjectContaining '], ['__arrayContaining', 'ArrayContaining '], ['__stringContaining', 'StringContaining '], ['__stringMatching', 'StringMatching ']]) {
    if (v[k]) return n + pretty(v[k], '')
  }
  return 'Asymmetric'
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
        if (name === 'not') return asyncMatchers(thenable, !negated, wantRejection)
        return async (...args) => {
          let value
          let err = null
          try {
            value = await (typeof thenable === 'function' && wantRejection ? thenable() : thenable)
          } catch (e) {
            // In a box of its own when it is null: that is a rejection too.
            err = e === null ? new Error('null') : e
          }
          try {
            if (wantRejection) {
              if (err === null) throw new Error('expected the promise to reject, it resolved to ' + show(value))
              // .rejects.toThrow(msg) asks about the rejection reason, not about a
              // function: toThrow's own contract is "this call throws", so the
              // reason is handed to it as a call that does exactly that.
              const target = name === 'toThrow' || name === 'toThrowError' ? () => { throw err } : err
              return matchers(target, negated)[name](...args)
            }
            if (err !== null) throw err
            // What came of the promise is no call to make: nothing threw.
            if (negated && (name === 'toThrow' || name === 'toThrowError') && typeof value !== 'function') return
            return matchers(value, negated)[name](...args)
          } finally {
            // vitest's own chain is this much longer (fixtures/vitest-api/expect-turns).
            for (let turn = 0; turn < 5; turn++) await null
          }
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
expect.closeTo = (n, digits) => ({ __test: (v) => typeof v === 'number' && (Object.is(v, n) || Math.abs(v - n) < Math.pow(10, -(digits ?? 2)) / 2) })
expect.toSatisfy = (fn) => ({ __test: (v) => !!fn(v) })
expect.toBeOneOf = (list) => ({ __test: (v) => Array.from(list).some((x) => deepEqual(v, x)) })
expect.not = {}
for (const name of ['objectContaining', 'arrayContaining', 'stringContaining', 'stringMatching', 'closeTo', 'toSatisfy', 'toBeOneOf']) {
  expect.not[name] = (...args) => {
    const m = expect[name](...args)
    return { __test: (v) => !matchesAsym(v, m) }
  }
}
expect.unreachable = expect.fail = (message) => {
  throw new Error(message || 'expected not to be reached')
}
expect.getState = () => ({
  assertionCalls: activeTest ? activeTest.asserted : 0,
  currentTestName: activeTest ? activeTest.name : undefined,
  testPath,
  ...(activeTest ? activeTest.state : {}),
})
expect.setState = (s) => {
  if (activeTest) Object.assign(activeTest.state, s)
}
expect.assertions = (n) => {
  if (activeTest) activeTest.expected = n
}
expect.hasAssertions = () => {
  if (activeTest) activeTest.expected = 'some'
}
expect.addSnapshotSerializer = () => {
  throw new Error('expect.addSnapshotSerializer is not supported here: run this file with vitest')
}
// The first failure is kept for the end and the test goes on.
expect.soft = (actual) => softly(matchers(actual, false))
function softly(api) {
  return new Proxy(api, {
    get(t, name) {
      const m = t[name]
      if (name === 'not') return softly(m)
      if (typeof m !== 'function') return m
      return (...args) => {
        const keep = (e) => void (activeTest ? activeTest.soft.push(e) : (() => { throw e })())
        try {
          const r = m(...args)
          return r && typeof r.then === 'function' ? r.catch(keep) : r
        } catch (e) {
          keep(e)
        }
      }
    },
  })
}
// Asks again until the matcher holds.
expect.poll = (fn, options) => {
  const ask = (negated) =>
    new Proxy({}, {
      get(_t, name) {
        if (typeof name !== 'string' || name === 'then') return undefined
        if (name === 'not') return ask(!negated)
        if (/^(resolves|rejects|toThrow|toMatch(File|Inline)?Snapshot)/.test(name)) {
          throw new SyntaxError('expect.poll() is not supported in combination with .' + name)
        }
        return (...args) =>
          poll(async () => {
            await matchers(await fn(), negated)[name](...args)
          }, options, false).then(() => {})
      },
    })
  return ask(false)
}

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

// One counter for every mock, not one per spy: `invocationCallOrder` compares
// calls across two different mocks — a test that asserts A ran before B reads
// `vi.mocked(A).mock.invocationCallOrder[0] < vi.mocked(B)...` and must see the
// module-level `invocationCallCounter++` @vitest/spy uses. A per-spy counter
// gave both callers 1 and the assertion was `1 < 1`
// (src/test/sshRoom.test.ts:170-171).
let invocationCounter = 0

function makeSpy(impl) {
  const calls = []
  const results = []
  // The rest of the state object vitest hands back on mock: a test reads
  // `mock.lastCall` to unpack the last arguments, `mock.contexts`/`instances`
  // to see what each call was bound to, and `settledResults` to read a
  // promise's outcome. They are getters/arrays on one object
  // (@vitest/spy/dist/index.js:453-466), and a missing one is a TypeError in
  // the test, not a wrong answer.
  const contexts = []
  const instances = []
  const settledResults = []
  const invocationCallOrder = []
  // once is the queue mockImplementationOnce fills: one implementation, used by
  // the next call and dropped (@vitest/spy/dist/index.js:90-97, 118-125).
  const once = []
  let current = impl
  const spy = function (...args) {
    calls.push(args)
    contexts.push(this)
    instances.push(this)
    invocationCallOrder.push(invocationCounter++)
    const next = once.length ? once.shift() : current
    const settled = { type: 'incomplete', value: undefined }
    settledResults.push(settled)
    try {
      const value = next ? next.apply(this, args) : undefined
      results.push({ type: 'return', value })
      if (value && typeof value.then === 'function') {
        value.then(
          (v) => { settled.type = 'fulfilled'; settled.value = v },
          (e) => { settled.type = 'rejected'; settled.value = e },
        )
      } else {
        settled.type = 'fulfilled'
        settled.value = value
      }
      return value
    } catch (e) {
      results.push({ type: 'throw', value: e })
      settled.type = 'rejected'
      settled.value = e
      throw e
    }
  }
  const state = { calls, contexts, instances, results, settledResults, invocationCallOrder }
  Object.defineProperty(state, 'lastCall', {
    enumerable: true,
    configurable: true,
    get: () => calls[calls.length - 1],
  })
  spy.mock = state
  spy._isMockFunction = true
  // getMockImplementation answers what the NEXT call will run: a queued once
  // implementation if there is one, otherwise the standing one —
  // @vitest/spy/dist/index.js:38-42 declares exactly that, and a test that
  // saves it before swapping in its own (connectionsPage.test.ts:847) needs
  // the original back afterwards.
  spy.getMockImplementation = () => (once.length ? once[0] : current)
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
  let title = ''
  spy.mockName = (n) => {
    title = String(n)
    return spy
  }
  spy.getMockName = () => title || (impl && impl.name) || 'vi.fn()'
  spy.mockThrow = (e) => spy.mockImplementation(() => { throw e })
  spy.mockThrowOnce = (e) => spy.mockImplementationOnce(() => { throw e })
  spy.withImplementation = (fn, body) => {
    const was = [current, once.splice(0)]
    current = fn
    const back = () => {
      current = was[0]
      once.push(...was[1])
      return spy
    }
    const r = body()
    return r && typeof r.then === 'function' ? r.then(back) : back()
  }
  // spyOn puts the method back as well; on a function of its own this is a reset.
  spy.mockRestore = () => void spy.mockReset()
  spy.mockClear = () => {
    calls.length = 0
    contexts.length = 0
    instances.length = 0
    results.length = 0
    settledResults.length = 0
    invocationCallOrder.length = 0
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

// spyOn replaces one property, whatever shape it has. A method is a value; a
// measurement such as offsetHeight or innerWidth is an accessor, and reading it
// to get "the original" runs the getter on the wrong receiver — jsdom answers
// `'get offsetHeight' called on an object that is not a valid instance of
// HTMLElement`, and a number read that way is installed as a function. A module
// namespace's property is a getter with no setter too, and esbuild writes it
// non-configurable; defineProperty is the only door, which is also the one
// @vitest/spy uses (dist/index.js:505-514, 529-547).
function spyOn(obj, key, accessType) {
  let holder = obj
  let desc
  while (holder) {
    desc = Object.getOwnPropertyDescriptor(holder, key)
    if (desc) break
    holder = Object.getPrototypeOf(holder)
  }
  let type = accessType || 'value'
  // A value spy on an accessor with no data value is vitest's SSR case: the
  // namespace property is a getter returning the function, and the spy has to
  // stand in for that function, not answer its call (@vitest/spy :520-526).
  let ssr = false
  if (type === 'value' && desc && desc.value == null && desc.get) {
    type = 'get'
    ssr = true
  }
  const original = desc ? desc[type] : type === 'value' ? obj[key] : undefined
  const real = ssr && original ? original.call(obj) : original
  // A module's exported function may be the bundle's live wrapper, which calls
  // whatever its cell holds (internal/bundle/live.go). The cell hangs off the
  // wrapper itself, so a spy on a namespace is what the module's own importers
  // call — the shape vite's namespace reads give vitest for free.
  //
  // A spy's standing implementation is the cell's own original, never the
  // wrapper: the wrapper dispatches to the cell, so answering a call to the spy
  // with the wrapper would be the spy calling itself.
  const cell = real && typeof real === 'function' ? real.__aetoxCell : null
  const spy = makeSpy(cell ? cell.impl : real)
  const restore = () => {
    if (cell) cell.current = cell.impl
    if (holder !== obj) {
      Reflect.deleteProperty(obj, key)
      return
    }
    if (desc) Object.defineProperty(obj, key, desc)
    else Reflect.deleteProperty(obj, key)
  }
  // mockRestore is mockReset first, then the original back in place
  // (@vitest/spy/dist/index.js:158-161). vi.restoreAllMocks() is a different
  // path: it runs the restore callback alone (:467-472), so a spy keeps the
  // call history it collected — measured on vitest 4.1.12.
  spy.mockRestore = () => {
    spy.mockReset()
    restore()
  }
  MOCK_RESTORE.add(restore)
  const next = desc ? { ...desc } : { configurable: true, enumerable: true }
  delete next.value
  if (type === 'value') {
    next.value = spy
    next.writable = desc ? !!desc.writable : true
  } else {
    next[type] = ssr ? () => spy : spy
  }
  Object.defineProperty(obj, key, next)
  if (cell) cell.current = spy
  return spy
}

// ------------------------------------------------------------ fake timers
//
// A test that waits on a timer would take real seconds; with the clock under
// the test's control it takes none.
//
// The clock is the HOST's, and that is the decision this section is built on.
// `vi.useFakeTimers` puts the job on a virtual instant (rust/src/native.rs
// `cb_fake_start`), and every reader a test can reach reads that one number:
// `Date` and `new Date()` (the prelude's `AetoxDate` is `N.now()`),
// `performance.now()` and `process.hrtime()` (`N.perf`), and the timers it arms
// while their kind is faked (`N.timerAdd` counts them from the fake instant and
// the event loop skips them). `advanceTimersByTime` is then ONE native call
// that moves the clock and runs what came due, in `(deadline, id)` order — the
// queue is the host's timer table, not a Map in this file.
//
// Why the layer: with the clock in JS, a faked `setInterval` never reaches the
// event loop, the handle a caller holds loses `.refresh()`/`.unref()`/
// `_idleTimeout` (Node code reads those), and `Date.now()` and
// `performance.now()` can be made to disagree. Here the only thing the swap
// touches is the arming functions, because those are what `toFake` picks
// between; `Date`, `performance` and `hrtime` are a bit on the job's clock.
//
// A route with no `__aetox` bridge — the browser page — has no host clock to
// reach, so it gets `makeJsClock`: the same five-call contract kept in this
// realm. The API below is written once against that contract.
//
// What is NOT faked: `process.nextTick` and `queueMicrotask`. vitest leaves
// both real (chunks/test.DNmyFkvJ.js:3292-3301 — it fakes every name sinon
// knows except those two), and faking a microtask would change the order
// everything else in a test runs in.

let clock = null

// The names a bare `vi.useFakeTimers()` fakes: sinon's own table
// (chunks/test.DNmyFkvJ.js:2031-2090), which is built from the names this
// global actually has, minus the two above.
function defaultToFake() {
  const names = ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date']
  if (typeof globalThis.setImmediate === 'function') names.push('setImmediate', 'clearImmediate')
  if (typeof process !== 'undefined' && process && typeof process.hrtime === 'function') names.push('hrtime')
  if (typeof performance !== 'undefined' && performance && typeof performance.now === 'function') {
    names.push('performance')
  }
  if (typeof globalThis.requestAnimationFrame === 'function') {
    names.push('requestAnimationFrame', 'cancelAnimationFrame')
  }
  return names
}

// `setTimeout` arms one of these kinds and `clearTimeout` clears one.
const ARM = {
  setTimeout: { kind: 'timeout', from: 2 },
  setInterval: { kind: 'interval', from: 2 },
  setImmediate: { kind: 'immediate', from: 1 },
  requestAnimationFrame: { kind: 'frame', from: 0 },
}

// A Date that reads the fake clock: no argument is "now" and `Date.now()` is
// "now"; everything else — `parse`, `UTC`, a Date given to the constructor —
// is the real one's answer, unchanged.
function makeFakeDate(read, RealDate) {
  function FakeDate() {
    if (new.target === undefined) return RealDate()
    if (arguments.length === 0) return new RealDate(Math.floor(read()))
    return new (Function.prototype.bind.apply(
      RealDate,
      [null].concat(Array.prototype.slice.call(arguments)),
    ))()
  }
  FakeDate.prototype = RealDate.prototype
  FakeDate.now = () => Math.floor(read())
  FakeDate.parse = RealDate.parse
  FakeDate.UTC = RealDate.UTC
  return FakeDate
}

// The backend a route without a host clock runs on: the queue is here, and
// `Date`/`performance` are swapped in this realm. Same contract as
// `makeHostClock` — `add`, `clear`, `now`, `tick`, `tickOne`, `settle`, `last`,
// `count`, `next`, `setSystemTime`, `realNow`, `stop`.
function makeJsClock(startAt, wall, perf) {
  const queue = new Map()
  const RealDate = globalThis.Date
  const realPerformance = globalThis.performance
  let seq = 0
  let now = startAt
  const pick = (target) => {
    let best = null
    for (const t of queue.values()) {
      if (t.at <= target && (!best || t.at < best.at || (t.at === best.at && t.id < best.id))) best = t
    }
    return best
  }
  const run = (target, one) => {
    let fired = 0
    for (;;) {
      const t = pick(target)
      if (!t) break
      now = t.at
      if (t.every >= 0) t.at += t.every
      else queue.delete(t.id)
      fired++
      t.fn.apply(undefined, t.args)
      if (one || fired >= 1e6) break
    }
    if (!one && now < target) now = target
    return fired
  }
  if (wall) globalThis.Date = makeFakeDate(() => now, RealDate)
  if (perf) {
    globalThis.performance = {
      now: () => now - startAt,
      get timeOrigin() {
        return startAt
      },
    }
  }
  return {
    add(kind, fn, ms, args) {
      const id = ++seq
      const delay = kind === 'immediate' ? 0 : Math.max(0, Number(ms) || 0)
      queue.set(id, { id, at: now + delay, fn, args, every: kind === 'interval' ? delay : -1 })
      return id
    },
    clear(id) {
      queue.delete(typeof id === 'object' && id ? id.id : id)
    },
    now: () => now,
    tick: (target) => run(target, false),
    tickOne: (target) => run(target, true),
    settle: (target) => run(target, false),
    last() {
      let last = NaN
      for (const t of queue.values()) if (Number.isNaN(last) || t.at > last) last = t.at
      return last
    },
    count: () => queue.size,
    next() {
      let first = Infinity
      for (const t of queue.values()) if (t.at < first) first = t.at
      if (first < Infinity) now = first
      return queue.size
    },
    setSystemTime(ms) {
      const delta = ms - now
      now = ms
      for (const t of queue.values()) t.at += delta
    },
    realNow: () => RealDate.now(),
    stop() {
      queue.clear()
      globalThis.Date = RealDate
      if (realPerformance !== undefined) globalThis.performance = realPerformance
    },
  }
}

// The backend the host runs on: five calls into the job's own clock. `clear` is
// the prelude's `clearTimer`, which finds a fake timer in the same registry a
// real one lives in.
function makeHostClock(bridge, clearTimer) {
  return {
    add: (kind, fn, ms, args) => globalThis.__aetoxTimerAdd(kind, fn, ms, args),
    clear: (id) => clearTimer(id),
    now: () => bridge.fakeNow(),
    tick: (target) => bridge.fakeTick(target, false),
    tickOne: (target) => bridge.fakeTick(target, true),
    settle: (target) => bridge.fakeTick(target, false),
    last: () => bridge.fakeLast(),
    count: () => bridge.fakeCount(),
    next: () => bridge.fakeNext(),
    setSystemTime: (ms) => bridge.fakeSetSystemTime(ms),
    realNow: () => bridge.fakeNow('real'),
    stop: () => bridge.fakeStop(),
  }
}

// `vi.useFakeTimers({toFake, doNotFake, now})`: the clock, then the arming
// functions `toFake` names. `toFake` defaults to the whole table above;
// `doNotFake` takes names back out of it.
function installFakeTimers(options) {
  const opts = options || {}
  const skip = opts.doNotFake || []
  const toFake = (opts.toFake ? opts.toFake.slice() : defaultToFake()).filter((n) => skip.indexOf(n) < 0)
  const has = (n) => toFake.indexOf(n) >= 0
  if (clock) useRealTimers()
  const startAt =
    opts.now === undefined
      ? Date.now()
      : Number(opts.now instanceof Date ? opts.now.getTime() : opts.now)
  const bridge = globalThis.__aetox
  const host =
    bridge && typeof bridge.fakeTick === 'function' && typeof globalThis.__aetoxTimerAdd === 'function'
  // `perf` covers `process.hrtime` too: both read one clock in the prelude, so
  // faking either fakes both — which is what vitest does with two names.
  const wall = has('Date')
  const perf = has('performance') || has('hrtime')
  const backend = host ? makeHostClock(bridge, globalThis.clearTimeout) : makeJsClock(startAt, wall, perf)
  if (host) bridge.fakeStart(wall, perf, startAt)
  const saved = new Map()
  const swap = (name) => {
    if (!has(name) || typeof globalThis[name] !== 'function') return
    const spec = ARM[name]
    saved.set(name, globalThis[name])
    globalThis[name] = function (fn, ms) {
      const args = Array.prototype.slice.call(arguments, spec.from)
      if (spec.kind === 'frame') {
        const offset = Math.floor(backend.now() - startAt) % 16
        return backend.add('frame', fn, 16 - (offset < 0 ? 0 : offset), [backend.now() - startAt])
      }
      return backend.add(spec.kind, fn, ms, args)
    }
  }
  for (const name of Object.keys(ARM)) swap(name)
  for (const name of ['clearTimeout', 'clearInterval', 'clearImmediate', 'cancelAnimationFrame']) {
    if (!has(name) || typeof globalThis[name] !== 'function') continue
    const id = globalThis[name]
    saved.set(name, id)
    globalThis[name] = function (handle) {
      backend.clear(handle)
    }
  }
  const mine = { backend, saved, toFake, startAt, kind: 'time', shouldAdvanceTime: opts.shouldAdvanceTime, advanceTimeDelta: opts.advanceTimeDelta }
  clock = mine
  // sinon's `shouldAdvanceTime`: the fake clock follows the real one, a step at
  // a time, for as long as it is this one. Testing Library's waitFor stands
  // still without it.
  if (opts.shouldAdvanceTime) {
    const step = opts.advanceTimeDelta || 20
    const turn = () => {
      if (clock !== mine) return
      backend.tick(backend.now() + step)
      arm()
    }
    const arm = () => {
      const h = realSetTimeout(turn, step)
      if (h && h.unref) h.unref()
    }
    arm()
  }
  return vi
}

// The same message vitest throws (chunks/test.DNmyFkvJ.js:3349-3351).
function requireFakeTimers() {
  if (!clock || clock.kind !== 'time') {
    throw new Error(
      'A function to advance timers was called but the timers APIs are not mocked. Call `vi.useFakeTimers()` in the test file first.',
    )
  }
}

function advanceTimers(ms) {
  requireFakeTimers()
  if (ms < 0) throw new TypeError('Negative ticks are not supported')
  clock.backend.tick(clock.backend.now() + Number(ms || 0))
}

// advanceTimersByTimeAsync is not a faster advanceTimers: vitest runs one
// callback and then waits on a real macrotask before the next one
// (chunks/test.DNmyFkvJ.js:2388-2520, 3273-3275), so a promise a callback
// awaited settles before the following timer fires. Here that turn is the
// prelude's own `setTimeout` — the reference saved below, taken before any
// swap, so it is never the fake one.
const clockTurn = () => new Promise((resolve) => realSetTimeout(resolve, 0))

async function advanceTimersAsync(ms) {
  requireFakeTimers()
  if (ms < 0) throw new TypeError('Negative ticks are not supported')
  // vitest's `tickAsync` does not tick inline at all: it schedules the whole
  // tick on a real macrotask (`originalSetTimeout`) and only then reads the
  // clock (chunks/test.DNmyFkvJ.js:2541-2553). That turn is not decoration —
  // a `advanceTimersByTimeAsync(0)` with nothing due still costs one, which is
  // what lets a mount's promise chain settle before the test looks at it.
  await clockTurn()
  if (!clock) return
  const target = clock.backend.now() + Number(ms || 0)
  for (;;) {
    if (!clock) return
    if (!clock.backend.tickOne(target)) break
    await clockTurn()
  }
  if (clock) clock.backend.settle(target)
}

// runOnlyPendingTimers is `clock.runToLast()` — everything armed up to the
// latest deadline, and the clock ends there (chunks/test.DNmyFkvJ.js:3249,
// 2693-2700). A zero tick was the old answer and it is not this one: an
// interval armed for +1000 ran nothing.
function runOnlyPendingTimers() {
  requireFakeTimers()
  const last = clock.backend.last()
  if (Number.isNaN(last)) return
  clock.backend.tick(Math.max(last, clock.backend.now()))
}

async function runOnlyPendingTimersAsync() {
  requireFakeTimers()
  const last = clock.backend.last()
  if (Number.isNaN(last)) return
  await advanceTimersAsync(Math.max(last, clock.backend.now()) - clock.backend.now())
}

const LOOP_LIMIT = 1000
const INFINITE_LOOP = `Aborting after running ${LOOP_LIMIT} timers, assuming an infinite loop!`

function runAllTimers() {
  requireFakeTimers()
  for (let i = 0; i < LOOP_LIMIT; i++) if (!clock.backend.tickOne(Infinity)) return
  throw new Error(INFINITE_LOOP)
}

async function runAllTimersAsync() {
  requireFakeTimers()
  for (let i = 0; i < LOOP_LIMIT; i++) {
    if (!clock.backend.tickOne(Infinity)) return
    await clockTurn()
  }
  throw new Error(INFINITE_LOOP)
}

function advanceToNextTimer(steps) {
  requireFakeTimers()
  for (let i = steps === undefined ? 1 : steps; i > 0; i--) {
    if (!clock.backend.next()) break
    clock.backend.tick(clock.backend.now())
    if (clock.backend.count() === 0) break
  }
}

async function advanceToNextTimerAsync(steps) {
  requireFakeTimers()
  for (let i = steps === undefined ? 1 : steps; i > 0; i--) {
    if (!clock.backend.next()) break
    await advanceTimersAsync(0)
    if (clock.backend.count() === 0) break
  }
}

// sinon's `clock.reset()`: the pending timers go and the clock returns to the
// instant it started at (chunks/test.DNmyFkvJ.js:3310-3314, 2730-2736).
function clearAllTimers() {
  if (!clock || clock.kind !== 'time') return
  installFakeTimers({ toFake: clock.toFake, now: clock.startAt, shouldAdvanceTime: clock.shouldAdvanceTime, advanceTimeDelta: clock.advanceTimeDelta })
}

// setSystemTime moves the clock when time is faked, and otherwise fakes Date
// alone (chunks/test.DNmyFkvJ.js:3316-3322): measured, Date.now() answers the
// fixed date after a bare setSystemTime with real timers still running.
function setSystemTime(value) {
  const ms = value === undefined ? Date.now() : value instanceof Date ? value.getTime() : Number(value)
  if (!Number.isFinite(ms)) return
  if (clock) {
    clock.backend.setSystemTime(ms)
    return
  }
  installFakeTimers({ toFake: ['Date'], now: ms })
  clock.kind = 'date'
}

function getMockedSystemTime() {
  if (!clock) return undefined
  return new Date(clock.kind === 'time' ? clock.backend.now() : clock.startAt)
}

function getRealSystemTime() {
  return clock ? clock.backend.realNow() : Date.now()
}

function getTimerCount() {
  return clock && clock.kind === 'time' ? clock.backend.count() : 0
}

function useRealTimers() {
  if (!clock) return
  for (const [name, fn] of clock.saved) globalThis[name] = fn
  clock.backend.stop()
  clock = null
  return vi
}

// automock is the module a `vi.mock('x')` with no factory answers with: one spy
// per export of the real module, and the same spy each time the binding is read.
//
// vitest builds that shape by running the module it doubles and handing the
// namespace to mockObject (@vitest/mocker/dist/chunk-automock.js:504-522), and
// this is that function for the automock case alone
// (@vitest/mocker/dist/index.js:3-119): a function becomes a spy carrying the
// name and prototype methods of what it replaced (:19-26, :104-107), an exported
// object becomes an object of spies one level at a time (:101-103, :109), an
// exported array is emptied (:60-63), and anything else — a number, a string, a
// Date — is kept as the module exported it (:80-83). A getter on an exported
// object is read as undefined rather than run (:32-46), and an object seen twice
// is the same mock both times, so a cycle ends (:52-58).
//
// The names come from esbuild rather than from the object, because a bundle has
// to declare its exports before it can run (internal/bundle/mocks.go,
// Automocks): a name the real module does not export is undefined, which is what
// vitest's own namespace would answer too.
function automockType(value) {
  return Object.prototype.toString.call(value).slice(8, -1)
}

function automockValue(value, seen) {
  const known = seen.get(value)
  if (known) return known
  const type = automockType(value)
  // An exported array is emptied whole, not mapped (:60-63).
  if (type === 'Array') return []
  if (type.includes('Function') && typeof value === 'function') {
    // A mock the module already holds is left alone (:80).
    if (value._isMockFunction) return value
    const spy = makeSpy()
    if (value.prototype) {
      seen.set(value, spy)
      for (const key of Object.getOwnPropertyNames(value.prototype)) {
        const member = value.prototype[key]
        if (typeof member === 'function') spy.prototype[key] = makeSpy()
      }
      return spy
    }
    seen.set(value, spy)
    return spy
  }
  if (type !== 'Object' && type !== 'Module') return value
  const out = {}
  seen.set(value, out)
  for (const key of Object.getOwnPropertyNames(value)) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key)
    if (descriptor && descriptor.get) continue
    if (descriptor && descriptor.set) continue
    out[key] = automockValue(value[key], seen)
  }
  return out
}

function automock(namespace, names) {
  const seen = new Map()
  const m = {}
  for (const name of names) m[name] = automockValue(namespace[name], seen)
  // The namespace a module import hands back carries this, and code that asks
  // whether it is looking at an ES module's exports should see the same answer
  // it sees under vitest (@vitest/mocker/dist/chunk-automock.js:505-508).
  Object.defineProperty(m, '__esModule', { value: true, configurable: true })
  return m
}

// vi.hoisted answers one value per call, made before the file's imports run
// under vitest. A bundle cannot move a call above its imports, so the test
// file's call and the module standing in for its vi.mock factory both ask for
// the value by the index the build gave the call (internal/bundle/mocks.go,
// ScanHoisted). The first ask runs the factory; every later one gets the same
// object, which is what makes the spy the test writes and the spy its factory
// reads one spy.
// moduleEpoch counts this file's vi.resetModules calls. A test file that
// resets has its `import('x')` rewritten to `__aetoxEpochImport(file, i, inner)`
// (internal/bundle/epoch.go): before the first reset that is the bundle's own
// import — the instance the static imports hold, which is vitest's answer too —
// and after one it is the host's import of the file's epoch bundle. The host
// forgets that file at every reset (modulesReset), so each reset evaluates a new
// instance, and imports between two resets share one: vitest's second instance,
// while the modules that imported the first keep it.
let moduleEpoch = 0
globalThis.__aetoxEpochImport = (file, i, inner) => {
  if (moduleEpoch === 0) return inner()
  const url = 'file:///' + String(file).replace(/\\/g, '/').replace(/^\/+/, '')
  return import(url).then((ns) => ns['t' + i])
}

const hoistedValues = new Map()
function aetoxHoist(index, fn) {
  if (hoistedValues.has(index)) return hoistedValues.get(index)
  const value = fn()
  hoistedValues.set(index, value)
  return value
}

// importActual asks for the module a double replaces. The build already has
// that module — it is the one a factory's importOriginal loads — and a dynamic
// import written here would resolve against this file (`node:vitest`), not
// against the test that asked. A generated double registers its loader under
// the specifier the test wrote, so the call lands on the same module.
const actualLoaders = new Map()
function aetoxRegisterActual(spec, load) {
  actualLoaders.set(String(spec), load)
}

// vi.mock replaces a module before it is imported. Our loader is static, so a
// registration that arrives while the file is being evaluated is too late to
// change what was already imported; the runner hoists these by pre-scanning the
// file, and this registry is where the answer lands.
const mockRegistry = new Map()

// vi.doMock stands for the imports that come after it, so its module asks here
// when it runs (bundle/mocks.rs): undefined, a double, or word to use the real one.
const lateMocks = new Map()
globalThis.__aetoxLate = (spec) => lateMocks.get(spec)
function late(spec, factory) {
  const said = typeof factory === 'function' ? { factory } : { spy: !!(factory && factory.spy) }
  // import('x') as the name is a promise with the name lost; the build put it back.
  lateMocks.set(String(spec), said)
}
// A factory runs once, however many modules import what it stands for.
const madeMocks = new Map()
globalThis.__aetoxOnce = (key, make) => {
  if (!madeMocks.has(key)) madeMocks.set(key, make())
  return madeMocks.get(key)
}

// stubGlobal puts a global in place and unstubAllGlobals puts it back, exactly
// as vitest 4.1.12 does it (chunks/test.DNmyFkvJ.js:3619-3642): the DESCRIPTOR
// is what is saved, and the stub is installed with defineProperty. That is what
// makes a global which is an accessor with no setter stubbable at all —
// `navigator` in Node and now in this host (rust/src/js/prelude.js) — because a
// plain assignment to one throws in a strict module, and every test file is
// strict. "It was not there at all" is a saved undefined, and comes back as a
// delete.
const stubs = new Map()
function unstub() {
  stubs.forEach((original, name) => {
    if (!original) Reflect.deleteProperty(globalThis, name)
    else Object.defineProperty(globalThis, name, original)
  })
  stubs.clear()
}

// import.meta.env of a test bundle (`bundle::test_defines`). It is process.env
// seen through three names that read as booleans, as vitest has it
// (chunks/init.k9zZ9sLh.js:174-194), so stubEnv reaches a module whichever of
// the two it reads.
const ENV_BOOLEANS = ['DEV', 'PROD', 'SSR']
const processEnv = (globalThis.process && globalThis.process.env) || {}
for (const [k, v] of Object.entries({ NODE_ENV: 'test', MODE: 'test', DEV: '1', PROD: '', SSR: '', BASE_URL: '/' })) {
  if (processEnv[k] === undefined) processEnv[k] = v
}
const metaEnv = new Proxy(processEnv, {
  get: (env, key) => (typeof key !== 'string' ? undefined : ENV_BOOLEANS.includes(key) ? !!env[key] : env[key]),
  set: (env, key, value) => {
    if (typeof key === 'string') env[key] = ENV_BOOLEANS.includes(key) ? (value ? '1' : '') : value
    return true
  },
})
globalThis.__aetoxMetaEnv = metaEnv

// stubEnv and unstubAllEnvs as vitest has them (chunks/test.DNmyFkvJ.js:3629-3651).
const envStubs = new Map()
function setEnv(name, value) {
  if (ENV_BOOLEANS.includes(name)) metaEnv[name] = value
  else if (value === undefined) delete processEnv[name]
  else processEnv[name] = String(value)
}

// poll is waitFor and waitUntil, step for step as vitest has them
// (chunks/test.DNmyFkvJ.js:3359-3450). A callback that is content the first time
// is answered in the same turn: a test may look at what has not settled yet, and
// one more microtask here would let it. An error is another try for waitFor and
// the end for waitUntil. Under fake timers each try moves the clock by hand,
// because a timer only the test can advance would hang it.
function poll(fn, options, until) {
  const { interval = 50, timeout = 1000 } = typeof options === 'number' ? { timeout: options } : options || {}
  return new Promise((resolve, reject) => {
    let last
    let pending = false
    let limit
    let every
    const end = (settle, v) => {
      realClearTimeout(limit)
      realClearInterval(every)
      settle(v)
      return true
    }
    const failed = (e) => {
      if (until) return end(reject, e)
      last = e
    }
    const answered = (v) => (until && !v ? undefined : end(resolve, v))
    const attempt = () => {
      if (clock && clock.kind === 'time') advanceTimers(interval)
      if (pending) return
      try {
        const v = fn()
        if (v === null || typeof v !== 'object' || typeof v.then !== 'function') return answered(v)
        pending = true
        v.then(
          (x) => {
            pending = false
            answered(x)
          },
          (e) => {
            pending = false
            failed(e)
          },
        )
      } catch (e) {
        return failed(e)
      }
    }
    if (attempt() === true) return
    limit = realSetTimeout(() => end(reject, last || new Error('Timed out in ' + (until ? 'waitUntil!' : 'waitFor!'))), timeout)
    every = realSetInterval(attempt, interval)
  })
}

const vi = {
  fn: (impl) => makeSpy(impl),
  spyOn,
  mock: (spec, factory) => {
    mockRegistry.set(spec, factory)
  },
  doMock: (spec, factory) => {
    late(spec, factory)
    return vi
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
  doUnmock: (spec) => {
    lateMocks.set(String(spec), { real: true })
    return vi
  },
  mockObject: (value, options) => {
    const seen = new Map()
    const copy = automockValue(value, seen)
    if (options && options.spy) {
      for (const [from, to] of seen) if (typeof from === 'function') to.mockImplementation(from)
      for (const k of Object.keys(value)) if (typeof value[k] === 'function' && !seen.has(value[k])) copy[k] = makeSpy(value[k])
    }
    return copy
  },
  setConfig: (c) => {
    Object.assign(config, c)
  },
  resetConfig: () => {
    config = { ...projectConfig }
  },
  // Every import a test started has had its turn when a macrotask has gone by
  // with none settling; two are enough for a chain that is already loaded.
  dynamicImportSettled: async () => {
    for (let i = 0; i < 3; i++) await clockTurn()
  },
  // Microtasks and nextTick are never fake here, so there is none to run.
  runAllTicks: () => vi,
  advanceTimersToNextFrame: () => {
    advanceTimers(16 - (Math.floor(clock.backend.now() - clock.startAt) % 16))
    return vi
  },
  importActual: (path) => (actualLoaders.has(path) ? actualLoaders.get(path)() : import(path)),
  setSystemTime,
  getMockedSystemTime,
  getRealSystemTime,
  useFakeTimers: installFakeTimers,
  advanceTimersByTime: advanceTimers,
  advanceTimersByTimeAsync: advanceTimersAsync,
  advanceTimersToNextTimer: advanceToNextTimer,
  advanceTimersToNextTimerAsync: advanceToNextTimerAsync,
  runOnlyPendingTimers,
  runOnlyPendingTimersAsync,
  runAllTimers,
  runAllTimersAsync,
  clearAllTimers,
  getTimerCount,
  useRealTimers,
  isFakeTimers: () => !!clock && clock.kind === 'time',
  stubGlobal: (name, value) => {
    if (!stubs.has(name)) stubs.set(name, Object.getOwnPropertyDescriptor(globalThis, name))
    Object.defineProperty(globalThis, name, { value, writable: true, configurable: true, enumerable: true })
    return vi
  },
  // Both answer `vi`, as vitest's do (:3637-3643), so `vi.unstubAllGlobals()
  // .stubGlobal(...)` chains the same way.
  unstubGlobals: () => {
    unstub()
    return vi
  },
  unstubAllGlobals: () => {
    unstub()
    return vi
  },
  stubEnv: (name, value) => {
    if (!envStubs.has(name)) envStubs.set(name, metaEnv[name])
    setEnv(name, value)
    return vi
  },
  unstubAllEnvs: () => {
    for (const [name, value] of envStubs) setEnv(name, value)
    envStubs.clear()
    return vi
  },
  hoisted: (fn) => fn(),
  waitFor: (fn, opts) => poll(fn, opts, false),
  waitUntil: (fn, opts) => poll(fn, opts, true),
  // The module table belongs to the host, so this asks the host to forget the
  // project's files: the next `import()` of one of them evaluates it again and
  // hands back a new namespace. That is vitest 4.1.12's own shape — its
  // `resetModules` (chunks/utils.BX5Fg8C4.js:29-43) walks `idToModuleMap`,
  // marks every node but its own `dist/` chunks unevaluated, and
  // `vi.resetModules()` (chunks/test.DNmyFkvJ.js:3654-3657) returns the api
  // object, so the call is synchronous and chainable.
  //
  // What is not reset is a `node:` module or a package out of node_modules:
  // vitest's externalized modules are loaded through Node's own cache, which its
  // reset never touches, and the host keeps the same rule for the same reason.
  resetModules: () => {
    const bridge = globalThis.__aetox
    if (!bridge || typeof bridge.modulesReset !== 'function') {
      // The page route runs this shim against the page's module graph and has no
      // host table to empty. Answering "reset" there would make the next
      // assertion a lie, so it names the limit instead.
      throw new Error(
        'vi.resetModules: this route has no module table to reset; only the host can re-import a file inside a running test.',
      )
    }
    bridge.modulesReset()
    moduleEpoch++
    // A test file is run as a bundle, and there a module is a closure in this
    // realm rather than an entry in the host's table: esbuild's initializer is
    // one-shot, so `import()` of a file that already ran answered the module
    // built the first time. `bundle/reset.go` keeps an arm per module; running
    // the arms is what puts those top levels back on their feet. An arm answers
    // false, and changes nothing, for a module another module in the same bundle
    // has already built on: one instance per module means re-running it in place
    // would replace the object the components are holding.
    //
    // One entry per bundle, holding that bundle's arms: the driver and the test
    // file are two bundles, and a bundle registers its list once rather than
    // reaching the global object per module.
    const lists = globalThis.__aetoxBundleInits
    if (lists) for (const arms of lists) for (const arm of arms) arm()
    return vi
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
const realSetInterval = globalThis.setInterval
const realClearTimeout = globalThis.clearTimeout
const realClearInterval = globalThis.clearInterval

function withTimeout(fn, ms) {
  // timeout 0 and Infinity mean "no timeout" (chunk-artifact.js:2263-2265)
  if (!(ms > 0) || ms === Number.POSITIVE_INFINITY) return Promise.resolve().then(fn)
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

// ------------------------------------------------------------ only / skip
//
// A file that says `.only` anywhere runs only those tasks; everything else is
// turned into a skip before anything runs (interpretTaskModes,
// chunk-artifact.js:920-1010). Vitest computes this flag once for the whole CLI
// run (vitest/dist/chunks/cli-api.B0Pz1_R7.js:13736-13751), and one Aetox run is
// one file, so the file is the whole scope here.

function someTasksAreOnly(suite) {
  return (
    suite.tests.some((t) => t.mode === MODE_ONLY) ||
    suite.children.some((c) => c.mode === MODE_ONLY || someTasksAreOnly(c))
  )
}

function skipAll(suite) {
  for (const t of suite.tests) if (t.mode === MODE_RUN) t.mode = MODE_SKIP
  for (const c of suite.children) {
    if (c.mode === MODE_RUN) c.mode = MODE_SKIP
    skipAll(c)
  }
}

function todoAll(suite) {
  for (const t of suite.tests) if (t.mode === MODE_RUN) t.mode = MODE_TODO
  for (const c of suite.children) {
    if (c.mode === MODE_RUN) c.mode = MODE_TODO
    todoAll(c)
  }
}

function interpretModes(suite, parentIsOnly, onlyMode) {
  const suiteIsOnly = parentIsOnly || suite.mode === MODE_ONLY
  const hasSomeTasksOnly =
    onlyMode &&
    (suite.tests.some((t) => t.mode === MODE_ONLY) ||
      suite.children.some((c) => c.mode === MODE_ONLY || someTasksAreOnly(c)))
  const tasks = suite.tests
    .map((t) => ({ type: 'test', task: t }))
    .concat(suite.children.map((c) => ({ type: 'suite', task: c })))
  for (const { type, task } of tasks) {
    const includeTask = hasSomeTasksOnly
      ? task.mode === MODE_ONLY || (type === 'suite' && someTasksAreOnly(task))
      : suiteIsOnly || task.mode === MODE_ONLY
    if (onlyMode) {
      if (type === 'suite' && (includeTask || someTasksAreOnly(task))) {
        if (task.mode === MODE_ONLY) task.mode = MODE_RUN
      } else if (task.mode === MODE_RUN && !includeTask) {
        task.mode = MODE_SKIP
      } else if (task.mode === MODE_ONLY) {
        task.mode = MODE_RUN
      }
    }
    if (type === 'suite') {
      if (task.mode === MODE_SKIP) skipAll(task)
      else if (task.mode === MODE_TODO) todoAll(task)
      else interpretModes(task, includeTask, onlyMode)
    }
  }
}

// ------------------------------------------------------------ the run loop
//
// The loop follows @vitest/runner's runTest/runSuite (chunk-artifact.js:
// 2607-2640 callSuiteHook, 2906-3060 runTest, 3104-3200 runSuite) in the three
// things a test can observe:
//
// 1. Order. Tests and describes run in the order the file declared them.
//    beforeEach runs outermost first; afterEach and afterAll run innermost
//    first and, inside one suite, newest first: `sequence.hooks` is 'stack' by
//    default (getSuiteHooks, :2566-2571). A beforeEach that returns a function
//    has it called after afterEach, newest first (callCleanupHooks, :2866).
// 2. Hooks run on every test, failed or not; a skipped or todo task runs
//    neither its function nor any hook, but is counted and keeps its name
//    (:3111-3121).
// 3. Time between tasks, counted in microtasks. vitest awaits its way from one
//    test to the next — onAfterTryTask, the afterEach chain, cleanups, fixture
//    cleanup, onFinished, onAfterRunTask, then the next test's onBeforeRunTask,
//    aroundEach, onBeforeTryTask and the beforeEach chain, each hook through
//    limitMaxConcurrency and its timeout wrapper. A promise a test left running
//    keeps settling across that walk, so the state the next test starts from
//    depends on its length. Measured with one queueMicrotask chain started at
//    the end of a test body (docs/notes/2026-12-14-b1-dev-compile.md §3):
//
//                                       vitest 4.1.12   this loop before
//      body end -> first afterEach            10               3
//      each further hook                      7-8              1
//      last afterEach -> first beforeEach     27               1
//      last beforeEach -> next body            8               2
//
//    The walk here is not the same code, so it pays the difference in plain
//    microtasks at the same four places. No macrotask lies between two tests in
//    either runner, and none is added here.
const HOPS = (() => {
  // AETOX_VITEST_HOPS=hook,between,toBody,suiteExit,afterBody overrides the
  // calibration for a re-measurement; it is not a setting anyone needs otherwise.
  const d = { hook: 5, between: 18, toBody: 5, suiteExit: 6, afterBody: 1 }
  const raw = globalThis.process && process.env && process.env.AETOX_VITEST_HOPS
  if (raw) {
    const [hook, between, toBody, suiteExit, afterBody] = String(raw).split(',').map(Number)
    return { hook, between, toBody, suiteExit, afterBody }
  }
  return d
})()

// What the project's config says a test starts from (`viteconf.rs`).
let projectConfig = { testTimeout: 5000 }
let config = { ...projectConfig }
function freshMocks() {
  if (config.restoreMocks) vi.restoreAllMocks()
  if (config.mockReset) vi.resetAllMocks()
  if (config.clearMocks) vi.clearAllMocks()
  if (config.unstubEnvs) vi.unstubAllEnvs()
  if (config.unstubGlobals) vi.unstubAllGlobals()
}

const SKIPPED = Symbol('aetox.skipped')
function contextOf(suite, t, name, hooks) {
  const stop = new AbortController()
  const file = { type: 'suite', name: testPath, filepath: testPath, meta: {} }
  hooks.stop = stop
  return {
    task: { type: 'test', name: t.name, fullName: name, id: name, mode: 'run', meta: {}, file, suite: { name: suite.name, file }, result: undefined, timeout: t.timeout ?? config.testTimeout },
    expect,
    signal: stop.signal,
    skip: (a, b) => {
      if (a === false) return
      const note = typeof a === 'string' ? a : b
      throw { [SKIPPED]: true, message: 'skipped' + (note ? ': ' + note : '') }
    },
    annotate: async () => {},
    onTestFinished,
    onTestFailed,
  }
}

async function hops(k) {
  for (let i = 0; i < k; i++) await null
}

async function callHook(fn, args) {
  if (HOPS.hook) await hops(HOPS.hook)
  return fn(...args)
}

async function runTask(suite, t, before, after, out, off) {
  const name = fullName(suite, t.name)
  if (off || t.mode === MODE_SKIP || t.mode === MODE_TODO) {
    out.skipped++
    out.flat.push({ name, skipped: true })
    return
  }
  // `retry` gives a test that failed another chance, `repeats` asks it again of one
  // that passed; every turn has its hooks.
  const wants = t.retry ?? config.retry ?? 0
  const again = typeof wants === 'object' ? wants.count ?? 0 : wants
  let end
  for (let turn = 0; turn <= t.repeats; turn++) {
    for (let left = again; ; left--) {
      end = await runOnce(suite, t, name, before, after)
      if (!end.failure || left <= 0) break
    }
    if (end.failure) break
  }
  const { failure, stack, skipped } = end
  if (skipped && !failure) {
    out.skipped++
    out.flat.push({ name, skipped: true })
  } else if (failure) {
    out.failed++
    out.failures.push({ name, message: failure, stack })
    out.flat.push({ name, ok: false, message: failure })
  } else {
    out.passed++
    out.flat.push({ name, ok: true })
  }
  if (HOPS.between) await hops(HOPS.between)
}

async function runOnce(suite, t, name, before, after) {
  let failure = null
  let stack = ''
  // The test's own end hooks: onTestFinished runs after afterEach whatever
  // the outcome, onTestFailed only when the test failed, and both newest
  // first ("stack") — @vitest/runner chunk-artifact.js:2939-2990, 2573-2605.
  const hooks = { finished: [], failed: [], name, asserted: 0, expected: null, soft: [], shots: {}, state: {} }
  const cleanups = []
  let skipped = false
  activeTest = hooks
  const ctx = contextOf(suite, t, name, hooks)
  freshMocks()
  try {
    for (const fn of before) {
      const r = await callHook(fn, [ctx, ctx.task.suite])
      if (typeof r === 'function') cleanups.push(r)
    }
    if (HOPS.toBody) await hops(HOPS.toBody)
    const body = t.fixtures ? () => withFixtures(t, ctx, () => t.fn(ctx)) : () => t.fn(ctx)
    await withTimeout(body, t.timeout ?? config.testTimeout)
    if (hooks.soft.length) throw hooks.soft[0]
    if (hooks.expected === 'some' && hooks.asserted === 0) throw new Error('expected any number of assertion, but got none')
    if (typeof hooks.expected === 'number' && hooks.expected !== hooks.asserted) {
      throw new Error('expected number of assertions to be ' + hooks.expected + ', but got ' + hooks.asserted)
    }
  } catch (e) {
    if (e && e[SKIPPED]) skipped = true
    else {
      failure = String((e && e.message) || e)
      stack = (e && e.stack) || ''
    }
  }
  ctx.task.result = { state: skipped ? 'skip' : failure ? 'fail' : 'pass', errors: failure ? [{ message: failure }] : undefined }
  // inline, not through hops(): a call to an async function costs a tick of its own
  for (let i = 0; i < HOPS.afterBody; i++) await null
  for (const fn of after) {
    try {
      await callHook(fn, [ctx, ctx.task.suite])
    } catch (e) {
      if (!failure) failure = 'afterEach: ' + String((e && e.message) || e)
    }
  }
  for (const fn of cleanups.reverse()) {
    try {
      await fn()
    } catch (e) {
      if (!failure) failure = 'beforeEach cleanup: ' + String((e && e.message) || e)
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
  // test.fails flips the verdict after the hooks, exactly where the source
  // flips it (chunk-artifact.js:3037-3046)
  if (t.fails) failure = failure ? null : 'Expect test to fail'
  return { failure, stack, skipped }
}

async function runSuite(suite, inheritedBefore, inheritedAfter, out, inheritedOff) {
  const off = inheritedOff || suite.mode === MODE_SKIP || suite.mode === MODE_TODO
  if (!off) for (const fn of suite.beforeAll) await fn()
  const before = inheritedBefore.concat(suite.before)
  const after = suite.after.slice().reverse().concat(inheritedAfter)
  for (const { type, task } of suite.tasks) {
    if (type === 'test') await runTask(suite, task, before, after, out, off)
    else await runSuite(task, before, after, out, off)
  }
  if (!off) for (const fn of suite.afterAll.slice().reverse()) await fn()
  if (!off && suite !== root && HOPS.suiteExit) await hops(HOPS.suiteExit)
}

// testless is what vitest fails for having no test in it: one failure without a
// name for a file that declared nothing (chunk-artifact.js:3233), else one for
// each describe that would run and holds none at any depth (:3189, hasTests
// :1469). One that is skipped, or whose every task is (:984), is left alone. The
// caller knows the file and the project's passWithNoTests, so it decides.
function testless() {
  if (root.tasks.length === 0) return [{ name: '' }]
  const hasTests = (s) => s.tests.length > 0 || s.children.some((c) => c.async || hasTests(c))
  const off = (s) =>
    s.mode !== MODE_RUN ||
    (s.tasks.length > 0 && s.tasks.every(({ type, task }) => (type === 'test' ? task.mode !== MODE_RUN : off(task))))
  const out = []
  const look = (suite) => {
    for (const c of suite.children) {
      // What an async body declares after an await is not in the suite here.
      if (c.async || off(c)) continue
      if (hasTests(c)) look(c)
      else out.push({ name: fullName(suite, c.name), message: 'No test found in suite ' + c.name })
    }
  }
  look(root)
  return out
}

// A mocked module is built as CommonJS and reads vi from here: the factory a
// test wrote runs inside that module, and a vi.mock factory is expected to be
// able to call vi.fn().
globalThis.__aetoxVi = { vi }

globalThis.__aetoxVitest = {
  run: async (given) => {
    if (given) {
      testPath = given.file || ''
      projectConfig = { ...projectConfig, ...given.config }
      config = { ...projectConfig }
    }
    const out = { passed: 0, failed: 0, skipped: 0, failures: [], flat: [] }
    interpretModes(root, false, someTasksAreOnly(root))
    out.testless = testless()
    await runSuite(root, [], [], out, false)
    return out
  },
}

// Types are the checker's; at run time these do nothing, whatever is asked.
const nothing = new Proxy(function () {}, { get: (_t, k) => (k === 'then' || typeof k === 'symbol' ? undefined : nothing), apply: () => nothing })
const expectTypeOf = () => nothing
const assertType = () => {}
const inject = () => undefined
const absent = (name) => () => {
  throw new Error(name + ' is not supported here: run this file with vitest')
}
const bench = absent('bench')
const aroundEach = absent('aroundEach')
const aroundAll = absent('aroundAll')
const createExpect = absent('createExpect')
const vitest = vi
const suite = describe

// The words of chai's `assert` that tests use, over the matchers above.
function assert(ok, message) {
  if (!ok) throw new Error(message || 'expected ' + show(ok) + ' to be truthy')
}
const say = (check) => (...args) => {
  try {
    check(...args)
  } catch (e) {
    const last = args[check.length]
    throw typeof last === 'string' ? new Error(last + ': ' + e.message) : e
  }
}
Object.assign(assert, {
  ok: say((v) => expect(v).toBeTruthy()), isOk: say((v) => expect(v).toBeTruthy()), isNotOk: say((v) => expect(v).toBeFalsy()),
  equal: say((a, b) => { if (a != b) expect(a).toBe(b) }), notEqual: say((a, b) => { if (a == b) expect(a).not.toBe(b) }),
  strictEqual: say((a, b) => expect(a).toBe(b)), notStrictEqual: say((a, b) => expect(a).not.toBe(b)),
  deepEqual: say((a, b) => expect(a).toStrictEqual(b)), notDeepEqual: say((a, b) => expect(a).not.toStrictEqual(b)),
  isTrue: say((v) => expect(v).toBe(true)), isFalse: say((v) => expect(v).toBe(false)),
  isNull: say((v) => expect(v).toBeNull()), isNotNull: say((v) => expect(v).not.toBeNull()),
  isUndefined: say((v) => expect(v).toBeUndefined()), isDefined: say((v) => expect(v).toBeDefined()), exists: say((v) => expect(v).not.toBeNullable()),
  isArray: say((v) => expect(Array.isArray(v)).toBe(true)), typeOf: say((v, t) => expect(v).toBeTypeOf(t)), instanceOf: say((v, c) => expect(v).toBeInstanceOf(c)),
  include: say((v, x) => expect(v).toContain(x)), notInclude: say((v, x) => expect(v).not.toContain(x)),
  match: say((v, re) => expect(v).toMatch(re)), lengthOf: say((v, n) => expect(v).toHaveLength(n)), property: say((v, k) => expect(v).toHaveProperty(k)),
  throws: (fn, want) => expect(fn).toThrow(want), fail: expect.fail,
})

export {
  expectTypeOf,
  assertType,
  inject,
  bench,
  aroundEach,
  aroundAll,
  createExpect,
  vitest,
  suite,
  assert,
  describe,
  it,
  test,
  expect,
  beforeEach,
  afterEach,
  beforeAll,
  afterAll,
  vi,
  automock as __aetoxAutomock,
  aetoxHoist as __aetoxHoist,
  aetoxRegisterActual as __aetoxRegisterActual,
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
