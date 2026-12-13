// Package tests runs a vitest-style test file on the runtime: the file imports
// 'vitest', which the host answers with its own shim, and the driver asks that
// shim what it collected.
package tests

import (
	_ "embed"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/runner"
)

//go:embed runner.mjs
var driver []byte

//go:embed dom.mjs
var domInstaller []byte

// Failure is one test that did not pass, named by its suite path.
type Failure struct {
	Name    string `json:"name"`
	Message string `json:"message"`
	// File and Line are the place the test threw, when the shim puts the
	// error's stack in the failure it reports. Both stay empty when it does
	// not: a guessed line is worse than no line (§6 of the tool contract).
	File string `json:"file,omitempty"`
	Line int    `json:"line,omitempty"`
}

// Report is what one test file did.
type Report struct {
	Passed int `json:"passed"`
	Failed int `json:"failed"`
	// Skipped is how many tests the shim reported as skipped — it.skip, a
	// skipped suite, a file-level skip. It is additive: passed and failed
	// count what they always counted and OK does not read it, so a file whose
	// only test was skipped is still a file that ran.
	Skipped   int       `json:"skipped,omitempty"`
	Failures  []Failure `json:"failures"`
	LoadError string    `json:"loadError"`
	// DOM names the library this file ran against inside the host and what
	// installing it cost. Empty when the file ran with no DOM at all, which is
	// both the plain path and a node-environment file.
	DOM *DOMReport `json:"dom,omitempty"`
}

// DOMReport is the installation a file paid for: which library, how long it
// took to import and build a window, and how many globals it put in scope.
type DOMReport struct {
	Library string `json:"library"`
	MS      int    `json:"ms"`
	Globals int    `json:"globals"`
}

// OK reports whether the file passed: it loaded and every test in it passed.
func (r Report) OK() bool { return r.LoadError == "" && r.Failed == 0 }

// Suite runs many test files through one host. The host is paid for once —
// that is the whole point of a host that stays alive — and every file still
// gets a fresh isolate, so a global one file writes cannot reach the next.
// Files run one at a time, which is what lets out belong to the current job.
type Suite struct {
	rn    *runner.Runner
	root  string
	rtd   string
	cache *bundle.SvelteCache
	out   []string // the running job's "out" lines, reset before each file
	// globals and setup come from aetox.config.json's test section: the two
	// settings a project that runs under vitest's `globals: true` expects, and
	// that a runner without them cannot honour.
	globals bool
	setup   []string
	seq     int
	// dom is the specifier of the DOM library a file that needs a page gets,
	// installed by the driver before the test's module graph is imported.
	// Empty means this suite has no DOM to give and such a file will fail on
	// `document is not defined` — which is what `--dom=never` asks for.
	dom string
}

// NewSuite starts a suite over root. A test reads its project's environment the
// way it does under vitest, so the grant is the ambient set in one token ("*");
// the host answers undefined for a name that is not set, as Node does.
func NewSuite(rtdPath, root string, timeout time.Duration) *Suite {
	return NewSuiteWith(SuiteOptions{RtdPath: rtdPath, Root: root, Timeout: timeout})
}

// SuiteOptions is what a suite is made of. It exists for Dom: a suite that can
// give a file a page inside the host supplies the library's specifier, and one
// that cannot leaves it empty.
type SuiteOptions struct {
	RtdPath string
	Root    string
	Timeout time.Duration
	// Dom is the DOM library's specifier as the driver imports it (a file: URL
	// or a package name). Empty: no DOM.
	Dom string
	// DomRoot is the directory the host needs granted besides Root to read that
	// library and its dependencies — a library installed outside the project
	// lives nowhere the root grant reaches.
	DomRoot string
	// HeapMB is the per-job V8 heap cap. A file that renders a page needs more
	// than one that only runs, so this is the caller's to raise (--max-heap)
	// rather than a constant here. 0 keeps 256 MB.
	HeapMB int64
}

