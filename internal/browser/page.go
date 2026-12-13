package browser

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
)

// pageCWD is where the page's process.cwd() answer is written in. pageHTML is
// one const for every page and the project root is not, so the root goes in
// where the page is served, quoted as a JS string: a root with a backslash, a
// space or Thai text in it is then still that path and not a broken script.
const pageCWD = "__AETOX_PAGE_CWD__"

// The page is deliberately empty: a DOM the test can own from the first line,
// an import map that answers 'vitest' with the host's own shim, and one module
// that runs the test bundle and settles __aetoxDone.
const pageHTML = `<!doctype html>
<meta charset="utf-8">
<title>aetox-rt test</title>
<script>
  // The page stands where the Wails WebView stands: the app always has window.go
  // and window.runtime there, and a binding the project's doubles do not carry
  // must answer like an empty first frame, not throw. Anything a test asserts on
  // is still the project's own vi.fn double; this is only the floor.
  function aetoxStub() {
    const fn = function () { return Promise.resolve(undefined) }
    return new Proxy(fn, {
      get: function (t, k) { return k in t ? t[k] : aetoxStub() },
      apply: function () { return Promise.resolve(undefined) },
    })
  }
  window.go = window.go || aetoxStub()
  window.runtime = window.runtime || aetoxStub()
  // A vitest jsdom test has process, and libraries read it before they do
  // anything else: @testing-library/svelte registers its beforeEach/afterEach
  // cleanup only when typeof process is not undefined (src/index.js:7), so a
  // page without one keeps every test's DOM and the next getByText finds two.
  // Only the shape those checks read is here; nothing in the page needs the
  // real thing, and a project that wants more can set it in a setup file.
  window.process = window.process || {
    env: {},
    argv: [],
    version: '',
    versions: {},
    platform: 'browser',
    cwd: function () { return __AETOX_PAGE_CWD__ },
    nextTick: function (fn) { return Promise.resolve().then(fn) },
  }
</script>
<script type="importmap">{"imports":{"vitest":"/shim.js","node:fs":"/fs.js","node:path":"/path.js","node:vm":"/node.js","node:crypto":"/node.js","node:os":"/node.js","node:perf_hooks":"/node.js","node:inspector/promises":"/node.js","node:module":"/node.js"}}</script>
<script type="module">
  window.__aetoxDone = new Promise(function (resolve) { window.__aetoxResolve = resolve })
</script>
<script type="module" src="/run.js"></script>
`

// globalsJS puts the test API on globalThis before anything else is imported.
// A library that registers its cleanup by looking for a global afterEach —
// testing-library among them — asks while it loads, so this has to run first.
const globalsJS = `{
  const vitest = await import('/shim.js')
  const names = ['describe', 'it', 'test', 'expect', 'beforeEach', 'afterEach', 'beforeAll', 'afterAll', 'vi']
  for (const name of names) {
    if (vitest[name] !== undefined && globalThis[name] === undefined) globalThis[name] = vitest[name]
  }
}
`

