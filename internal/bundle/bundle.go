// Package bundle builds a web app into a dist tree: HTML entry points, a module
// graph, hashed assets and (later) the svelte compiler. Everything here is Go;
// the only JavaScript this build runs is the svelte compiler, and it runs in the
// aetox-rtd host, never in a Node process.
package bundle

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/evanw/esbuild/pkg/api"
)

// Options is one build.
type Options struct {
	Root   string    // the project root: the directory holding the entry HTML files
	OutDir string    // output directory; relative to Root unless absolute
	Minify bool      // minify the output
	Log    io.Writer // human progress; nil writes to os.Stderr
	// Rtd is the aetox-rtd binary the svelte compiler runs in. Empty means the
	// build can still run for a project with no .svelte file.
	Rtd string
	// Store is the project whose package store holds svelte. Empty means Root:
	// a project carries its own store.
	Store string
	// Cache is the compiled-component cache one run shares across its builds.
	// Nil means this build makes its own and throws it away.
	Cache *SvelteCache
}

// Result is what the build wrote.
type Result struct {
	Files []string // paths relative to OutDir, slash-separated, sorted
	MS    int64
}

// bundleDefines is the build-time environment a page and a test bundle share:
// vite's import.meta.env as a production build reads it. Without it the object
// is undefined in the bundle and the first `.DEV` read throws.
var bundleDefines = map[string]string{
	"process.env.NODE_ENV": `"production"`,
	"import.meta.env":      `{"MODE":"production","DEV":false,"PROD":true,"BASE_URL":"/","SSR":false}`,
}

// testDefines is import.meta.env as vitest hands it to a test: vite in mode
// 'test', which is not a production build, so DEV is true; NODE_ENV is 'test'
// (vitest sets it when the environment has none). An app that keeps a cache
// "for this session" and turns it off under `MODE === 'test'` — the Aetox
// frontend's TeamSettings, Settings roster and HandsTree do — kept it on here,
// and a test opened on the previous test's board.
var testDefines = map[string]string{
	"process.env.NODE_ENV": `"test"`,
	"import.meta.env":      `{"MODE":"test","DEV":true,"PROD":false,"BASE_URL":"/","SSR":false}`,
}

// definesFor is the environment a build reads: a test build (a cache from
// NewTestSvelteCache) gets vitest's, every other build a production one.
func definesFor(c *SvelteCache) map[string]string {
	if c.Dev() {
		return testDefines
	}
	return bundleDefines
}

// assetLoaders is every extension the build copies as a file and hands back as a
// URL. A CSS url() or an import of one of these becomes an emitted asset.
var assetLoaders = map[string]api.Loader{
	".png": api.LoaderFile, ".jpg": api.LoaderFile, ".jpeg": api.LoaderFile,
	".gif": api.LoaderFile, ".svg": api.LoaderFile, ".ico": api.LoaderFile,
	".webp": api.LoaderFile, ".avif": api.LoaderFile,
	".woff": api.LoaderFile, ".woff2": api.LoaderFile, ".ttf": api.LoaderFile,
	".otf": api.LoaderFile, ".wasm": api.LoaderFile,
}