// NewSuiteWith starts a suite from SuiteOptions.
func NewSuiteWith(o SuiteOptions) *Suite {
	rtdPath, root, timeout := o.RtdPath, o.Root, o.Timeout
	if timeout <= 0 {
		timeout = 120 * time.Second
	}
	// One component cache for the whole suite: every file imports the same app
	// components, and compiling them once per file is what made a 40-file chunk
	// run for half an hour.
	cfg, _ := bundle.ReadConfig(root)
	heap := o.HeapMB
	if heap <= 0 {
		heap = 256
	}
	s := &Suite{root: root, rtd: rtdPath, cache: bundle.NewSvelteCache(root, "", rtdPath),
		globals: cfg.Test.Globals, setup: cfg.Test.SetupFiles, dom: o.Dom}
	grant := []string{root}
	if o.DomRoot != "" && !strings.HasPrefix(o.DomRoot, root) {
		grant = append(grant, o.DomRoot)
	}
	s.rn = runner.New(runner.Options{
		RtdPath:  rtdPath,
		Cwd:      root,
		Timeout:  timeout,
		HeapMB:   heap,
		AllowFS:  grant,
		AllowEnv: []string{"*"},
		OnEvent: func(line []byte) {
			var ev protocol.Event
			if json.Unmarshal(line, &ev) == nil && ev.Ev == "out" {
				s.out = append(s.out, ev.Text)
			}
		},
	})
	return s
}

// Hosts is the number of host processes this suite started, for the report.
func (s *Suite) Hosts() int { return s.rn.Hosts() }

// PeakRSSMB is the highest resident set the suite's host reached, in MB. It is
// the same number `aetox-rt test` prints as peak_rss_mb, read after Close —
// which is where the host's last sample is folded into the total.
func (s *Suite) PeakRSSMB() int64 { return s.rn.PeakRSSMB() }

// Close shuts the host down and folds its peak RSS into the run total.
func (s *Suite) Close() { s.rn.Close() }

// RunFile runs one test file in the suite's host. The file keeps its own
// isolate, so a global one file writes cannot reach the next.
func (s *Suite) RunFile(file string) (Report, error) { return s.RunFileDOM(file, false) }

// RunFileDOM runs one file and, when needDOM is set, gives it the suite's DOM
// on the host's global object before its module graph is imported. A file that
// declares @vitest-environment node is run with needDOM false and never sees
// one.
func (s *Suite) RunFileDOM(file string, needDOM bool) (Report, error) {
	abs, err := filepath.Abs(file)
	if err != nil {
		return Report{}, err
	}
	tmp := filepath.Join(s.root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return Report{}, err
	}
	drv, err := writeDriver(s.root)
	if err != nil {
		return Report{}, err
	}

	// The file is bundled first, the way vite bundles a test: that is where
	// TypeScript beyond stripping, CSS imports, CommonJS and .svelte components
	// become JavaScript this runtime can run. 'vitest' and 'node:*' stay
	// imports, because the host answers them.
	s.seq++
	entry, err := bundle.TestEntry(s.root, tmp, abs, s.setup, s.seq)
	if err != nil {
		return Report{LoadError: err.Error()}, nil
	}
	bundled, err := bundle.BuildEntry(bundle.Options{
		Root:  s.root,
		Store: s.root,
		Rtd:   s.rtd,
		Cache: s.cache,
	}, entry, filepath.Join(tmp, "bundle.mjs"))
	if err != nil {
		return Report{LoadError: err.Error()}, nil
	}

	return s.run(drv, bundled, needDOM)
}

// RunBundled runs a file whose bundle a batch build already wrote. The graph is
// shared with the rest of the suite, so this file does not pay to build it
// again — a suite of hundreds of files builds its shared components once.
func (s *Suite) RunBundled(file, bundled string) (Report, error) {
	return s.RunBundledDOM(file, bundled, false)
}

