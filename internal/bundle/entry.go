package bundle

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"github.com/evanw/esbuild/pkg/api"
)

// BuildEntry bundles one module and everything it imports into a single file,
// for a caller that has to run it rather than serve it — a test file. The
// runtime's own modules stay imports: 'vitest' and 'node:*' are answered by the
// host, not by anything on disk, so esbuild must not try to resolve them.
//
// The file it returns is beside outFile and belongs to this build alone; see
// scratchOut for why outFile itself is not written.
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
	loaders.dev = cache.Dev()

	cfg, err := ReadConfig(root)
	if err != nil {
		return "", err
	}
	entrySrc, err := os.ReadFile(entry)
	if err != nil {
		return "", err
	}
	// The entry's own mocks first, then the ones the file it wraps declares:
	// a project with setup files builds a wrapper, and the vi.mock calls are in
	// the test file it imports (mocks.go entryMocks).
	mocks := ScanMocks(entrySrc)
	for i := range mocks {
		mocks[i].Dir = filepath.Dir(entry)
	}
	mocks = append(mocks, entryMocks(entrySrc)...)
	// A test entry is the one build that gets __dirname and __filename: a test
	// file is written for vitest, which runs it as an ES module on a runtime
	// that supplies both. glob.go's esmDirname field says why it is not the
	// default for every build.
	bo := api.BuildOptions{
		AbsWorkingDir: root,
		Bundle:        true,
		Format:        api.FormatESModule,
		Platform:      api.PlatformBrowser,
		Target:        api.ES2022,
		EntryNames:    "[name]",
		AssetNames:    "assets/[name]-[hash]",
		PublicPath:    "/",
		Loader:        assetLoaders,
		Plugins: []api.Plugin{
			resolvePlugin(root, cfg.Test.Resolve),
			loaders.barePlugin(),
			globPlugin{esmDirname: true}.plugin(),
			loaders.plugin(),
			katexPlugin(),
			sveltePlugin(cache),
		},
		NodePaths: []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		External:  []string{"vitest", "node:*"},
		Define:    definesFor(cache),
		// Write is false on purpose: the bundle's module helper is armed in
		// memory and the file is written once below (reset.go, writeOutputs).
		Write:            false,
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
	}
	// A factory-less vi.mock declares the real module's exports, so it is asked
	// for them before the build that answers the mock (mocks.go ProbeAutomocks).
	// The probe shares this build's options, so it resolves a specifier exactly
	// as the test file would.
	// The test file's own vi.hoisted calls take their value by index, and the
	// module standing in for its factory declares the same names from that
	// index (mocks.go): the factory runs before the test file's body, so a
	// value made there would not exist yet and is not in its scope at all.
	live := liveTargets(entryTestFiles(entry, entrySrc))
	cache.setLive(live)
	bo.Plugins = append([]api.Plugin{livePlugin(live), testSourcePlugin(entryTestFiles(entry, entrySrc), root, cache.Dev()), mockPlugin(mocks, ProbeMocks(mocks, bo))}, bo.Plugins...)
	bo.EntryPoints = []string{entry}
	bo.Conditions = esbuildConditions(cache.Dev())
	bo.Outfile = scratchOut(outFile)
	out := bo.Outfile
	res := api.Build(bo)
	if len(res.Errors) > 0 {
		return "", fmt.Errorf("%s", formatMessages(res.Errors))
	}
	// A file a test can re-import has to be re-evaluable: the bundle's module
	// helper is armed here, at the one place the bytes are final (reset.go).
	if err := writeOutputs(res.OutputFiles); err != nil {
		return "", err
	}
	// The second instances a test that resets its modules imports, built with
	// this build's options and mocks (epoch.go).
	if err := buildEpochs(root, entryTestFiles(entry, entrySrc), cache.Dev(), bo, func(string, []byte) []api.Plugin { return bo.Plugins }); err != nil {
		return "", err
	}
	if res.Metafile != "" && os.Getenv("AETOX_METAFILE") != "" {
		if err := os.WriteFile(out+".meta.json", []byte(res.Metafile), 0o644); err != nil {
			return "", err
		}
	}
	return out, nil
}

// buildSeq orders this process's entry builds, so two of them never share a
// path. A run gives every worker its own Suite (internal/tests) and its own
// page (internal/browser), and both ask this package for a bundle under a name
// that is about the project rather than about the worker.
var buildSeq atomic.Uint64

// scratchTTL is how long a file this package wrote for one build stays on disk.
// The caller reads it the moment the build returns and runs it straight away,
// so what the window has to survive is a slow reader, not a whole run.
const scratchTTL = time.Minute