// Build compiles the project under opt.Root into opt.OutDir and returns what it
// wrote. Entry points are every *.html file at the root of the project; each
// <script type="module" src> and <link rel="stylesheet" href> in them is an
// esbuild entry, and the HTML is rewritten to the emitted file names.
func Build(opt Options) (Result, error) {
	t0 := time.Now()
	logw := opt.Log
	if logw == nil {
		logw = os.Stderr
	}
	root, err := filepath.Abs(opt.Root)
	if err != nil {
		return Result{}, err
	}
	outdir := opt.OutDir
	if !filepath.IsAbs(outdir) {
		outdir = filepath.Join(root, outdir)
	}

	pages, entryPoints, err := readPages(root)
	if err != nil {
		return Result{}, err
	}
	if len(pages) == 0 {
		return Result{}, fmt.Errorf("no .html entry at the root of %s", root)
	}

	if err := os.MkdirAll(outdir, 0o755); err != nil {
		return Result{}, err
	}

	store := opt.Store
	if store == "" {
		store = root
	}
	cache := opt.Cache
	if cache == nil {
		cache = NewSvelteCache(root, store, opt.Rtd)
	}
	if err := cache.compileAll(); err != nil {
		return Result{}, err
	}
	loaders := newLoaderPlugin(root, outdir, store, opt.Minify)
	loaders.dev = cache.Dev()

	res := api.Build(api.BuildOptions{
		AbsWorkingDir:     root,
		EntryPoints:       entryPoints,
		Outdir:            outdir,
		Bundle:            true,
		Splitting:         true,
		Format:            api.FormatESModule,
		Platform:          api.PlatformBrowser,
		Target:            api.ES2022,
		MinifyWhitespace:  opt.Minify,
		MinifyIdentifiers: opt.Minify,
		MinifySyntax:      opt.Minify,
		EntryNames:        "assets/[name]-[hash]",
		ChunkNames:        "assets/[name]-[hash]",
		AssetNames:        "assets/[name]-[hash]",
		PublicPath:        "/",
		Loader:            assetLoaders,
		Plugins: []api.Plugin{
			loaders.barePlugin(),
			globPlugin{}.plugin(),
			loaders.plugin(),
			katexPlugin(),
			sveltePlugin(cache),
		},
		// The store is a node_modules tree; letting esbuild resolve from it is
		// what makes `svelte/internal/client` in compiled output findable
		// without a node_modules of our own.
		NodePaths: []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		Define:    bundleDefines,
		// A package reached through a pnpm junction on Windows: resolving the
		// link's target makes esbuild open the package directory as a file.
		// Keeping the link is also what the page needs, since both paths are
		// one directory on a case-insensitive volume.
		PreserveSymlinks: true,
		Metafile:         true,
		Write:            true,
		LogLevel:         api.LogLevelSilent,
	})
	if len(res.Errors) > 0 {
		return Result{}, fmt.Errorf("%s", formatMessages(res.Errors))
	}
	for _, w := range res.Warnings {
		fmt.Fprintln(logw, "warning:", formatMessage(w))
	}

	// One entry point maps to exactly one output; the HTML rewrite needs that
	// name, not the content hash esbuild already folded into it. The Go API
	// hands the metafile back as JSON text, so it is decoded here.
	var meta struct {
		Outputs map[string]struct {
			EntryPoint string `json:"entryPoint"`
			CSSBundle  string `json:"cssBundle"`
		} `json:"outputs"`
	}
	if err := json.Unmarshal([]byte(res.Metafile), &meta); err != nil {
		return Result{}, fmt.Errorf("metafile: %w", err)
	}
	emitted := map[string]string{}
	cssFor := map[string]string{}
	files := map[string]bool{}
	for outPath, output := range meta.Outputs {
		// Metafile keys are relative to the working dir (the project root),
		// not to the out dir; the URL in the page is relative to the out dir.
		abs := outPath
		if !filepath.IsAbs(abs) {
			abs = filepath.Join(root, filepath.FromSlash(outPath))
		}
		rel := relSlash(outdir, abs)
		files[rel] = true
		if output.EntryPoint != "" {
			// esbuild spells an entry point either with or without a leading
			// ./, depending on how it was given; the page names it a third way.
			key := strings.TrimPrefix(filepath.ToSlash(output.EntryPoint), "./")
			emitted[key] = rel
			// The CSS esbuild split out of that entry's modules: the page needs
			// a link to this file, or it draws unstyled.
			if output.CSSBundle != "" {
				cssPath := output.CSSBundle
				if !filepath.IsAbs(cssPath) {
					cssPath = filepath.Join(root, filepath.FromSlash(cssPath))
				}
				cssFor[key] = relSlash(outdir, cssPath)
			}
		}
	}

	for _, w := range loaders.emitted() {
		files[w] = true
	}
	pub, err := copyPublic(root, outdir)
	if err != nil {
		return Result{}, err
	}
	for _, f := range pub {
		files[f] = true
	}

	for _, p := range pages {
		html, err := p.rewrite(emitted, cssFor)
		if err != nil {
			return Result{}, err
		}
		dst := filepath.Join(outdir, p.name)
		if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
			return Result{}, err
		}
		if err := os.WriteFile(dst, html, 0o644); err != nil {
			return Result{}, err
		}
		files[p.name] = true
	}

	out := Result{MS: time.Since(t0).Milliseconds()}
	for f := range files {
		out.Files = append(out.Files, f)
	}
	sort.Strings(out.Files)
	return out, nil
}

