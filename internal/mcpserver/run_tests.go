package mcpserver

// run_tests: a whole test directory in one call, answered as one object. The
// files come from runner.Discover and run through one tests.Suite — one host for
// the whole call, so the session pays V8's startup once and every file still
// gets a fresh isolate (docs/A1-TOOL-CONTRACT.md §6).

import (
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/aetox/aetox-runtime/internal/protocol"
	"github.com/aetox/aetox-runtime/internal/rtd"
	"github.com/aetox/aetox-runtime/internal/runner"
	"github.com/aetox/aetox-runtime/internal/tests"
)

// runTestsArgs is §6's run_tests.
type runTestsArgs struct {
	Dir       string   `json:"dir"`
	Include   string   `json:"include"`
	TimeoutMS int      `json:"timeout_ms"`
	AllowFS   []string `json:"allow_fs"`
	AllowNet  []string `json:"allow_net"`
	AllowEnv  []string `json:"allow_env"`
}

// testOutcome is one file's place in the digest, before it becomes lines.
type testOutcome struct {
	file string
	rep  tests.Report
	err  error
}

// runTests discovers, runs and folds a directory of test files into one result.
// A call that cannot run is ok:false with a failure, never a protocol error.
func (s *Server) runTests(a runTestsArgs) (*ToolResult, error) {
	start := time.Now()
	if a.TimeoutMS <= 0 {
		a.TimeoutMS = 120000
	}
	root := s.projectRoot()
	dir := resolvePath(root, a.Dir)
	res := &ToolResult{Lane: laneIsolate}

	// The session's --allow-fs is the ceiling. A test file's own imports reach
	// the whole directory, so the directory is what the grant has to cover.
	if fail := s.grantsFail(dir, a.AllowFS); fail != nil {
		return s.refused(res, start, dir, fail), nil
	}

	files, err := runner.Discover(dir)
	if err != nil {
		return s.refused(res, start, dir, &Failure{Code: "invalid-arguments", Message: err.Error()}), nil
	}
	if a.Include != "" {
		kept := make([]string, 0, len(files))
		for _, f := range files {
			if ok, _ := filepath.Match(a.Include, filepath.Base(f)); ok {
				kept = append(kept, f)
			}
		}
		files = kept
	}
	if len(files) == 0 {
		return s.refused(res, start, dir, &Failure{
			Code:    "no-tests",
			Message: fmt.Sprintf("no .ts/.mts/.js/.mjs files in %s", relTo(root, dir)),
		}), nil
	}

	rtdPath := s.opts.RtdPath
	if rtdPath == "" {
		if p, derr := rtd.Discover(); derr == nil {
			rtdPath = p
		}
	}
	// One suite, one host, for the whole call: hosts=1 (§6). Each file keeps its
	// own isolate, so a global one file writes cannot reach the next — and that
	// needs a host that does not hold a realm between jobs. The environment is
	// where the host reads its default, and the front door sets it to keep one
	// for `mcp`; under a kept realm the second file's job finds the driver module
	// already imported and prints nothing. Cleared for the call, restored after
	// it: a session serves one job at a time (§5.2).
	restoreRealm := clearRealmDefault()
	suite, serr := tests.NewSuite(rtdPath, dir, time.Duration(a.TimeoutMS)*time.Millisecond)
	if serr != nil {
		// A bad AETOX_TEST_GRANT is the session's configuration, not one
		// file's failure: the call is refused before a host is started.
		restoreRealm()
		return s.refused(res, start, dir, &Failure{Code: "invalid-arguments", Message: serr.Error()}), nil
	}
	outcomes := make([]testOutcome, 0, len(files))
	for _, f := range files {
		rep, rerr := suite.RunFile(f)
		outcomes = append(outcomes, testOutcome{file: f, rep: rep, err: rerr})
	}
	suite.Close()
	restoreRealm()
	// Read after Close: that is where the host's last RSS sample is folded in.
	hosts := suite.Hosts()
	res.RSSPeak = suite.PeakRSSMB()

	passed, failed := 0, 0
	var fails []digestFailure
	for _, o := range outcomes {
		name := relTo(root, o.file)
		switch {
		case o.err != nil:
			failed++
			fails = append(fails, digestFailure{Name: name, Message: o.err.Error(), Loc: locIn(o.err.Error(), dir)})
		case o.rep.LoadError != "":
			// A file that could not load, or that the host killed for running
			// long, is one failure: the message says which ("killed (timeout)"),
			// and the next file still runs.
			failed++
			fails = append(fails, digestFailure{Name: name, Message: o.rep.LoadError, Loc: locIn(o.rep.LoadError, dir)})
		case o.rep.Failed > 0:
			failed += o.rep.Failed
			for _, tf := range o.rep.Failures {
				fails = append(fails, digestFailure{Name: name + ": " + tf.Name, Message: tf.Message, Loc: failureLoc(dir, tf)})
			}
		case o.rep.Passed > 0:
			passed += o.rep.Passed
		default:
			// A file with no test in it is one unit that passed: a plain module
			// that ran and did not throw.
			passed++
		}
	}

	res.OK = failed == 0
	res.MS = time.Since(start).Milliseconds()
	if !res.OK {
		res.Failure = &Failure{
			Code:    "tests-failed",
			Message: fmt.Sprintf("%d failed in %s", failed, relTo(root, dir)),
			Loc:     firstLoc(fails),
		}
	}
	res.Digest = buildDigest(digestSpec{
		Summary:  fmt.Sprintf("%d passed, %d failed (%s, %d ms)", passed, failed, hostCount(hosts), res.MS),
		Failures: fails,
		Base:     dir,
	})
	return res, nil
}