// nodeShimJS answers the node modules a page cannot have. The list is measured,
// not guessed: across the 584 test files the corpus imports node:fs (35),
// node:path (10), and node:crypto, node:inspector/promises, node:module,
// node:os, node:perf_hooks and node:vm once each. Every one of them used to be
// an unmapped specifier — the browser then tried to fetch 'node:vm' as a URL,
// the CORS check refused the scheme, and the whole module graph failed with
// "Failed to fetch dynamically imported module", which named neither the file
// nor the import. Two files in the corpus failed that way.
const nodeShimJS = `
// A deterministic 64-bit FNV-1a, hex — a page has no synchronous SHA-256 and
// the callers use a digest as a key, not as a signature.
function digest(algo, data) {
  const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : new Uint8Array(data)
  let h1 = 0x811c9dc5, h2 = 0x01000193
  for (let i = 0; i < bytes.length; i++) {
    h1 = Math.imul(h1 ^ bytes[i], 0x01000193) >>> 0
    h2 = Math.imul(h2 + bytes[i] + i, 0x85ebca6b) >>> 0
  }
  const hex = (n) => n.toString(16).padStart(8, '0')
  return hex(h1) + hex(h2)
}
export function createHash(algo) {
  const parts = []
  return {
    update(d) { parts.push(typeof d === 'string' ? d : new TextDecoder().decode(d)); return this },
    digest(enc) { return digest(algo, parts.join('')) },
  }
}
export function randomBytes(n) {
  const b = new Uint8Array(n)
  if (globalThis.crypto && crypto.getRandomValues) crypto.getRandomValues(b)
  return b
}
export function randomUUID() { return crypto.randomUUID ? crypto.randomUUID() : '00000000-0000-4000-8000-000000000000' }
export function cpus() {
  const n = (navigator && navigator.hardwareConcurrency) || 4
  return Array.from({ length: n }, () => ({ model: 'browser', speed: 0, times: { user: 0, nice: 0, sys: 0, idle: 0, irq: 0 } }))
}
export function totalmem() { return (navigator && navigator.deviceMemory ? navigator.deviceMemory : 8) * 1024 * 1024 * 1024 }
export function freemem() { return totalmem() / 2 }
export const performance = globalThis.performance
export const now = () => performance.now()
export function runInNewContext(code, sandbox, options) {
  const box = sandbox || {}
  const src = 'with (__sandbox) { ' + String(code) + String.fromCharCode(10) + '}'
  // eslint-disable-next-line no-new-func
  const fn = new Function('__sandbox', src)
  const proxy = new Proxy(box, { has: () => true, get: (t, k) => (k in t ? t[k] : globalThis[k]) })
  return fn(proxy)
}
export function createRequire(url) {
  return function require(id) {
    throw new Error('createRequire(' + String(url) + ')(' + String(id) + '): a native module cannot be loaded in a page')
  }
}
export class Session {
  constructor() { throw new Error('inspector.Session is not available in a page') }
}
export default { createHash, randomBytes, randomUUID, cpus, totalmem, freemem, performance, now, runInNewContext, createRequire, Session }
`

// runJS imports the bundle and hands back what the shim collected. A bundle
// that cannot be imported answers with loadError instead of leaving the promise
// unsettled, because a test that never answers is a timeout with no reason.
const runJS = `try {
  await import('/test.mjs')
} catch (e) {
  // The stack, not only the message: a bundle that loads but throws on its
  // first binding call names the file and line in the stack and nowhere else.
  window.__aetoxResolve({ loadError: String((e && (e.stack || e.message)) || e) })
  throw e
}
const runner = globalThis.__aetoxVitest
if (!runner) {
  window.__aetoxResolve({ loadError: 'the vitest shim did not load' })
} else {
  window.__aetoxResolve(await runner.run())
}
`

// Page is one browser tab fed by a loopback server: the page, the vitest shim,
// and whichever test bundle is current. Every file navigates, so the realm — and
// with it every module and global — is fresh, while the browser start-up is paid
// once for the run.
type Page struct {
	b    *Browser
	ln   net.Listener
	srv  *http.Server
	sess string
	base string
	// root bounds node:fs for the page: a test reads its own project, never the
	// rest of the disk.
	root string

	mu      sync.Mutex
	bundle  []byte
	shim    []byte
	globals bool
	// label is the file this page is running now, for the memory probe.
	label string
	// assets is the directory the current bundle's chunks live in, when the
	// build split them out. Empty for a single-file bundle.
	assets string
	// ctx is this page's browser context, so its cookies and storage are its
	// own. Empty when the browser refused to make one.
	ctx string
	// target is the tab id, which is what Refresh closes to end a renderer.
	target string
}

// Start launches the browser this process will share between its workers: one
// process, a page each, instead of a browser each.
func Start() (*Browser, error) {
	bin, err := Find()
	if err != nil {
		return nil, err
	}
	return Launch(bin)
}

// Open starts a browser, serves one page and attaches a tab to it.
func Open(browserPath, rtdPath, root string) (*Page, error) {
	bin := browserPath
	if bin == "" {
		var err error
		if bin, err = Find(); err != nil {
			return nil, err
		}
	}
	b, err := Launch(bin)
	if err != nil {
		return nil, err
	}
	p, err := OpenOn(b, rtdPath, root)
	if err != nil {
		b.Kill()
		return nil, err
	}
	return p, nil
}

