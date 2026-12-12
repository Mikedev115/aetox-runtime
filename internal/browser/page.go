package browser

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os/exec"
	"sync"
	"time"
)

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
    cwd: function () { return '/' },
    nextTick: function (fn) { return Promise.resolve().then(fn) },
  }
</script>
<script type="importmap">{"imports":{"vitest":"/shim.js","node:fs":"/fs.js","node:path":"/path.js"}}</script>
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
	// ctx is this page's browser context, so its cookies and storage are its
	// own. Empty when the browser refused to make one.
	ctx string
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
	p := &Page{b: b, ln: ln, shim: shim, root: root, base: "http://" + ln.Addr().String()}
	p.srv = &http.Server{Handler: p}
	go p.srv.Serve(ln)
	sess, ctxID, err := b.NewPageInContext()
	if err != nil {
		p.Close()
		return nil, err
	}
	p.sess, p.ctx = sess, ctxID
	return p, nil
}

// Browser is the process this page talks to, for a caller that owns it.
func (p *Page) Process() *Browser { return p.b }

// Browser is the binary this page drives, for the report.
func (p *Page) Browser() string { return p.b.cmd.Path }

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
		fmt.Fprint(w, pageHTML)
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
	case "/__fs":
		p.fsHandler(w, r)
	case "/test.mjs":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		w.Write(bundle)
	default:
		http.NotFound(w, r)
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
	url := fmt.Sprintf("%s/?t=%d", p.base, time.Now().UnixNano())
	if err := p.b.Navigate(p.sess, url); err != nil {
		return nil, err
	}
	var out json.RawMessage
	if err := p.b.Evaluate(p.sess, "window.__aetoxDone", &out); err != nil {
		return nil, err
	}
	return out, nil
}

// Close shuts this page's server and its tab down, and disposes of the browser
// context it opened so nothing it stored outlives it. The browser itself
// belongs to whoever launched it: a shared one outlives every page on it.
func (p *Page) Close() {
	if p.srv != nil {
		p.srv.Close()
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