// scratchOut claims a path beside outFile that only this build writes, and
// sweeps this package's older files there.
//
// outFile is the caller's idea of where the bundle goes, and every caller
// reuses it: a suite builds each file into <root>/.aetox-rt/tmp/tests/bundle.mjs
// while --workers runs several of those suites in one process, and a page builds
// into <root>/.aetox-rt/tmp/browser/test-<n>.mjs where n restarts at 1 in every
// page. Two builds holding one path is a race with no error message of its own:
// one esbuild pass truncates and writes 8 MB while the other reads it back, so a
// test runs whatever the file held at that moment — nothing at all, half of one
// bundle and half of another, or another test file's bundle complete. V8 calls
// the middle one "Unexpected token '}'", "Illegal return statement" or
// "Invalid or unexpected token" and points at a file that is valid on its own.
func scratchOut(outFile string) string {
	ext := filepath.Ext(outFile)
	base := strings.TrimSuffix(outFile, ext)
	seq := buildSeq.Add(1)
	out := fmt.Sprintf("%s.aetox-%d-%d%s", base, os.Getpid(), seq, ext)
	if seq%32 == 0 {
		sweepScratch(filepath.Dir(outFile), filepath.Base(base)+".aetox-", ext, scratchTTL)
	}
	return out
}

// sweepScratch removes this package's own leftover files in dir: names that
// start with prefix and end with ext, last written more than ttl ago. A file a
// live build has just written is always younger than ttl, in this process and
// in any other.
func sweepScratch(dir, prefix, ext string, ttl time.Duration) {
	ents, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	cutoff := time.Now().Add(-ttl)
	for _, e := range ents {
		name := e.Name()
		if e.IsDir() || !strings.HasPrefix(name, prefix) || filepath.Ext(name) != ext {
			continue
		}
		info, ierr := e.Info()
		if ierr != nil || info.ModTime().After(cutoff) {
			continue
		}
		os.Remove(filepath.Join(dir, name))
	}
}

