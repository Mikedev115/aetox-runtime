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
	Passed    int       `json:"passed"`
	Failed    int       `json:"failed"`
	Failures  []Failure `json:"failures"`
	LoadError string    `json:"loadError"`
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
}

// NewSuite starts a suite over root. A test reads its project's environment the
// way it does under vitest, so the grant is the ambient set in one token ("*");
// the host answers undefined for a name that is not set, as Node does.
func NewSuite(rtdPath, root string, timeout time.Duration) *Suite {
	if timeout <= 0 {
		timeout = 120 * time.Second
	}
	// One component cache for the whole suite: every file imports the same app
	// components, and compiling them once per file is what made a 40-file chunk
	// run for half an hour.
	cfg, _ := bundle.ReadConfig(root)
	s := &Suite{root: root, rtd: rtdPath, cache: bundle.NewSvelteCache(root, "", rtdPath),
		globals: cfg.Test.Globals, setup: cfg.Test.SetupFiles}
	s.rn = runner.New(runner.Options{
		RtdPath:  rtdPath,
		Cwd:      root,
		Timeout:  timeout,
		HeapMB:   256,
		AllowFS:  []string{root},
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
func (s *Suite) RunFile(file string) (Report, error) {
	abs, err := filepath.Abs(file)
	if err != nil {
		return Report{}, err
	}
	tmp := filepath.Join(s.root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return Report{}, err
	}
	drv := filepath.Join(tmp, "runner.mjs")
	if err := os.WriteFile(drv, driver, 0o644); err != nil {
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

	return s.run(drv, bundled)
}

// RunBundled runs a file whose bundle a batch build already wrote. The graph is
// shared with the rest of the suite, so this file does not pay to build it
// again — a suite of hundreds of files builds its shared components once.
func (s *Suite) RunBundled(file, bundled string) (Report, error) {
	tmp := filepath.Join(s.root, ".aetox-rt", "tmp", "tests")
	if err := os.MkdirAll(tmp, 0o755); err != nil {
		return Report{}, err
	}
	drv := filepath.Join(tmp, "runner.mjs")
	if err := os.WriteFile(drv, driver, 0o644); err != nil {
		return Report{}, err
	}
	return s.run(drv, bundled)
}

// run is the tail both entry points share: one job in the suite's host, one
// report out of it.
func (s *Suite) run(drv, bundled string) (Report, error) {
	s.out = s.out[:0]
	argv := []string{bundled}
	if s.globals {
		argv = []string{"--globals", bundled}
	}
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
	if rep.LoadError == "" && rep.Passed == 0 && rep.Failed == 0 {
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