// OpenOn starts a page on a browser already running in this process. One browser
// holds several pages, and every page is its own realm, so a worker gets the
// isolation of a fresh realm without the memory of a second browser — eight
// browsers cost five gigabytes where eight pages cost one.
func OpenOn(b *Browser, rtdPath, root string) (*Page, error) {
	shim, err := moduleSource(rtdPath, "vitest")
	if err != nil {
		return nil, err
	}
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	// The page's cwd and the boundary its node:fs calls are held to are one
	// directory, and both are compared against paths the test writes: keep it
	// absolute, so a relative root cannot become two answers.
	if abs, aerr := filepath.Abs(root); aerr == nil {
		root = abs
	}
	p := &Page{b: b, ln: ln, shim: shim, root: root, base: "http://" + ln.Addr().String()}
	p.srv = &http.Server{Handler: p}
	go p.srv.Serve(ln)
	sess, ctxID, tgt, err := b.NewPageInContext()
	if err != nil {
		p.Close()
		return nil, err
	}
	p.sess, p.ctx, p.target = sess, ctxID, tgt
	return p, nil
}

// Browser is the process this page talks to, for a caller that owns it.
func (p *Page) Process() *Browser { return p.b }

// Browser is the binary this page drives, for the report.
func (p *Page) Browser() string { return p.b.cmd.Path }

// setLabel names the file this page is about to run, so a memory sample says
// which file it was taken around. It changes nothing a run does.
func (p *Page) setLabel(name string) {
	p.mu.Lock()
	p.label = name
	p.mu.Unlock()
}

// ServeHTTP is the page's whole site: four paths, none of them cached, because
// a navigation must never open the previous test's bundle.
func (p *Page) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	p.mu.Lock()
	bundle, shim, globals := p.bundle, p.shim, p.globals
	p.mu.Unlock()
	switch r.URL.Path {
	case "/":
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		// process.cwd() in the page is the project root, the same directory the
		// file's node:fs calls are bounded by: a test that reads one and then
		// the other resolves one path, not two.
		fmt.Fprint(w, strings.ReplaceAll(pageHTML, pageCWD, strconv.Quote(filepath.ToSlash(p.root))))
	case "/run.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		if globals {
			fmt.Fprint(w, globalsJS+runJS)
		} else {
			fmt.Fprint(w, runJS)
		}
	case "/shim.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		w.Write(shim)
	case "/fs.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		fmt.Fprint(w, fsJS)
	case "/path.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		fmt.Fprint(w, pathJS)
	case "/node.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		fmt.Fprint(w, nodeShimJS)
	case "/__fs":
		p.fsHandler(w, r)
	case "/test.mjs":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		w.Write(bundle)
	default:
		if !p.serveAsset(w, r) {
			http.NotFound(w, r)
		}
	}
}

// Run navigates to the page with bundle as the test and returns what the shim
// reported. The bundle travels before the navigation, so the page that loads is
// the one that asks for it.
func (p *Page) Run(bundle []byte, globals bool) (json.RawMessage, error) {
	p.mu.Lock()
	p.bundle = bundle
	p.globals = globals
	p.mu.Unlock()
	// A fresh realm is not a fresh profile: localStorage, IndexedDB, cookies and
	// a service worker's cache are per origin and outlive the navigation that
	// replaced the document. vitest gives every file its own jsdom, so a file
	// that found another's storage was reading state no test wrote. Clearing
	// before the navigation is what makes the page the isolation it claims to
	// be, and it also bounds what a run leaves on disk.
	p.clearStorage()
	p.Probe("before")
	url := fmt.Sprintf("%s/?t=%d", p.base, time.Now().UnixNano())
	if err := p.b.Navigate(p.sess, url); err != nil {
		return nil, err
	}
	var out json.RawMessage
	if err := p.b.Evaluate(p.sess, "window.__aetoxDone", &out); err != nil {
		return nil, err
	}
	p.Probe("after")
	return out, nil
}

// Refresh replaces this page's tab with a fresh one in a fresh context. The tab
// that ran the files so far is closed with its context, and a renderer that
// held every realm it ever ran with it: measured on this machine, a page's
// renderer reached 600 MB of working set on a 50 MB live heap after sixty files,
// and nothing inside the page gives that back. The listener, the shim and the
// page's own identity stay where they are, so a caller holds the same Page.
func (p *Page) Refresh() error {
	p.mu.Lock()
	target, ctx := p.target, p.ctx
	p.target = ""
	p.mu.Unlock()
	if target != "" {
		p.b.Call("", "Target.closeTarget", map[string]any{"targetId": target}, nil)
	}
	sess, tgt, err := p.b.NewTargetInContext(ctx)
	if err != nil {
		return err
	}
	p.mu.Lock()
	p.sess, p.target = sess, tgt
	p.mu.Unlock()
	return nil
}