// RunBundledDOM is RunBundled with the same per-file DOM choice RunFileDOM
// makes.
func (s *Suite) RunBundledDOM(file, bundled string, needDOM bool) (Report, error) {
	drv, err := writeDriver(s.root)
	if err != nil {
		return Report{}, err
	}
	return s.run(drv, bundled, needDOM)
}

// writeDriver writes the driver and the DOM installer beside it, where the
// driver's `import('./dom.mjs')` finds it, and returns the driver's path.
func writeDriver(root string) (string, error) {
	tmp := filepath.Join(root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return "", err
	}
	dom := filepath.Join(tmp, "dom.mjs")
	if err := os.WriteFile(dom, domInstaller, 0o644); err != nil {
		return "", err
	}
	drv := filepath.Join(tmp, "runner.mjs")
	if err := os.WriteFile(drv, driver, 0o644); err != nil {
		return "", err
	}
	return drv, nil
}

// run is the tail both entry points share: one job in the suite's host, one
// report out of it.
func (s *Suite) run(drv, bundled string, needDOM bool) (Report, error) {
	s.out = s.out[:0]
	argv := []string{}
	if s.globals {
		argv = append(argv, "--globals")
	}
	// The suite's own DOM, never the caller's: a file cannot ask for a library
	// this suite was not built with, and `--dom=never` is a suite with none.
	if needDOM && s.dom != "" {
		argv = append(argv, "--dom="+s.dom)
	}
	argv = append(argv, bundled)
	term := s.rn.Job(drv, argv)
	out := s.out

	switch term.Ev {
	case "job.result":
	case "job.error":
		return Report{LoadError: term.Message}, nil
	case "job.killed":
		return Report{LoadError: "killed (" + term.Reason + ")"}, nil
	default:
		return Report{LoadError: term.Internal}, nil
	}
	if len(out) == 0 {
		return Report{LoadError: "the test file printed no result"}, nil
	}
	// The last line is the result, unless the file failed to load — then the
	// loadError line is the only thing printed and it is the answer.
	var rep Report
	if err := json.Unmarshal([]byte(out[len(out)-1]), &rep); err != nil {
		return Report{}, fmt.Errorf("test result: %w", err)
	}
	// A file whose every test was skipped printed a result and not an empty
	// suite, so Skipped keeps this from reading its line as a load failure.
	if rep.LoadError == "" && rep.Passed == 0 && rep.Failed == 0 && rep.Skipped == 0 {
		for _, line := range out {
			var probe Report
			if json.Unmarshal([]byte(line), &probe) == nil && probe.LoadError != "" {
				return probe, nil
			}
		}
	}
	return rep, nil
}

// NeedsDOM reports whether a file asks for @testing-library/svelte: that import
// is the one thing that decides a test needs a real page, and it is what
// --dom=auto reads when the project declares no environment.
func NeedsDOM(src []byte) bool {
	return strings.Contains(string(src), "@testing-library/svelte")
}

// docblockEnvironment reads @vitest-environment from a comment line: vitest
// lets one file choose its own environment, and that choice wins over the
// project's test.environment. The first declaration wins, as it does there.
func docblockEnvironment(src []byte) string {
	const marker = "@vitest-environment"
	inBlock := false
	for _, raw := range strings.Split(string(src), "\n") {
		line := strings.TrimSpace(raw)
		if !inBlock {
			switch {
			case line == "":
				continue
			case strings.HasPrefix(line, "//"):
				// a line of the leading comment block
			case strings.HasPrefix(line, "/*"):
				inBlock = !strings.Contains(line, "*/")
			case strings.HasPrefix(line, "*"):
				// the continuation of a block comment
			default:
				// the file's code began: a later comment is not a docblock
				return ""
			}
		} else if strings.Contains(line, "*/") {
			inBlock = false
		}
		i := strings.Index(line, marker)
		if i < 0 {
			continue
		}
		rest := strings.TrimSpace(line[i+len(marker):])
		rest = strings.TrimSpace(strings.TrimPrefix(rest, "="))
		fields := strings.Fields(rest)
		if len(fields) == 0 {
			continue
		}
		return strings.Trim(fields[0], "*/\"'` ")
	}
	return ""
}

