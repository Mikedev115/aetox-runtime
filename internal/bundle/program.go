package bundle

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/evanw/esbuild/pkg/api"
)

// programLoaders are the asset kinds a single-file program carries inside
// itself. A compiled program is one executable with no directory beside it, so
// an imported .png or .woff becomes a data: URL in the bundle rather than a
// file emitted next to the binary that nobody would ship.
var programLoaders = map[string]api.Loader{
	".png": api.LoaderDataURL, ".jpg": api.LoaderDataURL, ".jpeg": api.LoaderDataURL,
	".gif": api.LoaderDataURL, ".svg": api.LoaderDataURL, ".ico": api.LoaderDataURL,
	".webp": api.LoaderDataURL, ".avif": api.LoaderDataURL,
	".woff": api.LoaderDataURL, ".woff2": api.LoaderDataURL, ".ttf": api.LoaderDataURL,
	".otf": api.LoaderDataURL, ".wasm": api.LoaderDataURL,
}

// BuildProgram bundles one entry and everything it imports into a single ES
// module, for `aetox-rt compile` to carry inside an executable. It is
// BuildEntry's sibling with the two differences a program needs: the module
// resolution follows Node's conditions (a package's "node" export wins, as it
// would under `aetox-rt run`), and an imported asset is inlined instead of
// emitted, because there is no directory beside the binary to emit it into.
//
// 'node:*', the bare builtins and 'vitest' stay imports: the host answers them
// itself, exactly as it does for a file that was not bundled.
func BuildProgram(opt Options, entry, outFile string) (string, error) {
	root, err := filepath.Abs(opt.Root)
	if err != nil {
		return "", err
	}
	store := opt.Store
	if store == "" {
		store = root
	}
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
	plugins := []api.Plugin{
		mockPlugin(mocks),
		resolvePlugin(root, cfg.Test.Resolve),
		loaders.barePlugin(),
		globPlugin{}.plugin(),
		katexPlugin(),
		sveltePlugin(cache),
	}

	res := api.Build(api.BuildOptions{
		AbsWorkingDir:    root,
		EntryPoints:      []string{entry},
		Outfile:          outFile,
		Bundle:           true,
		Format:           api.FormatESModule,
		Platform:         api.PlatformNode,
		Target:           api.ES2022,
		EntryNames:       "[name]",
		AssetNames:       "assets/[name]-[hash]",
		Loader:           programLoaders,
		Plugins:          plugins,
		NodePaths:        []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		External:         []string{"vitest", "test", "test/reporters", "node:*"},
		Define:           bundleDefines,
		Write:            true,
		LogLevel:         api.LogLevelSilent,
		PreserveSymlinks: true,
		LogOverride:      map[string]api.LogLevel{"import-is-undefined": api.LogLevelSilent},
	})
	if len(res.Errors) > 0 {
		return "", fmt.Errorf("%s", formatMessages(res.Errors))
	}
	return outFile, nil
}
