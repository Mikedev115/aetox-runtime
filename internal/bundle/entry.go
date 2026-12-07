package bundle

import (
	"fmt"
	"os"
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
	cache := opt.Cache
	if cache == nil {
		cache = NewSvelteCache(root, store, opt.Rtd)
	}
	loaders := newLoaderPlugin(root, filepath.Dir(outFile), store, opt.Minify)

	cfg, err := ReadConfig(root)
	if err != nil {
		return "", err
	}
	entrySrc, err := os.ReadFile(entry)
	if err != nil {
		return "", err
	}
	mocks := ScanMocks(entrySrc)
	plugins := []api.Plugin{mockPlugin(mocks), resolvePlugin(root, cfg.Test.Resolve), loaders.barePlugin(), globPlugin{}.plugin(), loaders.plugin(), katexPlugin(), sveltePlugin(cache)}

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
		Plugins:          plugins,
		NodePaths:        []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		External:         []string{"vitest", "node:*"},
		Define:           bundleDefines,
		Write:            true,
		LogLevel:         api.LogLevelSilent,
		PreserveSymlinks: true,
		// AETOX_METAFILE writes what imported what beside the bundle: a module
		// that should have been a double and is not has exactly one importer to
		// name, and nothing else lists it.
		Metafile: os.Getenv("AETOX_METAFILE") != "",
		// A double is partial on purpose. Under vitest each module is resolved on
		// its own, so a name the double does not carry is simply undefined there;
		// the harness's components import dozens of bindings their mock never
		// defines. A bundle has to know the exports up front, so that message is
		// lowered to a warning instead of failing the build — the import is then
		// undefined, which is exactly what vitest gives the test.
		LogOverride: map[string]api.LogLevel{"import-is-undefined": api.LogLevelSilent},
	})
	if len(res.Errors) > 0 {
		return "", fmt.Errorf("%s", formatMessages(res.Errors))
	}
	if res.Metafile != "" && os.Getenv("AETOX_METAFILE") != "" {
		if err := os.WriteFile(outFile+".meta.json", []byte(res.Metafile), 0o644); err != nil {
			return "", err
		}
	}
	return outFile, nil
}

// isRuntimeModule reports a specifier the host answers itself.
func isRuntimeModule(spec string) bool {
	return spec == "vitest" || strings.HasPrefix(spec, "node:")
}