// NeedsDOMFor decides whether a file needs a page. The file's own
// @vitest-environment docblock wins over the project's environment, which wins
// over the import scan NeedsDOM does; why names the rule that decided, so a run
// can say where its answer came from.
func NeedsDOMFor(src []byte, projectEnv string) (need bool, why string) {
	if env := docblockEnvironment(src); env != "" {
		if strings.EqualFold(env, "node") {
			return false, "docblock @vitest-environment node"
		}
		return true, "docblock @vitest-environment " + env
	}
	env := strings.TrimSpace(projectEnv)
	if env != "" {
		if strings.EqualFold(env, "node") {
			return false, "project environment node"
		}
		return true, "project environment " + env
	}
	if NeedsDOM(src) {
		return true, "import @testing-library/svelte"
	}
	return false, "no DOM signal"
}

// ProjectEnvironment is the environment a project declares for its tests:
// aetox.config.json's test.environment first, then a best-effort text read of
// vite.config.{ts,js,mjs} — the file is scanned, never evaluated. Anything it
// cannot read answers "" and the caller keeps the import-scan behaviour.
func ProjectEnvironment(root string) string {
	if cfg, err := bundle.ReadConfig(root); err == nil {
		if env := strings.TrimSpace(cfg.Test.Environment); env != "" {
			return env
		}
	}
	for _, name := range []string{"vite.config.ts", "vite.config.js", "vite.config.mjs"} {
		b, err := os.ReadFile(filepath.Join(root, name))
		if err != nil {
			continue
		}
		if env := environmentFromViteConfig(b); env != "" {
			return env
		}
	}
	return ""
}

// environmentFromViteConfig finds the `test: { ... }` block in a vite config
// and reads environment: '<value>' out of it. It is a text scan on purpose:
// the runtime never evaluates a project's config, and a shape this scan cannot
// read is a miss, not an error.
func environmentFromViteConfig(src []byte) string {
	s := string(src)
	start, end := viteTestBlock(s)
	if start < 0 {
		return ""
	}
	return environmentIn(s[start:end])
}

// viteTestBlock returns the inside of the braced block after a bare `test:`
// key: the vitest settings. start/end are -1 when no such block closes.
func viteTestBlock(s string) (start, end int) {
	from := 0
	for {
		i := strings.Index(s[from:], "test")
		if i < 0 {
			return -1, -1
		}
		i += from
		from = i + len("test")
		if (i > 0 && identByte(s[i-1])) || (from < len(s) && identByte(s[from])) {
			continue
		}
		k := from
		for k < len(s) && isSpaceByte(s[k]) {
			k++
		}
		if k >= len(s) || s[k] != ':' {
			continue
		}
		k++
		for k < len(s) && isSpaceByte(s[k]) {
			k++
		}
		if k >= len(s) || s[k] != '{' {
			continue
		}
		close, ok := matchBrace(s, k)
		if !ok {
			return -1, -1
		}
		return k + 1, close
	}
}

// matchBrace returns the index of the brace that closes the one at open,
// skipping string bodies and comments so their braces do not count.
func matchBrace(s string, open int) (int, bool) {
	depth := 0
	for i := open; i < len(s); i++ {
		switch s[i] {
		case '{':
			depth++
		case '}':
			depth--
			if depth == 0 {
				return i, true
			}
		case '\'', '"', '`':
			q := s[i]
			for i++; i < len(s); i++ {
				if s[i] == '\\' {
					i++
					continue
				}
				if s[i] == q {
					break
				}
			}
		case '/':
			if i+1 < len(s) && s[i+1] == '/' {
				for i < len(s) && s[i] != '\n' {
					i++
				}
			} else if i+1 < len(s) && s[i+1] == '*' {
				for i += 2; i+1 < len(s) && !(s[i] == '*' && s[i+1] == '/'); i++ {
				}
				i++
			}
		}
	}
	return 0, false
}

