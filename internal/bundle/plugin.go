package bundle

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/evanw/esbuild/pkg/api"
)

// svelteCacheFormat versions the entries on disk. Bump it when the shape of an
// entry or of the transform's output changes, and every stored component is
// compiled again rather than served stale.
const svelteCacheFormat = 1

// diskEntry is one compiled component, kept beside its source's stamp: a
// component that changed its mtime or size is compiled again and overwrites it.
type diskEntry struct {
	Format   int      `json:"format"`
	Path     string   `json:"path"`
	ModUnixN int64    `json:"modUnixN"`
	Size     int64    `json:"size"`
	Code     string   `json:"code"`
	CSS      string   `json:"css"`
	Warnings []string `json:"warnings,omitempty"`
}

// batchSize is how many components one host job compiles. The compiler and its
// packages are re-read into every fresh isolate, which costs far more than the
// compile itself, so a build pays it as few times as possible.
const batchSize = 250

// svelteCache holds every compiled component of one build, and the CSS each of
// them produced, keyed by absolute path.
type svelteCache struct {
	root  string
	store string
	rtd   string
	// disk is where compiled components outlive the process. Empty when the
	// cache is memory-only (AETOX_NO_SVELTE_CACHE), which is how a cold build is
	// measured.
	disk  string
	comps map[string]SvelteOut
	// seen remembers when each component was compiled, so a dev rebuild redoes
	// only what changed instead of compiling the project again.
	seen map[string]time.Time
	mu   sync.Mutex
	// compile serialises the host jobs: esbuild asks for several components at
	// once, and one host per component put eight 250 MB processes on the machine
	// for a single test file.
	compile sync.Mutex
	// live is the set of rune modules a test file spies on through a namespace,
	// with the names it rewrites (live.go). A shared cache unions the sets of
	// every build that uses it: wrapping a module nothing spies on is harmless
	// (the wrapper calls the implementation), missing one is the whole bug.
	live map[string][]string
	// hasLive is read for every component a build compiles: a corpus that spies
	// on nothing pays one atomic read per component rather than a lock.
	hasLive atomic.Bool
	// dev is a test build's compile: svelte's `dev: true`, and the "development"
	// export condition in every build that uses this cache (NewTestSvelteCache).
	dev bool
}

// SvelteCache keeps compiled components for one run. A suite builds every test
// file on its own, and without a cache shared across those builds each file
// compiles the same components again.
type SvelteCache = svelteCache

// NewSvelteCache is the cache one run shares across its builds.
func NewSvelteCache(root, store, rtd string) *SvelteCache {
	// Absolute here, once: the transform job runs with the store as its cwd and
	// takes a path to its script, so a relative root became
	// ./<root>/<root>/.aetox-rt/... and the host could not find its own driver.
	if abs, err := filepath.Abs(root); err == nil {
		root = abs
	}
	if store == "" {
		store = root
	} else if abs, err := filepath.Abs(store); err == nil {
		store = abs
	}
	disk := ""
	if os.Getenv("AETOX_NO_SVELTE_CACHE") == "" {
		disk = filepath.Join(root, ".aetox-rt", "svelte-cache")
	}
	return &svelteCache{root: root, store: store, rtd: rtd, disk: disk, comps: map[string]SvelteOut{}, seen: map[string]time.Time{}}
}

// NewTestSvelteCache is the cache a test run shares: components compiled the way
// vitest compiles them. The project's vite config takes `svelte()` with its
// defaults, and vite-plugin-svelte sets `dev` whenever the build is not a
// production one — which vitest's mode 'test' is not. The dev output is not a
// cosmetic difference: it wraps the first `await` of every component statement
// in `$.track_reactivity_loss`, one microtask each, and a test that reads the
// DOM after an `await` sees a different paint without it
// (docs/notes/2026-12-14-bucket-37-round3.md §2).
//
// Its components live in their own directory, svelte-cache-dev: an entry is
// keyed by path, mtime and size only, so a production and a dev compile of one
// component would otherwise answer for each other — across processes, and
// across binaries that predate this field. AETOX_SVELTE_DEV=0 gives a test run
// the production compile back, for an A/B.
func NewTestSvelteCache(root, store, rtd string) *SvelteCache {
	c := NewSvelteCache(root, store, rtd)
	if os.Getenv("AETOX_SVELTE_DEV") == "0" {
		return c
	}
	c.dev = true
	if c.disk != "" {
		c.disk = filepath.Join(c.root, ".aetox-rt", "svelte-cache-dev")
	}
	return c
}

