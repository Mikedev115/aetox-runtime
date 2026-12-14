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
	"runtime"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"github.com/aetox/aetox-runtime/internal/bundle"
	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/runner"
)

//go:embed runner.mjs
var driver []byte

//go:embed dom.mjs
var domInstaller []byte

// jsdomWindow is the module a jsdom lookup is installed through: the installer
// asks a library for `Window`, and jsdom's constructor is `JSDOM`. It is
// written beside the driver with the library's own entry in its import.
//
//go:embed jsdom-window.mjs
var jsdomWindow []byte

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
	rn   *runner.Runner
	root string
	rtd  string
	// dir holds this suite's driver and DOM installer. It is the suite's own
	// because --workers runs several suites in one process and they all used to
	// write <root>/.aetox-rt/tmp/tests/runner.mjs: one worker's write of a file
	// another worker was importing gave `installer.install is not a function`
	// and a file that printed no result — twice in one full corpus run.
	dir   string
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

// suiteSeq orders the suites of this process, so each has a directory of its
// own even when they are started in the same millisecond.
var suiteSeq atomic.Uint64

// suiteDir makes this suite's own directory under the project's scratch tests
// folder and removes the ones earlier runs left behind. A directory a live
// suite owns is minutes old at most; an hour is many runs' worth of margin.
func suiteDir(root string) string {
	base := filepath.Join(root, ".aetox-rt", "tmp", "tests")
	dir := filepath.Join(base, fmt.Sprintf("s%d-%d", os.Getpid(), suiteSeq.Add(1)))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return dir
	}
	cutoff := time.Now().Add(-time.Hour)
	if ents, err := os.ReadDir(base); err == nil {
		for _, e := range ents {
			if !e.IsDir() || !strings.HasPrefix(e.Name(), "s") {
				continue
			}
			if info, ierr := e.Info(); ierr == nil && info.ModTime().Before(cutoff) {
				os.RemoveAll(filepath.Join(base, e.Name()))
			}
		}
	}
	return dir
}

// NewSuite starts a suite over root. A test reads its project's environment the
// way it does under vitest, so the grant is the ambient set in one token ("*");
// the host answers undefined for a name that is not set, as Node does.
func NewSuite(rtdPath, root string, timeout time.Duration) (*Suite, error) {
	return NewSuiteWith(SuiteOptions{RtdPath: rtdPath, Root: root, Timeout: timeout})
}

// DefaultTimeout is one file's budget when a run was not told one. A file is
// not a job: the corpus's Settings.test.ts runs 127 tests in 17 s alone and
// ~45 s beside seven other workers, so run's 30 s (or the 120 s this used to
// be) ends a file that is doing its work. vitest caps a test at 5 s and never a
// file; 300 s is six times the slowest file measured, and a file that really
// hangs still ends — F9 proves that with --timeout=1s.
const DefaultTimeout = 300 * time.Second

// SuiteOptions is what a suite is made of. It exists for Dom: a suite that can
// give a file a page inside the host supplies the library's specifier, and one
// that cannot leaves it empty.
type SuiteOptions struct {
	RtdPath string
	Root    string
	// Timeout is one file's budget, not one job's: a file runs a whole
	// sequence of tests on a worker that shares the machine with seven others.
	// 0 takes the suite default, 300 s.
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
	// rather than a constant here. 0 keeps the suite default, 1024 MB.
	HeapMB int64
}

// TestGrantEnv names the environment variable a test run reads to widen the
// host's fs grant beyond the project root. Its value is a list of absolute
// directories separated by ';' (',' is accepted too). Unset — the default —
// grants nothing outside Root: a record that sits beside the project and not in
// it is not opened by a test run that did not ask for it.
const TestGrantEnv = "AETOX_TEST_GRANT"

// ParseTestGrant turns a TestGrantEnv value into the directories to grant. An
// empty value grants nothing, and an empty entry between separators is skipped.
// "*" is refused rather than read as every path, and a relative path is refused
// rather than resolved against whatever directory the caller ran in: either
// would grant something other than the directory the person named. The error
// names the variable and the entry that was wrong.
func ParseTestGrant(value string) ([]string, error) {
	var out []string
	for _, part := range strings.FieldsFunc(value, func(r rune) bool { return r == ';' || r == ',' }) {
		p := strings.TrimSpace(part)
		if p == "" {
			continue
		}
		if strings.Contains(p, "*") {
			return nil, fmt.Errorf("%s: \"%s\" contains a wildcard; grant a directory, not a pattern", TestGrantEnv, p)
		}
		if !filepath.IsAbs(p) {
			return nil, fmt.Errorf("%s: \"%s\" is not an absolute path", TestGrantEnv, p)
		}
		out = append(out, filepath.Clean(p))
	}
	return out, nil
}

