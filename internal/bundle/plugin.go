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
	mu    sync.Mutex
}

// compileOne compiles a component the pre-pass did not see — the entry build
// starts from one file, so only what it imports is worth compiling.
func (c *svelteCache) compileOne(path string) (SvelteOut, error) {
	c.mu.Lock()
	if out, ok := c.comps[filepath.ToSlash(path)]; ok {
		c.mu.Unlock()
		return out, nil
	}
	c.mu.Unlock()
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
	c.mu.Unlock()
}

// compileAll walks the project for .svelte files and compiles them in batches.
// Files under dist, node_modules, .aetox-rt and .git are not the project's
// source and are left alone.
func (c *svelteCache) compileAll() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	var files []string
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
			files = append(files, p)
		case isRuneModule(name):
			// A rune module is a .js/.ts file ending in .svelte; the svelte
			// compiler owns it, not esbuild.
			files = append(files, p)
		}
		return nil
	})
	if err != nil {
		return err
	}
	sort.Strings(files)
	if len(files) > 0 && c.rtd == "" {
		return fmt.Errorf("%d .svelte files need the aetox-rtd host, and none was found (set AETOX_RTD)", len(files))
	}
	c.comps = make(map[string]SvelteOut, len(files))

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
					Loader:     api.LoaderTS,
					Target:     api.ES2022,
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