// Dev reports whether this cache compiles for a test or dev build.
func (c *svelteCache) Dev() bool { return c != nil && c.dev }

// Trim drops the in-memory copies of compiled components and keeps what the
// disk cache holds. A batch build compiles every component of the project into
// this map and then keeps the code in memory for a reuse only the next chunk
// can ask for; the disk copy answers that at the cost of one read per
// component, and the high-water mark of the process is what a run pays for.
func (c *svelteCache) Trim() {
	if c == nil {
		return
	}
	c.mu.Lock()
	c.comps = map[string]SvelteOut{}
	c.mu.Unlock()
}

// get reads the cache under its own lock, the way put writes it.
func (c *svelteCache) get(path string) (SvelteOut, bool) {
	c.mu.Lock()
	out, ok := c.comps[filepath.ToSlash(path)]
	c.mu.Unlock()
	if ok {
		return out, true
	}
	if out, ok := c.readDisk(path); ok {
		c.mu.Lock()
		c.comps[filepath.ToSlash(path)] = out
		c.mu.Unlock()
		return out, true
	}
	return SvelteOut{}, false
}

// diskFile is where one component's compiled output is kept: a hash of its
// absolute path, so a project can hold thousands without a directory tree.
func (c *svelteCache) diskFile(path string) string {
	sum := sha256.Sum256([]byte(filepath.ToSlash(path)))
	return filepath.Join(c.disk, hex.EncodeToString(sum[:16])+".json")
}

// readDiskAt reads a stored component and answers only when the source still
// has the mtime and size it was compiled from.
func (c *svelteCache) readDiskAt(path string, info fs.FileInfo) (SvelteOut, bool) {
	if c.disk == "" {
		return SvelteOut{}, false
	}
	b, err := os.ReadFile(c.diskFile(path))
	if err != nil {
		return SvelteOut{}, false
	}
	var e diskEntry
	if json.Unmarshal(b, &e) != nil || e.Format != svelteCacheFormat || e.Path != filepath.ToSlash(path) {
		return SvelteOut{}, false
	}
	if e.ModUnixN != info.ModTime().UnixNano() || e.Size != info.Size() {
		return SvelteOut{}, false
	}
	return SvelteOut{File: path, Code: e.Code, CSS: e.CSS, Warnings: e.Warnings}, true
}

func (c *svelteCache) readDisk(path string) (SvelteOut, bool) {
	info, err := os.Stat(path)
	if err != nil {
		return SvelteOut{}, false
	}
	return c.readDiskAt(path, info)
}

// writeDisk stores one compiled component. A failure here costs a recompile in
// a later run and nothing in this one, so it is never an error a build reports.
func (c *svelteCache) writeDisk(o SvelteOut) {
	if c.disk == "" || o.Err != "" {
		return
	}
	info, err := os.Stat(o.File)
	if err != nil {
		return
	}
	e := diskEntry{Format: svelteCacheFormat, Path: filepath.ToSlash(o.File), ModUnixN: info.ModTime().UnixNano(),
		Size: info.Size(), Code: o.Code, CSS: o.CSS, Warnings: o.Warnings}
	b, err := json.Marshal(e)
	if err != nil {
		return
	}
	if err := os.MkdirAll(c.disk, 0o755); err != nil {
		return
	}
	final := c.diskFile(o.File)
	tmp := final + "." + strconv.Itoa(os.Getpid()) + ".tmp"
	if err := os.WriteFile(tmp, b, 0o644); err != nil {
		return
	}
	if err := os.Rename(tmp, final); err != nil {
		os.Remove(tmp)
	}
}

// compileOne compiles a component the pre-pass did not see — the entry build
// starts from one file, so only what it imports is worth compiling.
func (c *svelteCache) compileOne(path string) (SvelteOut, error) {
	if out, ok := c.get(path); ok {
		return out, nil
	}
	c.compile.Lock()
	defer c.compile.Unlock()
	// The first lock may have been held by the goroutine that compiled this very
	// component, so the answer is looked for again before the host is paid for.
	if out, ok := c.get(path); ok {
		return out, nil
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return SvelteOut{}, err
	}
	if isRuneModule(filepath.Base(path)) {
		res := api.Transform(string(raw), api.TransformOptions{Loader: api.LoaderTS, Target: api.ES2022, TsconfigRaw: `{"compilerOptions":{"verbatimModuleSyntax":true}}`})
		if len(res.Errors) > 0 {
			return SvelteOut{}, fmt.Errorf("%s: %s", path, formatMessages(res.Errors))
		}
		out, err := Transform(c.rtd, c.root, c.store, []SvelteSource{{File: path, Source: string(res.Code), Kind: "module", Dev: c.dev}})
		if err != nil || len(out) == 0 {
			return SvelteOut{}, err
		}
		c.put(out[0])
		return out[0], nil
	}
	js, err := stripTS(raw, path)
	if err != nil {
		return SvelteOut{}, err
	}
	out, err := Transform(c.rtd, c.root, c.store, []SvelteSource{{File: path, Source: string(js), Dev: c.dev}})
	if err != nil || len(out) == 0 {
		return SvelteOut{}, err
	}
	if out[0].Err != "" {
		return SvelteOut{}, fmt.Errorf("%s: %s", path, out[0].Err)
	}
	c.put(out[0])
	return out[0], nil
}

