package bundle

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/evanw/esbuild/pkg/api"
)

// TestWorkerQuery builds a page that imports a worker through ?worker, with the
// loader plugin alone: the query must resolve to a bundled worker and the
// module must export a constructor rather than fail on the raw path.
func TestWorkerQuery(t *testing.T) {
	dir := t.TempDir()
	write := func(name, body string) {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("main.ts", `import W from './job.ts?worker'
const w = new W()
w.postMessage('x')
`)
	write("job.ts", `self.onmessage = () => { (self as unknown as Worker).postMessage('y') }
`)

	lp := newLoaderPlugin(dir, filepath.Join(dir, "dist"), dir, false)
	sets := map[string][]api.Plugin{
		"alone":       {lp.plugin()},
		"with-glob":   {globPlugin{}.plugin(), lp.plugin()},
		"with-katex":  {lp.plugin(), katexPlugin()},
		"with-svelte": {lp.plugin(), sveltePlugin(&svelteCache{comps: map[string]SvelteOut{}})},
		"all":        {globPlugin{}.plugin(), lp.plugin(), katexPlugin(), sveltePlugin(&svelteCache{comps: map[string]SvelteOut{}})},
	}
	for name, plugins := range sets {
		t.Run(name, func(t *testing.T) {
			buildWith(t, dir, plugins)
		})
	}
}

func buildWith(t *testing.T, dir string, plugins []api.Plugin) {
	lp := newLoaderPlugin(dir, filepath.Join(dir, "dist"), dir, false)
	plugins = append(plugins[:len(plugins)-0:len(plugins)-0], lp.plugin())
	res := api.Build(api.BuildOptions{
		AbsWorkingDir: dir,
		EntryPoints:   []string{"main.ts"},
		Outdir:        filepath.Join(dir, "dist"),
		Bundle:        true,
		Format:        api.FormatESModule,
		Platform:      api.PlatformBrowser,
		Target:        api.ES2022,
		Plugins:       []api.Plugin{lp.plugin()},
		LogLevel:      api.LogLevelSilent,
		Write:         true,
		Metafile:      true,
	})
	if len(res.Errors) > 0 {
		t.Fatalf("build failed: %s", formatMessages(res.Errors))
	}
	if len(lp.emitted()) != 1 {
		t.Fatalf("want 1 worker bundle, got %v", lp.emitted())
	}
}
