package browser

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"sync/atomic"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
)

// Options is the browser half of one test run: which project, which host
// binary, and which browser.
type Options struct {
	Root    string
	Rtd     string
	Browser string
	Cache   *bundle.SvelteCache
	// Globals and SetupFiles are aetox.config.json's test settings, carried
	// here because a DOM test is the one that most often needs them: a library
	// registers its cleanup against a global afterEach, and a setup file is
	// where that project imports it.
	Globals    bool
	SetupFiles []string
	// Shared is a browser this process already runs. A worker that hands one in
	// gets its own page on that browser instead of launching a second one: the
	// page is a fresh realm either way, and a browser per worker was five
	// gigabytes for eight of them.
	Shared *Browser
}

// Runner owns one page for a whole run. Every file navigates the same tab, so
// the browser is started once and each file still gets a fresh realm.
type Runner struct {
	p       *Page
	root    string
	rtd     string
	cache   *bundle.SvelteCache
	n       int64
	globals bool
	setup   []string
	// own is set when this runner launched the browser and must end it. A shared
	// browser is the caller's to close.
	own *Browser
}

// NewRunner starts the browser and the page it serves.
func NewRunner(opt Options) (*Runner, error) {
	start := time.Now()
	cache := opt.Cache
	if cache == nil {
		cache = bundle.NewSvelteCache(opt.Root, "", opt.Rtd)
	}
	var p *Page
	var own *Browser
	if opt.Shared != nil {
		var err error
		p, err = OpenOn(opt.Shared, opt.Rtd, opt.Root)
		if err != nil {
			return nil, err
		}
	} else {
		bin := opt.Browser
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
		own = b
		p, err = OpenOn(b, opt.Rtd, opt.Root)
		if err != nil {
			b.Kill()
			return nil, err
		}
	}
	globals, setup := opt.Globals, opt.SetupFiles
	if !globals && len(setup) == 0 {
		if cfg, cerr := bundle.ReadConfig(opt.Root); cerr == nil {
			globals, setup = cfg.Test.Globals, cfg.Test.SetupFiles
		}
	}
	if os.Getenv("AETOX_TIMING") != "" {
		fmt.Fprintf(os.Stderr, "timing browser-open %d ms\n", time.Since(start).Milliseconds())
	}
	return &Runner{p: p, root: opt.Root, rtd: opt.Rtd, cache: cache, globals: globals, setup: setup, own: own}, nil
}

// Browser is the binary the run used, for the report.
func (r *Runner) Browser() string { return r.p.Browser() }

// Close ends this runner's page, and the browser too when this runner launched
// it. A shared browser is left running for the other pages on it.
func (r *Runner) Close() {
	if r.p != nil {
		r.p.Close()
	}
	if r.own != nil {
		r.own.Kill()
	}
}

// RunFile bundles one test file for the page and runs it there. The bundle is a
// browser build: the same esbuild graph as a host-mode test, with the svelte
// compiler's client output and 'vitest' left to the page's import map.
func (r *Runner) RunFile(file string) (json.RawMessage, error) {
	abs, err := filepath.Abs(file)
	if err != nil {
		return nil, err
	}
	tmp := filepath.Join(r.root, ".aetox-rt", "tmp", "browser")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return nil, err
	}
	n := atomic.AddInt64(&r.n, 1)
	out := filepath.Join(tmp, "test-"+strconv.FormatInt(n, 10)+".mjs")
	bundleStart := time.Now()
	entry, err := bundle.TestEntry(r.root, tmp, abs, r.setup, int(n))
	if err != nil {
		return nil, fmt.Errorf("entry: %w", err)
	}
	bundled, err := bundle.BuildEntry(bundle.Options{
		Root:  r.root,
		Store: r.root,
		Rtd:   r.rtd,
		Cache: r.cache,
	}, entry, out)
	if err != nil {
		return nil, fmt.Errorf("bundle: %w", err)
	}
	data, err := os.ReadFile(bundled)
	if err != nil {
		return nil, err
	}
	bundleMS := time.Since(bundleStart).Milliseconds()
	runStart := time.Now()
	res, err := r.p.Run(data, r.globals)
	if os.Getenv("AETOX_TIMING") != "" {
		fmt.Fprintf(os.Stderr, "timing browser-file %s bundle=%d ms run=%d ms\n", filepath.Base(file), bundleMS, time.Since(runStart).Milliseconds())
	}
	return res, err
}

// RunBundled navigates to a bundle a batch build already wrote for this file.
// The page is the same one every file uses; only the bundle is new.
func (r *Runner) RunBundled(file, bundled string) (json.RawMessage, error) {
	data, err := os.ReadFile(bundled)
	if err != nil {
		return nil, err
	}
	return r.p.Run(data, r.globals)
}