// setLive records the rune modules one build's test files spy on.
func (c *svelteCache) setLive(targets map[string][]string) {
	if len(targets) == 0 {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.live == nil {
		c.live = map[string][]string{}
	}
	for path, names := range targets {
		key := strings.ToLower(filepath.ToSlash(path))
		c.live[key] = appendUniqueSorted(c.live[key], names...)
	}
	c.hasLive.Store(true)
}

// liveNames is the names this module's exports are wrapped for, if any.
func (c *svelteCache) liveNames(path string) []string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.live[strings.ToLower(filepath.ToSlash(path))]
}

func (c *svelteCache) put(o SvelteOut) {
	c.mu.Lock()
	c.comps[filepath.ToSlash(o.File)] = o
	if info, err := os.Stat(o.File); err == nil {
		if c.seen == nil {
			c.seen = map[string]time.Time{}
		}
		c.seen[filepath.ToSlash(o.File)] = info.ModTime()
	}
	c.mu.Unlock()
	c.writeDisk(o)
}

// compileAll walks the project for .svelte files and compiles them in batches.
// Files under dist, node_modules, .aetox-rt and .git are not the project's
// source and are left alone.
func (c *svelteCache) compileAll() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	var files []string
	stamps := map[string]time.Time{}
	err := filepath.WalkDir(c.root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name := d.Name()
		if d.IsDir() {
			if p == c.root {
				return nil
			}
			// Build output, dependencies and tool caches are not the project's
			// source: .svelte-check holds compiled copies that are not components.
			if name == "dist" || name == "node_modules" || name == "public" ||
				strings.HasPrefix(name, ".") {
				return fs.SkipDir
			}
			return nil
		}
		switch {
		case strings.EqualFold(filepath.Ext(name), ".svelte"):
		case isRuneModule(name):
			// A rune module is a .js/.ts file ending in .svelte; the svelte
			// compiler owns it, not esbuild.
		default:
			return nil
		}
		if info, serr := d.Info(); serr == nil {
			key := filepath.ToSlash(p)
			stamps[key] = info.ModTime()
			if _, done := c.comps[key]; done && c.seen[key].Equal(info.ModTime()) {
				return nil // already compiled from this exact file
			}
			// Compiled in an earlier run: the store on disk is read before any host
			// is paid for, and only for a file whose mtime and size still match.
			if out, hit := c.readDiskAt(p, info); hit {
				c.comps[key] = out
				c.seen[key] = info.ModTime()
				return nil
			}
		}
		files = append(files, p)
		return nil
	})
	if err != nil {
		return err
	}
	sort.Strings(files)
	if len(files) > 0 && c.rtd == "" {
		return fmt.Errorf("%d .svelte files need the aetox-rtd host, and none was found (set AETOX_RTD)", len(files))
	}
	if c.comps == nil {
		c.comps = make(map[string]SvelteOut, len(files))
	}
	if c.seen == nil {
		c.seen = make(map[string]time.Time, len(files))
	}

	for i := 0; i < len(files); i += batchSize {
		end := i + batchSize
		if end > len(files) {
			end = len(files)
		}
		var batch []SvelteSource
		for _, f := range files[i:end] {
			raw, err := os.ReadFile(f)
			if err != nil {
				return err
			}
			if isRuneModule(filepath.Base(f)) {
				// The whole file is TypeScript, no <script> block around it.
				res := api.Transform(string(raw), api.TransformOptions{
					Loader:      api.LoaderTS,
					Target:      api.ES2022,
					TsconfigRaw: `{"compilerOptions":{"verbatimModuleSyntax":true}}`,
				})
				if len(res.Errors) > 0 {
					return fmt.Errorf("%s: %s", f, formatMessages(res.Errors))
				}
				batch = append(batch, SvelteSource{File: f, Source: string(res.Code), Kind: "module", Dev: c.dev})
				continue
			}
			js, err := stripTS(raw, f)
			if err != nil {
				return err
			}
			batch = append(batch, SvelteSource{File: f, Source: string(js), Dev: c.dev})
		}
		out, err := Transform(c.rtd, c.root, c.store, batch)
		if err != nil {
			return err
		}
		for _, o := range out {
			if o.Err != "" {
				return fmt.Errorf("%s: %s", o.File, o.Err)
			}
			// Keyed with forward slashes: the paths esbuild hands OnLoad carry
			// them even on Windows, and a backslash key never matches.
			c.comps[filepath.ToSlash(o.File)] = o
			if t, ok := stamps[filepath.ToSlash(o.File)]; ok {
				c.seen[filepath.ToSlash(o.File)] = t
			}
			c.writeDisk(o)
		}
	}
	return nil
}

