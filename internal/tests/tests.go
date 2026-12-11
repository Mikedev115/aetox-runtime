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
	s := &Suite{root: root, rtd: rtdPath, cache: bundle.NewSvelteCache(root, "", rtdPath)}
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
	bundled, err := bundle.BuildEntry(bundle.Options{
		Root:  s.root,
		Store: s.root,
		Rtd:   s.rtd,
		Cache: s.cache,
	}, abs, filepath.Join(tmp, "bundle.mjs"))
	if err != nil {
		return Report{LoadError: err.Error()}, nil
	}

	s.out = s.out[:0]
	term := s.rn.Job(drv, []string{bundled})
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
// --dom=auto reads.
func NeedsDOM(src []byte) bool {
	return strings.Contains(string(src), "@testing-library/svelte")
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