// suiteGrant is the fs grant one suite's host gets: the project root, the DOM
// library's directory when it sits outside that root, and whatever the caller
// added. A directory already named is not repeated, so a refusal lists each
// root once in the message the person has to act on.
func suiteGrant(root, domRoot string, extra []string) []string {
	same := func(a, b string) bool {
		if runtime.GOOS == "windows" {
			return strings.EqualFold(filepath.Clean(a), filepath.Clean(b))
		}
		return filepath.Clean(a) == filepath.Clean(b)
	}
	grant := []string{root}
	add := func(p string) {
		if p == "" {
			return
		}
		for _, g := range grant {
			if same(g, p) {
				return
			}
		}
		grant = append(grant, p)
	}
	if domRoot != "" && !strings.HasPrefix(domRoot, root) {
		add(domRoot)
	}
	for _, p := range extra {
		add(p)
	}
	return grant
}

// NewSuiteWith starts a suite from SuiteOptions. The host's fs grant is the
// project root plus AETOX_TEST_GRANT, and an invalid grant is an error rather
// than a run that quietly reads less than it was told to.
func NewSuiteWith(o SuiteOptions) (*Suite, error) {
	extra, err := ParseTestGrant(os.Getenv(TestGrantEnv))
	if err != nil {
		return nil, err
	}
	rtdPath, root, timeout := o.RtdPath, o.Root, o.Timeout
	if timeout <= 0 {
		timeout = DefaultTimeout
	}
	// One component cache for the whole suite: every file imports the same app
	// components, and compiling them once per file is what made a 40-file chunk
	// run for half an hour.
	cfg, _ := bundle.ReadConfig(root)
	// 512, not 256: one file of the corpus (agentMemorySettings) allocates
	// ~277 MB of a real DOM render, so a 256 MB ceiling killed it on a host
	// whose scan happened to be one allocation ahead — twice seen as a V8
	// `Fatal JavaScript out of memory` on a run that had passed the same file
	// minutes earlier. The ceiling is a guard against a runaway job, and a job
	// that legitimately needs 277 MB is not one. A suite that passes --max-heap
	// still decides for itself.
	//
	// 1024, not 512: Settings.test.ts (103 tests) needs between 640 and 768 MB
	// and was killed on the heap at 512 on every run, while vitest passes it in
	// a fork whose working set reaches 1,946 MB. Alone at 1024 it passes in
	// 26.6 s with a 1,119 MB resident set. Memory is judged on the whole process
	// tree against vitest's in the same window, not on one host's peak
	// (docs/adr/0004-ram-gate-is-tree-peak-vs-vitest.md).
	heap := o.HeapMB
	if heap <= 0 {
		heap = 1024
	}
	s := &Suite{root: root, rtd: rtdPath, cache: bundle.NewTestSvelteCache(root, "", rtdPath),
		globals: cfg.Test.Globals, setup: cfg.Test.SetupFiles, dom: o.Dom}
	s.dir = suiteDir(root)
	s.rn = runner.New(runner.Options{
		RtdPath:  rtdPath,
		Cwd:      root,
		Timeout:  timeout,
		HeapMB:   heap,
		AllowFS:  suiteGrant(root, o.DomRoot, extra),
		AllowEnv: []string{"*"},
		OnEvent: func(line []byte) {
			var ev protocol.Event
			if json.Unmarshal(line, &ev) == nil && ev.Ev == "out" {
				s.out = append(s.out, ev.Text)
			}
		},
	})
	return s, nil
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
	drv, err := writeDriver(s.dir)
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
	drv, err := writeDriver(s.dir)
	if err != nil {
		return Report{}, err
	}
	return s.run(drv, bundled, needDOM)
}

