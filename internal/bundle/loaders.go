package bundle

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"

	"github.com/evanw/esbuild/pkg/api"
)

// The three import queries the harness's code uses on top of a normal import:
// ?raw (the file's text, inlined), ?url (the file emitted as an asset, the URL
// exported) and ?worker (the file bundled as a worker, a constructor exported).
// They are vite's queries; a project that moves to this build keeps its code.

type loaderPlugin struct {
	root   string
	outdir string
	store  string
	minify bool
	// dev resolves package exports the way a test or dev build does: the
	// "development" condition counts. vitest runs vite in mode 'test', which
	// is not production, so `esm-env/development` answers true there; without
	// the condition it answered dev-fallback.js, which reads NODE_ENV — unset in
	// the host — and svelte's runtime ran with DEV false.
	dev bool

	mu      sync.Mutex
	workers []string // worker bundles, relative to outdir
}

func newLoaderPlugin(root, outdir, store string, minify bool) *loaderPlugin {
	return &loaderPlugin{root: root, outdir: outdir, store: store, minify: minify}
}

func (p *loaderPlugin) emitted() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	return append([]string(nil), p.workers...)
}

// nodePaths is where package subpaths are looked up: the project's store first,
// then node_modules directories from the importing file up to the root.
func (p *loaderPlugin) nodePaths(from string) []string {
	dirs := []string{filepath.Join(p.store, ".aetox-rt", "store", "node_modules")}
	for d := from; d != "" && strings.HasPrefix(d, p.root); d = filepath.Dir(d) {
		dirs = append(dirs, filepath.Join(d, "node_modules"))
		if d == p.root {
			break
		}
	}
	return dirs
}

// firstFile returns the path itself, or the same path with a script extension:
// monaco's workers are imported as 'editor/editor.worker' and live in
// editor.worker.js.
func firstFile(base string) (string, bool) {
	if st, err := os.Stat(base); err == nil && !st.IsDir() {
		return base, true
	}
	for _, ext := range []string{".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx"} {
		if st, err := os.Stat(base + ext); err == nil && !st.IsDir() {
			return base + ext, true
		}
	}
	return base, false
}

// resolveAsset turns the specifier in front of ?raw/?url/?worker into a file.
func (p *loaderPlugin) resolveAsset(spec, from string) (string, error) {
	if filepath.IsAbs(spec) {
		return spec, nil
	}
	if strings.HasPrefix(spec, ".") {
		f, _ := firstFile(filepath.Join(from, filepath.FromSlash(spec)))
		return f, nil
	}
	pkg, rest := spec, ""
	segs := strings.SplitN(spec, "/", 3)
	if strings.HasPrefix(spec, "@") && len(segs) >= 2 {
		pkg = segs[0] + "/" + segs[1]
		if len(segs) == 3 {
			rest = segs[2]
		}
	} else if len(segs) >= 2 {
		pkg, rest = segs[0], segs[1]
		if len(segs) == 3 {
			rest = segs[1] + "/" + segs[2]
		}
	}
	for _, dir := range p.nodePaths(from) {
		cand := filepath.Join(dir, filepath.FromSlash(pkg))
		if st, err := os.Stat(cand); err == nil && st.IsDir() {
			f, _ := packageEntry(cand, rest, p.dev)
			return f, nil
		}
	}
	return "", fmt.Errorf("cannot find package %q for %q", pkg, spec)
}

// matchExports finds the best key for sub in a package's exports map: an exact
// key first, then the most specific pattern with the longest literal prefix.
func matchExports(raw json.RawMessage, sub string, dev bool) (string, bool) {
	var m map[string]json.RawMessage
	if json.Unmarshal(raw, &m) != nil {
		return "", false
	}
	bestLen := -1
	best := ""
	found := false
	for key, val := range m {
		if !strings.HasPrefix(key, ".") {
			continue
		}
		if key == sub {
			if t, ok := exportTarget(val, dev); ok {
				return t, true
			}
		}
		i := strings.Index(key, "*")
		if i < 0 {
			continue
		}
		pre, suf := key[:i], key[i+1:]
		if !strings.HasPrefix(sub, pre) || !strings.HasSuffix(sub, suf) || len(sub) < len(pre)+len(suf) {
			continue
		}
		mid := sub[len(pre) : len(sub)-len(suf)]
		if t, ok := exportTarget(val, dev); ok && len(pre) > bestLen {
			bestLen = len(pre)
			best = strings.ReplaceAll(t, "*", mid)
			found = true
		}
	}
	return best, found
}

// The conditions a bundle follows, in the order it prefers them. A dev or test
// build also takes "development", ahead of the generic ones and behind the two
// that pick a package's client build.
var (
	prodConditions = []string{"browser", "svelte", "import", "module", "default", "require"}
	devConditions  = []string{"browser", "svelte", "development", "import", "module", "default", "require"}
)

// esbuildConditions is the same choice for the packages esbuild resolves on its
// own. Set, it replaces esbuild's default custom set, which is "module" alone;
// "browser", "import" and "default" are added by esbuild for this platform
// either way. nil keeps esbuild's default.
func esbuildConditions(dev bool) []string {
	if !dev {
		return nil
	}
	return []string{"development", "module"}
}