// BuildEntries bundles many entries in one esbuild pass and returns the file
// each one was written to. The point is the shared graph: a suite of hundreds
// of test files imports the same components, and one build compiles them once
// instead of once per file.
//
// No entry may declare a vi.mock: the mock plugin answers a specifier by name
// for the whole build, so two entries in one pass would share one answer and a
// mock one file wrote would leak into the next (mocks.go).
func BuildEntries(opt Options, entries []string, outDir string) (map[string]string, error) {
	if len(entries) == 0 {
		return map[string]string{}, nil
	}
	root, err := filepath.Abs(opt.Root)
	if err != nil {
		return nil, err
	}
	store := opt.Store
	if store == "" {
		store = root
	}
	cache := opt.Cache
	if cache == nil {
		cache = NewSvelteCache(root, store, opt.Rtd)
	}
	if err := os.MkdirAll(outDir, 0o755); err != nil {
		return nil, err
	}
	loaders := newLoaderPlugin(root, outDir, store, opt.Minify)
	loaders.dev = cache.Dev()
	cfg, err := ReadConfig(root)
	if err != nil {
		return nil, err
	}
	// Every entry is built through a wrapper this call writes, so no two entries
	// can land on one output path. esbuild lays several entries out relative to
	// their common base directory, and that base moves with the chunk: a project
	// with no setup files hands over the test files themselves, so a/dup.test.ts
	// in one chunk and b/dup.test.ts in the next both come out as dup.test.mjs
	// and the later chunk replaces the earlier file's bundle. The test that runs
	// then is the other file's, and nothing reports it.
	// The wrappers live in a subdirectory so their names are the outputs' names:
	// esbuild lays every entry out relative to the entries' common base, which is
	// this directory for every chunk, and refuses to write an output over an
	// input.
	wrapDir := filepath.Join(outDir, ".aetox-entries")
	if err := os.MkdirAll(wrapDir, 0o755); err != nil {
		return nil, err
	}
	byWrapper := make(map[string]string, len(entries))
	points := make([]string, len(entries))
	for i, e := range entries {
		abs, aerr := filepath.Abs(e)
		if aerr != nil {
			return nil, aerr
		}
		key := filepath.ToSlash(abs)
		sum := sha256.Sum256([]byte(key))
		w := filepath.Join(wrapDir, "entry-"+hex.EncodeToString(sum[:8])+".mjs")
		if prev, dup := byWrapper[filepath.ToSlash(w)]; dup && prev != e {
			return nil, fmt.Errorf("entries %q and %q want one output name", prev, e)
		}
		byWrapper[filepath.ToSlash(w)] = e
		// Same bytes every time, so two processes sharing an outDir write the same
		// wrapper rather than racing over different contents.
		if err := os.WriteFile(w, []byte("import "+strconv.Quote(key)+"\n"), 0o644); err != nil {
			return nil, err
		}
		points[i] = w
	}
	testFiles := testEntryFiles(entries)
	live := liveTargets(testFiles)
	cache.setLive(live)
	batch := api.BuildOptions{
		AbsWorkingDir: root,
		EntryPoints:   points,
		Outdir:        outDir,
		OutExtension:  map[string]string{".js": ".mjs"},
		Bundle:        true,
		Format:        api.FormatESModule,
		// Every entry imports the same Svelte runtime, the same testing library
		// and the same components. Split, those become chunks with a content
		// hash in the name, so the page can serve one copy with a cache header
		// that outlives a navigation, and a file pays for its own code only.
		// Splitting is off, and measured off: it cut the batch build's memory and
		// a fifth of a DOM corpus's wall, but two files that pass without it fail
		// with it — editorGitFormat and roomInspector read a binding that a chunk
		// boundary left undefined, which is the import cycle esbuild's code
		// splitting does not support. The app has cycles; until they are gone,
		// one file per entry is the only correct shape. AETOX_SPLITTING=1 turns
		// it back on for the next experiment.
		Splitting:  os.Getenv("AETOX_SPLITTING") != "",
		Conditions: esbuildConditions(cache.Dev()),
		ChunkNames: "chunk-[hash]",
		// Relative, not rooted at "/": a chunk import is read by two different
		// loaders — the page, where "/chunk-….mjs" is its own server, and the
		// host, where the bundle is a file on disk and a rooted path resolves to
		// C:\chunk-….mjs. "./chunk-….mjs" is the one spelling both find.
		PublicPath: "",
		Platform:   api.PlatformBrowser,
		Target:     api.ES2022,
		EntryNames: "[name]",
		AssetNames: "assets/[name]-[hash]",
		Metafile:   true,
		Loader:     assetLoaders,
		Plugins:    []api.Plugin{livePlugin(live), testSourcePlugin(testFiles, root, cache.Dev()), resolvePlugin(root, cfg.Test.Resolve), loaders.barePlugin(), globPlugin{esmDirname: true}.plugin(), loaders.plugin(), katexPlugin(), sveltePlugin(cache)},
		NodePaths:  []string{filepath.Join(store, ".aetox-rt", "store", "node_modules")},
		External:   []string{"vitest", "node:*"},
		Define:     definesFor(cache),
		// Written by writeOutputs below, so the module helper can be armed in
		// memory: the same reason BuildEntry's build says false.
		Write:            false,
		LogLevel:         api.LogLevelSilent,
		PreserveSymlinks: true,
		LogOverride:      map[string]api.LogLevel{"import-is-undefined": api.LogLevelSilent},
	}
	res := api.Build(batch)
	if len(res.Errors) > 0 {
		return nil, fmt.Errorf("%s", formatMessages(res.Errors))
	}
	// A batch file that resets its modules gets its epoch bundle here, with its
	// own mocks: the batch build has none, one file's vi.mock is not another's.
	epochPlugins := func(f string, src []byte) []api.Plugin {
		mocks := ScanMocks(src)
		for i := range mocks {
			mocks[i].Dir = filepath.Dir(f)
		}
		ps := append([]api.Plugin(nil), batch.Plugins...)
		if len(mocks) > 0 {
			ps = append([]api.Plugin{mockPlugin(mocks, ProbeMocks(mocks, batch))}, ps...)
		}
		return ps
	}
	if err := buildEpochs(root, testFiles, cache.Dev(), batch, epochPlugins); err != nil {
		return nil, err
	}
	// A file a test can re-import has to be re-evaluable: the bundle's module
	// helper is armed in memory and each output is written once (reset.go).
	if err := writeOutputs(res.OutputFiles); err != nil {
		return nil, err
	}
	var meta struct {
		Outputs map[string]struct {
			EntryPoint string `json:"entryPoint"`
		} `json:"outputs"`
	}
	if err := json.Unmarshal([]byte(res.Metafile), &meta); err != nil {
		return nil, err
	}
	out := make(map[string]string, len(entries))
	for path, o := range meta.Outputs {
		if o.EntryPoint == "" || strings.HasSuffix(path, ".css") || strings.HasSuffix(path, ".map") {
			continue
		}
		abs := o.EntryPoint
		if !filepath.IsAbs(abs) {
			abs = filepath.Join(root, filepath.FromSlash(abs))
		}
		key, ok := byWrapper[filepath.ToSlash(abs)]
		if !ok {
			continue
		}
		written := path
		if !filepath.IsAbs(written) {
			written = filepath.Join(root, filepath.FromSlash(written))
		}
		out[key] = written
	}
	return out, nil
}

// writeOutputs writes what esbuild produced, arming each file that carries a
// module helper first (reset.go). esbuild is asked for Write:false because the
// arming has to happen before the bytes reach the disk: writing a bundle and
// then reading it back to rewrite it is two extra passes over megabytes, and on
// a machine with a virus scanner in the write path that is the most expensive
// part of a run's build. A CSS or asset output carries no helper and is written
// unchanged.
func writeOutputs(files []api.OutputFile) error {
	for _, f := range files {
		if f.Path == "" {
			continue
		}
		body, err := armResets(f.Contents)
		if err != nil {
			return fmt.Errorf("%s: %w", f.Path, err)
		}
		if err := os.MkdirAll(filepath.Dir(f.Path), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(f.Path, body, 0o644); err != nil {
			return err
		}
	}
	return nil
}

// isRuntimeModule reports a specifier the host answers itself.
func isRuntimeModule(spec string) bool {
	return spec == "vitest" || strings.HasPrefix(spec, "node:")
}
