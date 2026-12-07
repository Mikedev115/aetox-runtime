package bundle

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/evanw/esbuild/pkg/api"
)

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
	comps map[string]SvelteOut
	// seen remembers when each component was compiled, so a dev rebuild redoes
	// only what changed instead of compiling the project again.
	seen map[string]time.Time
	mu   sync.Mutex
	// compile serialises the host jobs: esbuild asks for several components at
	// once, and one host per component put eight 250 MB processes on the machine
	// for a single test file.
	compile sync.Mutex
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
	return &svelteCache{root: root, store: store, rtd: rtd, comps: map[string]SvelteOut{}, seen: map[string]time.Time{}}
}

// get reads the cache under its own lock, the way put writes it.
func (c *svelteCache) get(path string) (SvelteOut, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	out, ok := c.comps[filepath.ToSlash(path)]
	return out, ok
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
		out, err := Transform(c.rtd, c.root, c.store, []SvelteSource{{File: path, Source: string(res.Code), Kind: "module"}})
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
	out, err := Transform(c.rtd, c.root, c.store, []SvelteSource{{File: path, Source: string(js)}})
	if err != nil || len(out) == 0 {
		return SvelteOut{}, err
	}
	if out[0].Err != "" {
		return SvelteOut{}, fmt.Errorf("%s: %s", path, out[0].Err)
	}
	c.put(out[0])
	return out[0], nil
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
			stamps[filepath.ToSlash(p)] = info.ModTime()
			if _, done := c.comps[filepath.ToSlash(p)]; done && c.seen[filepath.ToSlash(p)].Equal(info.ModTime()) {
				return nil // already compiled from this exact file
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
				batch = append(batch, SvelteSource{File: f, Source: string(res.Code), Kind: "module"})
				continue
			}
			js, err := stripTS(raw, f)
			if err != nil {
				return err
			}
			batch = append(batch, SvelteSource{File: f, Source: string(js)})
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
				comp, ok := c.comps[filepath.ToSlash(args.Path)]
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
				comp, ok := c.comps[filepath.ToSlash(args.Path)]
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