// environmentIn reads the first `environment: '<value>'` in a block. A
// declaration that is not a plain string literal is skipped.
func environmentIn(block string) string {
	const key = "environment"
	for i := 0; i < len(block); {
		j := strings.Index(block[i:], key)
		if j < 0 {
			return ""
		}
		j += i
		i = j + len(key)
		if (j > 0 && identByte(block[j-1])) || (i < len(block) && identByte(block[i])) {
			continue
		}
		k := i
		for k < len(block) && isSpaceByte(block[k]) {
			k++
		}
		if k >= len(block) || block[k] != ':' {
			continue
		}
		k++
		for k < len(block) && isSpaceByte(block[k]) {
			k++
		}
		if k >= len(block) {
			return ""
		}
		q := block[k]
		if q != '\'' && q != '"' && q != '`' {
			continue
		}
		k++
		start := k
		for k < len(block) && block[k] != q {
			k++
		}
		return strings.TrimSpace(block[start:k])
	}
	return ""
}

func identByte(b byte) bool {
	return b == '_' || b == '$' || (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9')
}

func isSpaceByte(b byte) bool {
	return b == ' ' || b == '\t' || b == '\n' || b == '\r'
}

// DOMLookup is the DOM library a file gets when it runs inside the host
// instead of in a browser page.
type DOMLookup struct {
	// Spec is what the driver imports: a file: URL to the library's entry.
	Spec string
	// Dir is the library's own directory and Root the node_modules it lives
	// under. The host is granted Root, because a library installed outside the
	// project reads its dependencies from there.
	Dir  string
	Root string
	// Name and Version are what the run reports, e.g. happy-dom@21.0.4.
	Name    string
	Version string
}

// DOMLibrary answers which DOM library an in-host page is built from.
//
// The order is the one a project and its runtime can both satisfy:
//
//  1. AETOX_DOM_MODULE, an explicit answer — a package directory or the entry
//     file itself — for a run that has to pin one;
//  2. the project's own node_modules, which is where vitest's
//     `environment: 'happy-dom'` takes it from, so a project that already has
//     the library needs no new setting;
//  3. the project's package store (.aetox-rt/store/node_modules), which is what
//     `aetox-rt fetch` fills;
//  4. the runtime's own store under the user's cache directory, which is where
//     a runtime-provided library lives so that no project has to be changed to
//     run its tests.
//
// A library that is in none of them is an error naming the one command that
// puts it in the last: a run that quietly used a different DOM than asked for
// would be measuring something else.
func DOMLibrary(root string) (DOMLookup, error) {
	if explicit := strings.TrimSpace(os.Getenv("AETOX_DOM_MODULE")); explicit != "" {
		l, err := lookupPackage(explicit)
		if err != nil {
			return DOMLookup{}, fmt.Errorf("AETOX_DOM_MODULE: %w", err)
		}
		return l, nil
	}
	var candidates []string
	candidates = append(candidates, filepath.Join(root, "node_modules", "happy-dom"))
	candidates = append(candidates, filepath.Join(root, ".aetox-rt", "store", "node_modules", "happy-dom"))
	if cache, err := os.UserCacheDir(); err == nil {
		candidates = append(candidates, filepath.Join(cache, "aetox-rt", "dom", "node_modules", "happy-dom"))
	}
	for _, dir := range candidates {
		if st, err := os.Stat(dir); err != nil || !st.IsDir() {
			continue
		}
		l, err := lookupPackage(dir)
		if err != nil {
			continue // a directory that is not a loadable package is a miss
		}
		return l, nil
	}
	return DOMLookup{}, fmt.Errorf("no DOM library for the host: %s",
		"install happy-dom (aetox-rt fetch, or npm i -D happy-dom), or point AETOX_DOM_MODULE at one")
}

// lookupPackage turns a package directory into the entry the driver imports.
// The entry is the package.json's own answer — main, then module — because a
// library that changes its layout is still the library, and guessing a file
// name would break on the next version.
func lookupPackage(dir string) (DOMLookup, error) {
	st, err := os.Stat(dir)
	if err != nil {
		return DOMLookup{}, err
	}
	if !st.IsDir() {
		// an entry file: the package around it still decides the name and the
		// directory the host has to read.
		pkgDir := filepath.Dir(filepath.Dir(dir))
		return finishLookup(dir, pkgDir)
	}
	var pj struct {
		Name    string `json:"name"`
		Version string `json:"version"`
		Main    string `json:"main"`
		Module  string `json:"module"`
	}
	raw, err := os.ReadFile(filepath.Join(dir, "package.json"))
	if err != nil {
		return DOMLookup{}, err
	}
	if err := json.Unmarshal(raw, &pj); err != nil {
		return DOMLookup{}, fmt.Errorf("%s/package.json: %w", dir, err)
	}
	entry := pj.Module
	if entry == "" {
		entry = pj.Main
	}
	if entry == "" {
		entry = "index.js"
	}
	if !strings.HasPrefix(entry, "./") {
		entry = "./" + entry
	}
	return finishLookup(filepath.Join(dir, filepath.FromSlash(entry)), dir)
}

// finishLookup fills in the file URL and the directory that has to be granted:
// the node_modules holding the package, so a dependency installed beside it is
// readable too.
func finishLookup(entry, dir string) (DOMLookup, error) {
	abs, err := filepath.Abs(entry)
	if err != nil {
		return DOMLookup{}, err
	}
	if _, err := os.Stat(abs); err != nil {
		return DOMLookup{}, err
	}
	l := DOMLookup{Spec: fileURL(abs), Dir: dir, Root: filepath.Dir(filepath.Dir(dir))}
	if raw, err := os.ReadFile(filepath.Join(dir, "package.json")); err == nil {
		var pj struct {
			Name    string `json:"name"`
			Version string `json:"version"`
		}
		if json.Unmarshal(raw, &pj) == nil {
			l.Name, l.Version = pj.Name, pj.Version
		}
	}
	if l.Name == "" {
		l.Name = filepath.Base(dir)
	}
	return l, nil
}

// fileURL is the form `import()` takes a path in. The runtime's own loader
// strips file:// and reads the rest as a path, and so does Node.
func fileURL(p string) string {
	s := strings.ReplaceAll(p, "\\", "/")
	if !strings.HasPrefix(s, "/") {
		s = "/" + s
	}
	return "file://" + s
}

// HasVitestImport reports whether a file asks for the test API, which is the
// one thing that decides between the test runner and a plain run.
func HasVitestImport(src []byte) bool {
	s := string(src)
	for _, q := range []string{`"vitest"`, `'vitest'`} {
		if strings.Contains(s, "from "+q) || strings.Contains(s, "import("+q) {
			return true
		}
	}
	return false
}

// EntryFiles returns the module each test file is bundled from: the file
// itself, or a wrapper that imports the project's setup files first. A batch
// build needs every wrapper up front, and it has to be the same wrapper RunFile
// would have written, or a batched run and a single run would not be the same
// program.
func EntryFiles(root string, files []string) ([]string, error) {
	cfg, err := bundle.ReadConfig(root)
	if err != nil {
		return nil, err
	}
	if len(cfg.Test.SetupFiles) == 0 {
		return files, nil
	}
	tmp := filepath.Join(root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return nil, err
	}
	out := make([]string, len(files))
	for i, f := range files {
		abs, aerr := filepath.Abs(f)
		if aerr != nil {
			return nil, aerr
		}
		e, terr := bundle.TestEntry(root, tmp, abs, cfg.Test.SetupFiles, 1000000+i)
		if terr != nil {
			return nil, terr
		}
		out[i] = e
	}
	return out, nil
}