// readPages finds every *.html at the root of the project and the module entry
// points they name.
func readPages(root string) ([]*page, []string, error) {
	entries, err := os.ReadDir(root)
	if err != nil {
		return nil, nil, err
	}
	var pages []*page
	var points []string
	seen := map[string]bool{}
	for _, e := range entries {
		if e.IsDir() || !strings.EqualFold(filepath.Ext(e.Name()), ".html") {
			continue
		}
		src, err := os.ReadFile(filepath.Join(root, e.Name()))
		if err != nil {
			return nil, nil, err
		}
		p, err := parsePage(e.Name(), src)
		if err != nil {
			return nil, nil, err
		}
		for _, r := range p.refs {
			file := strings.TrimPrefix(r.url, "/")
			if file == "" || seen[file] {
				continue
			}
			// An entry URL is a path inside the project. One that climbs out
			// would make the build read files the project does not own.
			if !staysUnder(root, file) {
				return nil, nil, fmt.Errorf("%s: entry %q leaves the project root", e.Name(), r.url)
			}
			seen[file] = true
			points = append(points, file)
		}
		pages = append(pages, p)
	}
	return pages, points, nil
}

// staysUnder reports whether rel, resolved from root, is still inside root.
func staysUnder(root, rel string) bool {
	if filepath.IsAbs(rel) {
		return false
	}
	full := filepath.Clean(filepath.Join(root, filepath.FromSlash(rel)))
	return full == root || strings.HasPrefix(full, root+string(filepath.Separator))
}

// copyPublic copies public/ into the out dir as-is: everything there is served
// at the site root by name, and the app expects these files to exist there
// (notices, the mobile bundle, the favicon).
func copyPublic(root, outdir string) ([]string, error) {
	src := filepath.Join(root, "public")
	st, err := os.Stat(src)
	if err != nil || !st.IsDir() {
		return nil, nil
	}
	var files []string
	err = filepath.WalkDir(src, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			return nil
		}
		rel, err := filepath.Rel(src, p)
		if err != nil {
			return err
		}
		dst := filepath.Join(outdir, rel)
		if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
			return err
		}
		raw, err := os.ReadFile(p)
		if err != nil {
			return err
		}
		if err := os.WriteFile(dst, raw, 0o644); err != nil {
			return err
		}
		files = append(files, filepath.ToSlash(rel))
		return nil
	})
	return files, err
}

func relSlash(base, p string) string {
	rel, err := filepath.Rel(base, p)
	if err != nil {
		return filepath.ToSlash(p)
	}
	return filepath.ToSlash(rel)
}

func formatMessages(msgs []api.Message) string {
	var b strings.Builder
	for _, m := range msgs {
		if b.Len() > 0 {
			b.WriteString("\n")
		}
		b.WriteString(formatMessage(m))
	}
	return b.String()
}

func formatMessage(m api.Message) string {
	loc := m.Location
	if loc == nil {
		return m.Text
	}
	file := loc.File
	if loc.Namespace != "" {
		file = loc.Namespace + ":" + file
	}
	if loc.Line > 0 {
		return fmt.Sprintf("%s:%d:%d: %s", file, loc.Line, loc.Column, m.Text)
	}
	return fmt.Sprintf("%s: %s", file, m.Text)
}