// serveAsset answers a split bundle's chunk: a file the build wrote beside the
// entry, whose name is a content hash and whose bytes cannot change under that
// name. That is what makes the cache header safe across navigations, and it is
// the whole point of splitting: one copy of the Svelte runtime is fetched once
// and read from the memory cache by every later file in this tab.
func (p *Page) serveAsset(w http.ResponseWriter, r *http.Request) bool {
	p.mu.Lock()
	dir := p.assets
	p.mu.Unlock()
	if dir == "" {
		return false
	}
	name := strings.TrimPrefix(r.URL.Path, "/")
	if name == "" || name != filepath.Base(name) || strings.HasPrefix(name, ".") {
		return false
	}
	switch filepath.Ext(name) {
	case ".mjs", ".js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
	case ".css":
		w.Header().Set("Content-Type", "text/css; charset=utf-8")
	default:
		return false
	}
	full := filepath.Join(dir, name)
	if filepath.Dir(full) != filepath.Clean(dir) {
		return false
	}
	b, err := os.ReadFile(full)
	if err != nil {
		return false
	}
	w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
	w.Write(b)
	return true
}

// setAssets names the directory this page serves a split bundle's chunks from.
func (p *Page) setAssets(dir string) {
	p.mu.Lock()
	p.assets = dir
	p.mu.Unlock()
}

// clearStorage empties this page's origin in its own browser context: every
// kind of storage the profile keeps for an origin, and the cookies with it.
// Both calls are browser-scoped; the context id is what keeps one page's clear
// from reaching another's.
func (p *Page) clearStorage() {
	// The clear runs in the document that is about to be replaced, so it costs
	// one round trip and no new storage backend: Storage.clearDataForOrigin
	// with every type made the browser open the quota and IndexedDB managers
	// for each context and was measured at +700 MB, while this reads the same
	// keys through the realm that already has them open.
	p.b.Call(p.sess, "Runtime.evaluate", map[string]any{
		"expression": `(async () => {
  try { localStorage.clear() } catch (e) {}
  try { sessionStorage.clear() } catch (e) {}
  try {
    for (const c of document.cookie.split(';')) {
      const name = c.split('=')[0].trim()
      if (name) document.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/'
    }
  } catch (e) {}
  return true
})()`,
		"awaitPromise":  true,
		"returnByValue": true,
	}, nil)
	if err := p.b.Call(p.sess, "Network.clearBrowserCookies", nil, nil); err != nil && os.Getenv("AETOX_TIMING") != "" {
		fmt.Fprintf(os.Stderr, "browser: Network.clearBrowserCookies: %v\n", err)
	}
}

// HeapMB is the size of the page's V8 heap in MB, total rather than live: it is
// the number a renderer's working set follows, and 0 when the page cannot say.
func (p *Page) HeapMB() float64 {
	var heap struct {
		TotalSize float64 `json:"totalSize"`
	}
	if err := p.b.Call(p.sess, "Runtime.getHeapUsage", nil, &heap); err != nil {
		return 0
	}
	return heap.TotalSize / (1024 * 1024)
}

// Close shuts this page's server and its tab down, and disposes of the browser
// context it opened so nothing it stored outlives it. The browser itself
// belongs to whoever launched it: a shared one outlives every page on it.
func (p *Page) Close() {
	if p.srv != nil {
		p.srv.Close()
	}
	if p.target != "" && p.b != nil {
		p.b.Call("", "Target.closeTarget", map[string]any{"targetId": p.target}, nil)
		p.target = ""
	}
	if p.ctx != "" && p.b != nil {
		p.b.Call("", "Target.disposeBrowserContext", map[string]any{"browserContextId": p.ctx}, nil)
		p.ctx = ""
	}
}

// moduleSource asks the host for the text of a module it answers itself. One
// copy of the vitest shim exists, in the host binary; the page serves that one.
func moduleSource(rtdPath, name string) ([]byte, error) {
	if rtdPath == "" {
		return nil, fmt.Errorf("browser: the host binary is needed to serve %q, and none was found", name)
	}
	out, err := exec.Command(rtdPath, "--print-module", name).Output()
	if err != nil {
		return nil, fmt.Errorf("browser: %s --print-module %s: %w", rtdPath, name, err)
	}
	if len(out) == 0 {
		return nil, fmt.Errorf("browser: the host printed no source for %q", name)
	}
	return out, nil
}
