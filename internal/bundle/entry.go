package bundle

import (
	"fmt"
	"path/filepath"
	"strings"

	"github.com/evanw/esbuild/pkg/api"
)

// BuildEntry bundles one module and everything it imports into a single file,
// for a caller that has to run it rather than serve it — a test file. The
// runtime's own modules stay imports: 'vitest' and 'node:*' are answered by the
// host, not by anything on disk, so esbuild must not try to resolve them.
func BuildEntry(opt Options, entry, outFile string) (string, error) {
	root, err := filepath.Abs(opt.Root)
	if err != nil {
		return "", err
	}
	store := opt.Store
	if store == "" {
		store = root
	}
	// No pre-pass here: an entry build compiles the components it actually
	// imports, on demand.
	cache := &svelteCache{root: root, store: store, rtd: opt.Rtd, comps: map[string]SvelteOut{}}
	loaders := newLoaderPlugin(root, filepath.Dir(outFile), store, opt.Minify)

	res := api.Build(api.BuildOptions{
		AbsWorkingDir:    root,
		EntryPoints:      []string{entry},
		Outfile:          outFile,
		Bundle:           true,
		Format:           api.FormatESModule,
		Platform:         api.PlatformBrowser,
		Target:           api.ES2022,
		EntryNames:       "[name]",
		AssetNames:       "assets/[name]-[hash]",
		PublicPath:       "/",
		Loader:           assetLoaders,
		Plugins:          []api.Plugin{loaders.barePlugin(), globPlugin{}.plugin(), loaders.plugin(), katexPlugin(), sveltePlugin(cache)},
		NodePaths:        []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		External:         []string{"vitest", "node:*"},
		Define:           bundleDefines,
		Write:            true,
		LogLevel:         api.LogLevelSilent,
		PreserveSymlinks: true,
	})
	if len(res.Errors) > 0 {
		return "", fmt.Errorf("%s", formatMessages(res.Errors))
	}
	return outFile, nil
}

// isRuntimeModule reports a specifier the host answers itself.
func isRuntimeModule(spec string) bool {
	return spec == "vitest" || strings.HasPrefix(spec, "node:")
}