// hostCount is "1 host" / "3 hosts": the header says how many host processes
// the call paid for, so a model can tell one host from a restart.
func hostCount(n int) string {
	if n == 1 {
		return "1 host"
	}
	return fmt.Sprintf("%d hosts", n)
}

// failureLoc is where a failing test threw, when the shim named it. The path a
// stack carries is resolved the way the digest reads it — under the test
// directory first, then as the process wrote it — and a place that is not on
// disk is no place: nil, so the digest shows no window rather than a wrong one.
func failureLoc(dir string, f tests.Failure) *protocol.Loc {
	if f.Line <= 0 || f.File == "" {
		return nil
	}
	if filepath.IsAbs(f.File) {
		if st, err := os.Stat(f.File); err == nil && !st.IsDir() {
			return &protocol.Loc{File: f.File, Line: f.Line}
		}
		return nil
	}
	if st, err := os.Stat(filepath.Join(dir, f.File)); err == nil && !st.IsDir() {
		return &protocol.Loc{File: f.File, Line: f.Line}
	}
	if st, err := os.Stat(f.File); err == nil && !st.IsDir() {
		if abs, aerr := filepath.Abs(f.File); aerr == nil {
			return &protocol.Loc{File: abs, Line: f.Line}
		}
	}
	return nil
}

// refused answers a call that could not run at all: the counts are zero and the
// reason is the failure, in the same shape a failed run has.
func (s *Server) refused(res *ToolResult, start time.Time, dir string, fail *Failure) *ToolResult {
	res.OK = false
	res.MS = time.Since(start).Milliseconds()
	res.Failure = fail
	res.Digest = buildDigest(digestSpec{
		Summary:  "0 passed, 0 failed",
		Failures: []digestFailure{{Name: "call", Message: fail.Message, Loc: fail.Loc}},
		Base:     dir,
	})
	return res
}

// firstLoc is the place the first failure with one names, for the result's own
// failure.loc; nil when no failure names a file.
func firstLoc(fails []digestFailure) *protocol.Loc {
	for _, f := range fails {
		if f.Loc != nil {
			return f.Loc
		}
	}
	return nil
}

// dirExists is a small guard the tools share: a directory that is not there is
// an argument the caller can fix, not a crashed server.
func dirExists(p string) bool {
	st, err := os.Stat(p)
	return err == nil && st.IsDir()
}

// clearRealmDefault asks the host a test suite starts for a fresh realm per job,
// whatever this process's environment says, and hands back the undo.
func clearRealmDefault() func() {
	old, had := os.LookupEnv("AETOX_STATEFUL")
	if err := os.Setenv("AETOX_STATEFUL", "0"); err != nil {
		return func() {}
	}
	return func() {
		if had {
			_ = os.Setenv("AETOX_STATEFUL", old)
			return
		}
		_ = os.Unsetenv("AETOX_STATEFUL")
	}
}