// isRuneModule reports a .svelte.ts / .svelte.js file: Svelte's rune modules,
// which the svelte compiler turns into plain modules.
func isRuneModule(name string) bool {
	lower := strings.ToLower(name)
	return strings.HasSuffix(lower, ".svelte.ts") || strings.HasSuffix(lower, ".svelte.js")
}

// sveltePlugin serves the compiled components to esbuild and turns each
// component's CSS into a module the bundle imports, the way the vite plugin
// extracts styles.
func sveltePlugin(c *svelteCache) api.Plugin {
	return api.Plugin{
		Name: "svelte",
		Setup: func(build api.PluginBuild) {
			build.OnResolve(api.OnResolveOptions{Filter: `\.svelte(\.(ts|js))?$`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				p := args.Path
				if !filepath.IsAbs(p) {
					p = filepath.Join(args.ResolveDir, filepath.FromSlash(p))
				}
				// A rune module is imported as './x.svelte' while the file is
				// './x.svelte.ts': the extension is what tells them apart.
				if strings.HasSuffix(p, ".svelte") {
					for _, cand := range []string{p + ".ts", p + ".js"} {
						if st, err := os.Stat(cand); err == nil && !st.IsDir() {
							p = cand
							break
						}
					}
				}
				return api.OnResolveResult{Path: p, Namespace: "svelte"}, nil
			})

			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: "svelte"}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				// Read under the cache's own lock: OnLoad runs from several
				// goroutines, and a batch build has hundreds of entries loading at
				// once, so an unprotected map read is a data race with compileOne.
				comp, ok := c.get(args.Path)
				if !ok {
					var err error
					comp, err = c.compileOne(args.Path)
					if err != nil {
						return api.OnLoadResult{}, err
					}
				}
				// esbuild calls OnLoad from several goroutines, so the cache is
				// read-only from here on: the import is appended to a copy, never
				// written back into the map.
				js := comp.Code
				// A rune module a test spies on through its namespace is wrapped after
				// the compiler has had it (live.go): the wrapper needs the compiled
				// function, and `$state` needs the compiler.
				if c.hasLive.Load() {
				if names := c.liveNames(args.Path); len(names) > 0 {
					if wrapped, changed := WrapLiveExports([]byte(js), names); changed {
						js = string(wrapped)
					}
				}
				}
				if strings.TrimSpace(comp.CSS) != "" {
					ref := filepath.ToSlash(args.Path) + "?svelte-css"
					js += "\nimport " + strconv.Quote(ref) + ";\n"
				}
				return api.OnLoadResult{
					Contents:   &js,
					Loader:     api.LoaderJS,
					ResolveDir: filepath.Dir(args.Path),
					WatchFiles: []string{args.Path},
				}, nil
			})

			build.OnResolve(api.OnResolveOptions{Filter: `\?svelte-css$`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				return api.OnResolveResult{
					Path:      strings.TrimSuffix(args.Path, "?svelte-css"),
					Namespace: "svelte-css",
				}, nil
			})

			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: "svelte-css"}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				// Read under the cache's own lock: OnLoad runs from several
				// goroutines, and a batch build has hundreds of entries loading at
				// once, so an unprotected map read is a data race with compileOne.
				comp, ok := c.get(args.Path)
				if !ok {
					var err error
					comp, err = c.compileOne(args.Path)
					if err != nil {
						return api.OnLoadResult{}, err
					}
				}
				css := comp.CSS
				return api.OnLoadResult{Contents: &css, Loader: api.LoaderCSS, WatchFiles: []string{args.Path}}, nil
			})
		},
	}
}