// exportTarget reads the target of one exports entry, following the first
// condition that matters to a browser bundle. dev adds "development".
func exportTarget(raw json.RawMessage, dev bool) (string, bool) {
	var s string
	if json.Unmarshal(raw, &s) == nil {
		return s, true
	}
	var m map[string]json.RawMessage
	if json.Unmarshal(raw, &m) == nil {
		// Ordered for a browser bundle: "browser" is what the page runs, and
		// "svelte" is the condition svelte's own packages use to pick the
		// client build. Picking "import" first hands back the server build,
		// which mounts nothing.
		conds := prodConditions
		if dev {
			conds = devConditions
		}
		for _, cond := range conds {
			if v, ok := m[cond]; ok {
				return exportTarget(v, dev)
			}
		}
	}
	return "", false
}

func (p *loaderPlugin) plugin() api.Plugin {
	return api.Plugin{
		Name: "loader-queries",
		Setup: func(build api.PluginBuild) {
			build.OnResolve(api.OnResolveOptions{Filter: `\?raw$`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				base := strings.TrimSuffix(args.Path, "?raw")
				file, err := p.resolveAsset(base, args.ResolveDir)
				if err != nil {
					return api.OnResolveResult{}, err
				}
				return api.OnResolveResult{Path: file, Namespace: "raw"}, nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: "raw"}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				raw, err := os.ReadFile(args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				text := string(raw)
				return api.OnLoadResult{Contents: &text, Loader: api.LoaderText, WatchFiles: []string{args.Path}}, nil
			})

			build.OnResolve(api.OnResolveOptions{Filter: `\?url$`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				base := strings.TrimSuffix(args.Path, "?url")
				file, err := p.resolveAsset(base, args.ResolveDir)
				if err != nil {
					return api.OnResolveResult{}, err
				}
				return api.OnResolveResult{Path: file, Namespace: "url"}, nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: "url"}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				raw, err := os.ReadFile(args.Path)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				text := string(raw)
				return api.OnLoadResult{Contents: &text, Loader: api.LoaderFile, WatchFiles: []string{args.Path}}, nil
			})

			build.OnResolve(api.OnResolveOptions{Filter: `\?worker$`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				return api.OnResolveResult{Path: strings.TrimSuffix(args.Path, "?worker"), Namespace: "worker", PluginData: args.ResolveDir}, nil
			})
			build.OnLoad(api.OnLoadOptions{Filter: `.*`, Namespace: "worker"}, func(args api.OnLoadArgs) (api.OnLoadResult, error) {
				from, _ := args.PluginData.(string)
				file, err := p.resolveAsset(args.Path, from)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				rel, err := p.buildWorker(file)
				if err != nil {
					return api.OnLoadResult{}, err
				}
				// Same shape as vite's ?worker module: a constructor that starts
				// the bundled file as a module worker.
				js := "export default class AetoxWorker extends Worker {\n" +
					"  constructor(options) {\n" +
					"    super(new URL(" + strconv.Quote("/"+filepath.ToSlash(rel)) + ", import.meta.url), Object.assign({ type: \"module\" }, options))\n" +
					"  }\n" +
					"}\n"
				return api.OnLoadResult{Contents: &js, Loader: api.LoaderJS}, nil
			})
		},
	}
}

// buildWorker bundles one worker entry into the out dir and returns its path
// relative to it. A worker is a program of its own: it is bundled apart from the
// page, with no code splitting of the page's graph.
func (p *loaderPlugin) buildWorker(file string) (string, error) {
	res := api.Build(api.BuildOptions{
		AbsWorkingDir:     p.root,
		EntryPoints:       []string{file},
		Outdir:            p.outdir,
		Bundle:            true,
		Format:            api.FormatESModule,
		Platform:          api.PlatformBrowser,
		Target:            api.ES2022,
		MinifyWhitespace:  p.minify,
		MinifyIdentifiers: p.minify,
		MinifySyntax:      p.minify,
		EntryNames:        "assets/[name]-[hash]",
		AssetNames:        "assets/[name]-[hash]",
		PublicPath:        "/",
		Loader:            assetLoaders,
		NodePaths:         []string{filepath.Join(p.store, ".aetox-rt", "store", "node_modules")},
		Metafile:          true,
		Write:             true,
		LogLevel:          api.LogLevelSilent,
	})
	if len(res.Errors) > 0 {
		return "", fmt.Errorf("worker %s: %s", file, formatMessages(res.Errors))
	}
	var meta struct {
		Outputs map[string]struct {
			EntryPoint string `json:"entryPoint"`
		} `json:"outputs"`
	}
	if err := json.Unmarshal([]byte(res.Metafile), &meta); err != nil {
		return "", err
	}
	for outPath, output := range meta.Outputs {
		if output.EntryPoint == "" {
			continue // an asset the worker imported; it is in the out dir already
		}
		abs := outPath
		if !filepath.IsAbs(abs) {
			abs = filepath.Join(p.root, filepath.FromSlash(outPath))
		}
		rel := relSlash(p.outdir, abs)
		p.mu.Lock()
		p.workers = append(p.workers, rel)
		p.mu.Unlock()
		return rel, nil
	}
	return "", fmt.Errorf("worker %s produced no bundle", file)
}
