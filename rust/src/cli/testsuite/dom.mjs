// The DOM a test file gets when it runs inside the host instead of in a
// browser page.
//
// The library is named by `--dom=<spec>`: whatever `import()` takes — a file:
// URL the driver was handed, or a package name resolved from the project. It
// must export `Window` (happy-dom, and jsdom's `JSDOM` is wrapped by the caller
// in that case). Nothing here knows which library it is holding.
//
// The installation is vitest's own environment rule (@vitest/environments,
// `populateGlobal`), because a test written for vitest is written against it:
//
//   * `window`, `self`, `top` and `parent` ARE the global object, so a module
//     that reaches either way reaches the same document;
//   * every interface the window owns is reachable by its bare name
//     (`HTMLElement`, `MutationObserver`, `getComputedStyle`), which is what
//     `globals: true` means for a DOM test;
//   * a name BOTH sides define — `Event`, `URL`, `fetch`, `Blob` — resolves to
//     the window's, because that is the copy the page's own code compares
//     against: `node instanceof Event` has to hold for an event a DOM library
//     constructed, and it cannot if `Event` is the host's.
//
// What stays the host's is the machinery a job cannot hand over: `console`,
// `process`, `Buffer`, and the timers. A DOM library's timers are its own task
// manager driven by whatever event loop it found; the driver asks this host for
// its report when the module graph has settled, and a test that moved its
// scheduling onto another loop would answer after that.
export async function install(spec) {
  const started = performance.now()
  const mod = await import(spec)
  // happy-dom's GlobalWindow is the one whose language is this realm's: its Window
  // has none until it is run in a context of its own.
  const Window = mod.GlobalWindow || mod.Window || (mod.default && mod.default.Window)
  if (typeof Window !== 'function') {
    throw new Error(spec + ' does not export Window')
  }
  const win = new Window({
    // The page's URL decides what `location`, relative fetch and cookie jars
    // answer, and vitest uses this one; a test that hard-codes an origin
    // therefore behaves the same here.
    url: 'http://localhost:3000',
    console: globalThis.console,
    settings: { disableErrorCapturing: true },
  })
  const G = globalThis
  const kept = KEEP
  // An assigned name goes here instead of onto the window. Half of a window's
  // surface is a getter with no setter (`navigator` is one), and a test that
  // stubs it — `vi.stubGlobal('navigator', …)` — would throw inside the
  // assignment otherwise. vitest keeps the same map for the same reason.
  const overrides = new Map()
  let installed = 0
  for (const name of Object.getOwnPropertyNames(win)) {
    if (name === 'window' || name === 'self' || name === 'top' || name === 'parent') continue
    if (kept.has(name) || LANGUAGE.has(name) || name.startsWith('__aetox')) continue
    Object.defineProperty(G, name, {
      get() {
        return overrides.has(name) ? overrides.get(name) : win[name]
      },
      set(v) {
        overrides.set(name, v)
      },
      configurable: true,
      // not enumerable, as vitest installs them: a global that shows up in
      // `for (const k in globalThis)` is a global some library will walk into.
      enumerable: false,
    })
    installed++
  }
  // The four names getWindowKeys skips: after this, `window` is the global
  // object and not the window object, which is the identity a test and
  // @testing-library both assume.
  G.window = G
  G.self = G
  G.top = G
  G.parent = G
  // A document created by the window has that window as its view; the page's
  // code here reaches it through the global object, so it has to agree.
  if (G.document && G.document.defaultView) {
    Object.defineProperty(G.document, 'defaultView', {
      get: () => G,
      enumerable: true,
      configurable: true,
    })
  }
  // What vitest's own environment does on teardown (@vitest/environments,
  // teardownWindow): let the library cancel what it has queued, then close the
  // window. A page left open holds its timers, and this host waits for those.
  const close = async () => {
    try {
      if (win.close && win.happyDOM && win.happyDOM.abort) {
        await win.happyDOM.abort()
        win.close()
      } else if (win.happyDOM && win.happyDOM.cancelAsync) {
        win.happyDOM.cancelAsync()
      } else if (win.close) {
        win.close()
      }
    } catch (e) {
      // A page that will not close is not a test result; the job is over
      // either way.
    }
  }
  return { library: spec, ms: Math.round(performance.now() - started), globals: installed, close }
}

// The names are the window's own: 536 of them on happy-dom 21, holding every
// interface a page's code reaches for by bare name (Element, Node,
// getComputedStyle, matchMedia, navigator, document). A window's prototype
// chain adds the four event-target methods and its own close/open/print, which
// are the window's own name space rather than the page's.
// KEEP is what a DOM library must not replace: the host's own surface. See the
// comment at the top for why the timers are in it.
// And the language, which happy-dom's window has a copy of.
const LANGUAGE = new Set([
  'Infinity', 'NaN', 'undefined', 'eval', 'isFinite', 'isNaN', 'parseFloat', 'parseInt', 'decodeURI', 'decodeURIComponent', 'encodeURI',
  'encodeURIComponent', 'escape', 'unescape', 'Object', 'Function', 'Boolean', 'Symbol', 'Error', 'AggregateError', 'EvalError', 'RangeError',
  'ReferenceError', 'SyntaxError', 'TypeError', 'URIError', 'Number', 'BigInt', 'Math', 'Date', 'String', 'RegExp', 'Array', 'Int8Array',
  'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'Float16Array', 'Float32Array', 'Float64Array',
  'BigInt64Array', 'BigUint64Array', 'Map', 'Set', 'WeakMap', 'WeakSet', 'ArrayBuffer', 'SharedArrayBuffer', 'DataView', 'Atomics', 'JSON',
  'WeakRef', 'FinalizationRegistry', 'Promise', 'Reflect', 'Proxy', 'Intl', 'WebAssembly', 'Iterator',
])
const KEEP = new Set([
  'globalThis',
  'global',
  'process',
  'console',
  'Buffer',
  'setTimeout',
  'setInterval',
  'setImmediate',
  'clearTimeout',
  'clearInterval',
  'clearImmediate',
  'queueMicrotask',
])
