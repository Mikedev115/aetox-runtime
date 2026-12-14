package bundle

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// A bare import is resolved here, not by esbuild's own node_modules walk. Two
// reasons: the walk opens a pnpm junction's directory as a file on Windows
// ("Incorrect function"), and the answer has to be the same one the runtime's
// loader gives, which reads package.json exports itself. Everything this cannot
// place is handed back to esbuild unchanged.

// splitSpec separates "name" from "name/sub/path", scoped names included.
func splitSpec(spec string) (pkg, rest string) {
	want := 1
	if strings.HasPrefix(spec, "@") {
		want = 2
	}
	seen := 0
	for i, c := range spec {
		if c == '/' {
			seen++
			if seen == want {
				return spec[:i], spec[i+1:]
			}
		}
	}
	return spec, ""
}

// packageEntry resolves a package root or one of its subpaths to a file.
func packageEntry(dir, rest string, dev bool) (string, bool) {
	if raw, err := os.ReadFile(filepath.Join(dir, "package.json")); err == nil {
		var pkg struct {
			Exports json.RawMessage `json:"exports"`
			Main    string          `json:"main"`
			Module  string          `json:"module"`
		}
		if json.Unmarshal(raw, &pkg) == nil {
			key := "./" + rest
			if rest == "" {
				key = "."
			}
			if len(pkg.Exports) > 0 {
				if t, ok := matchExports(pkg.Exports, key, dev); ok {
					f := filepath.Join(dir, filepath.FromSlash(strings.TrimPrefix(t, "./")))
					if x, ok := firstFile(f); ok {
						return x, true
					}
				}
			}
			if rest == "" {
				for _, m := range []string{pkg.Module, pkg.Main} {
					if m == "" {
						continue
					}
					f := filepath.Join(dir, filepath.FromSlash(strings.TrimPrefix(m, "./")))
					if x, ok := firstFile(f); ok {
						return x, true
					}
					if x, ok := indexFile(f); ok {
						return x, true
					}
				}
			}
		}
	}
	f, ok := firstFile(filepath.Join(dir, filepath.FromSlash(rest)))
	if ok {
		return f, true
	}
	return indexFile(f)
}

// indexFile is the directory entry Node falls back to.
func indexFile(dir string) (string, bool) {
	for _, name := range []string{"index.js", "index.mjs", "index.cjs", "index.ts"} {
		p := filepath.Join(dir, name)
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			return p, true
		}
	}
	return "", false
}

func (p *loaderPlugin) barePlugin() api.Plugin {
	return api.Plugin{
		Name: "bare-specifiers",
		Setup: func(build api.PluginBuild) {
			build.OnResolve(api.OnResolveOptions{Filter: `^[^./]`}, func(args api.OnResolveArgs) (api.OnResolveResult, error) {
				// Imports inside a compiled component arrive in the "svelte"
				// namespace; those are the ones esbuild's own walk fails on.
				if args.Kind == api.ResolveEntryPoint {
					return api.OnResolveResult{}, nil
				}
				// A module the host answers itself is not on disk to be found:
				// resolving 'vitest' here would put the real package — and its
				// Node process — inside the bundle that exists to replace it.
				if isRuntimeModule(args.Path) {
					return api.OnResolveResult{}, nil
				}
				pkg, rest := splitSpec(args.Path)
				for _, dir := range p.nodePaths(args.ResolveDir) {
					cand := filepath.Join(dir, filepath.FromSlash(pkg))
					if st, err := os.Stat(cand); err == nil && st.IsDir() {
						if f, ok := packageEntry(cand, rest, p.dev); ok {
							return api.OnResolveResult{Path: f}, nil
						}
						break
					}
				}
				return api.OnResolveResult{}, nil
			})
		},
	}
}
