package browser

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"sync/atomic"

	"github.com/aetox/aetox-runtime/internal/bundle"
)

// Options is the browser half of one test run: which project, which host
// binary, and which browser.
type Options struct {
	Root    string
	Rtd     string
	Browser string
	Cache   *bundle.SvelteCache
}

// Runner owns one page for a whole run. Every file navigates the same tab, so
// the browser is started once and each file still gets a fresh realm.
type Runner struct {
	p     *Page
	root  string
	rtd   string
	cache *bundle.SvelteCache
	n     int64
}

// NewRunner starts the browser and the page it serves.
func NewRunner(opt Options) (*Runner, error) {
	cache := opt.Cache
	if cache == nil {
		cache = bundle.NewSvelteCache(opt.Root, "", opt.Rtd)
	}
	p, err := Open(opt.Browser, opt.Rtd, opt.Root)
	if err != nil {
		return nil, err
	}
	return &Runner{p: p, root: opt.Root, rtd: opt.Rtd, cache: cache}, nil
}

// Browser is the binary the run used, for the report.
func (r *Runner) Browser() string { return r.p.Browser() }

// Close ends the browser and its profile directory.
func (r *Runner) Close() { r.p.Close() }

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
	bundled, err := bundle.BuildEntry(bundle.Options{
		Root:  r.root,
		Store: r.root,
		Rtd:   r.rtd,
		Cache: r.cache,
	}, abs, out)
	if err != nil {
		return nil, fmt.Errorf("bundle: %w", err)
	}
	data, err := os.ReadFile(bundled)
	if err != nil {
		return nil, err
	}
	return r.p.Run(data)
}
