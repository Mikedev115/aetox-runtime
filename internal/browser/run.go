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
	// RecycleEvery is how many files one tab may run before it is replaced by a
	// fresh tab in a fresh context, and HeapCapMB is the heap size that forces
	// the same replacement early. Both bound what one renderer can hold: a tab
	// keeps every realm it ever ran, so its working set is a function of how
	// many files it has seen, not of the file in front of it.
	RecycleEvery int
	HeapCapMB    float64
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
	// files counts what this runner's tab has run, for the recycle policy.
	files        int
	recycleEvery int
	heapCapMB    float64
}

// NewRunner starts the browser and the page it serves.
func NewRunner(opt Options) (*Runner, error) {
	start := time.Now()
	cache := opt.Cache
	if cache == nil {
		cache = bundle.NewTestSvelteCache(opt.Root, "", opt.Rtd)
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
	recycle, capMB := opt.RecycleEvery, opt.HeapCapMB
	if recycle == 0 {
		// One file a tab: measured on the same corpus, a tab that ran sixty
		// files held 600 MB of working set, a tab that ran one held sixty, and
		// the fresh tab costs about 30 ms — the cheapest memory a run can buy.
		recycle = envInt("AETOX_PAGE_FILES", 1)
	}
	if capMB == 0 {
		capMB = float64(envInt("AETOX_PAGE_HEAP_MB", 192))
	}
	if os.Getenv("AETOX_TIMING") != "" {
		fmt.Fprintf(os.Stderr, "timing browser-open %d ms\n", time.Since(start).Milliseconds())
	}
	return &Runner{p: p, root: opt.Root, rtd: opt.Rtd, cache: cache, globals: globals, setup: setup, own: own,
		recycleEvery: recycle, heapCapMB: capMB}, nil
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

// envInt reads a positive integer setting, or the default when unset or unusable.
func envInt(name string, def int) int {
	if v := os.Getenv(name); v != "" {
		if n, err := strconv.Atoi(v); err == nil && n > 0 {
			return n
		}
	}
	return def
}

// run navigates the page and applies the recycle policy afterwards: a page that
// failed is replaced so it cannot poison the next file, and one that has seen
// its share of files (or grown past the heap cap) is replaced before its
// renderer keeps the memory.
func (r *Runner) run(data []byte) (json.RawMessage, error) {
	raw, err := r.p.Run(data, r.globals)
	if r.p == nil {
		return raw, err
	}
	r.files++
	recycle := err != nil || (r.recycleEvery > 0 && r.files%r.recycleEvery == 0)
	if !recycle && r.heapCapMB > 0 && r.p.HeapMB() > r.heapCapMB {
		recycle = true
	}
	if recycle {
		refreshStart := time.Now()
		if rerr := r.p.Refresh(); rerr != nil {
			// A browser that cannot make a tab is the browser's problem; the file
			// that just ran keeps its own answer either way.
			fmt.Fprintf(os.Stderr, "browser: refresh: %v\n", rerr)
		}
		if os.Getenv("AETOX_TIMING") != "" {
			fmt.Fprintf(os.Stderr, "timing browser-refresh files=%d %d ms\n", r.files, time.Since(refreshStart).Milliseconds())
		}
	}
	return raw, err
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
	r.p.setLabel(filepath.Base(file))
	r.p.setAssets(filepath.Dir(bundled))
	bundleMS := time.Since(bundleStart).Milliseconds()
	runStart := time.Now()
	res, err := r.run(data)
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
	r.p.setLabel(filepath.Base(file))
	r.p.setAssets(filepath.Dir(bundled))
	return r.run(data)
}