// writeDriver writes the driver and the DOM installer beside it, where the
// driver's `import('./dom.mjs')` finds it, and returns the driver's path.
func writeDriver(dir string) (string, error) {
	tmp := dir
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

// DOMEnvironment is the environment that decides how one file runs: its own
// @vitest-environment docblock, then the environment the project declares.
// Empty when neither names one, which is a file the import scan decides.
func DOMEnvironment(src []byte, projectEnv string) string {
	if env := strings.TrimSpace(docblockEnvironment(src)); env != "" {
		return env
	}
	return strings.TrimSpace(projectEnv)
}

// InHostDOM reports whether an environment names a DOM library this runtime
// can install inside the host. A name it does not know — "edge-runtime", a
// module path — is an environment only a browser page can provide.
func InHostDOM(env string) bool {
	switch strings.ToLower(strings.TrimSpace(env)) {
	case "jsdom", "happy-dom":
		return true
	}
	return false
}

// DOMRoute reports whether a DOM file runs inside the host under a --dom mode.
// auto follows the file's environment: a project that declares jsdom or
// happy-dom gets its page in the host, and one that declares nothing keeps the
// browser the import scan chose. host and hybrid have always run in the host;
// browser, always and never keep the page.
func DOMRoute(mode, env string) bool {
	switch mode {
	case "host", "hybrid":
		return true
	case "auto":
		return InHostDOM(env)
	}
	return false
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
	// Wanted and Fallback record a substitution: the environment named Wanted,
	// that library is not installed, and this one is used instead. A run says
	// so rather than quietly measuring a different DOM than the project named.
	Wanted   string
	Fallback bool
}

// DOMLibrary answers which DOM library an in-host page is built from for one
// environment. env is what the project declares (or the docblock of the file
// about to run): "jsdom" or "happy-dom" name a library, "node" and "" need
// none, and any other name — "edge-runtime", a module path — is an environment
// only a browser page can give, which the caller reads as "keep the browser".
//
// The order is the one a project and its runtime can both satisfy:
//
//  1. AETOX_DOM_MODULE, an explicit answer — a package directory or the entry
//     file itself — for a run that has to pin one;
//  2. the project's own node_modules, which is where vitest's
//     `environment: 'jsdom'` takes it from, so a project that already has
//     the library needs no new setting;
//  3. the project's package store (.aetox-rt/store/node_modules), which is what
//     `aetox-rt fetch` fills;
//  4. the runtime's own store under the user's cache directory, which is where
//     a runtime-provided library lives so that no project has to be changed to
//     run its tests.
//
// A jsdom found this way is wrapped in a module that exports `Window`, the one
// thing the installer asks of a library. A jsdom that is in none of them falls
// back to happy-dom, and the lookup says so: a run that quietly used a
// different DOM than the project named would be measuring something else. A
// happy-dom that is in none of them is an error naming the one command that
// puts it in the last.
func DOMLibrary(root, env string) (DOMLookup, error) {
	if explicit := strings.TrimSpace(os.Getenv("AETOX_DOM_MODULE")); explicit != "" {
		l, err := lookupPackage(explicit)
		if err != nil {
			return DOMLookup{}, fmt.Errorf("AETOX_DOM_MODULE: %w", err)
		}
		return withWindow(root, l)
	}
	want := strings.ToLower(strings.TrimSpace(env))
	switch want {
	case "", "node":
		return DOMLookup{}, nil
	case "jsdom", "happy-dom":
	default:
		return DOMLookup{}, fmt.Errorf("environment %q cannot run in the host: only jsdom and happy-dom can", env)
	}
	if l, ok := findDOMLibrary(root, want); ok {
		return withWindow(root, l)
	}
	if want == "jsdom" {
		if l, ok := findDOMLibrary(root, "happy-dom"); ok {
			l.Wanted, l.Fallback = "jsdom", true
			return l, nil
		}
	}
	return DOMLookup{}, fmt.Errorf("no %s for the host: %s", want,
		"install it (aetox-rt fetch, or npm i -D "+want+"), or point AETOX_DOM_MODULE at one")
}

// findDOMLibrary looks for one named package in the three places a project's
// tests can find it, in the order that lets a project pin its own copy.
func findDOMLibrary(root, name string) (DOMLookup, bool) {
	candidates := []string{
		filepath.Join(root, "node_modules", name),
		filepath.Join(root, ".aetox-rt", "store", "node_modules", name),
	}
	if cache, err := os.UserCacheDir(); err == nil {
		candidates = append(candidates, filepath.Join(cache, "aetox-rt", "dom", "node_modules", name))
	}
	for _, dir := range candidates {
		if st, err := os.Stat(dir); err != nil || !st.IsDir() {
			continue
		}
		l, err := lookupPackage(dir)
		if err != nil || l.Name != name {
			continue // a directory that is not the package asked for is a miss
		}
		return l, true
	}
	return DOMLookup{}, false
}

// withWindow is the driver's side of jsdom's missing `Window`: the library's
// constructor is `JSDOM`, so a jsdom lookup is pointed at a module written here
// that exports `Window` built from it. Any other library already exports the
// name and is returned unchanged.
func withWindow(root string, l DOMLookup) (DOMLookup, error) {
	if l.Name != "jsdom" {
		return l, nil
	}
	dir := filepath.Join(root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return DOMLookup{}, err
	}
	src := strings.ReplaceAll(string(jsdomWindow), "\"__AETOX_JSDOM_ENTRY__\"", strconv.Quote(l.Spec))
	p := filepath.Join(dir, "jsdom-window.mjs")
	if err := os.WriteFile(p, []byte(src), 0o644); err != nil {
		return DOMLookup{}, err
	}
	l.Spec = fileURL(p)
	return l, nil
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
