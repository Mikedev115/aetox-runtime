package nodesuite

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"regexp"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// Status values a row can carry.
const (
	StatusPass    = "pass"
	StatusFail    = "fail"
	StatusTimeout = "timeout"
	StatusSkip    = "skip"  // excluded before running, see Class
	StatusError   = "error" // the runtime could not be started at all
)

// Row is one test's outcome on one runtime, one JSONL line.
type Row struct {
	Runtime string `json:"runtime"`
	Test    string `json:"test"`
	Module  string `json:"module"`
	Status  string `json:"status"`
	Class   string `json:"class,omitempty"`
	Reason  string `json:"reason,omitempty"`
	MS      int64  `json:"ms"`
	Exit    int    `json:"exit"`
	Stderr  string `json:"stderr,omitempty"` // first non-empty stderr line
	Stdout  string `json:"stdout,omitempty"` // first non-empty stdout line
	Code    string `json:"code,omitempty"`   // ERR_* / XxxError found in the output
	Detail  string `json:"detail,omitempty"` // the line clusters are built from
}

// RunConfig is one runtime's run over an already-decided included set.
type RunConfig struct {
	Spec        Spec
	Suite       *Suite
	Tests       []Test // the included set, already filtered
	Excluded    []Row  // rows for tests that did not make the included set
	Concurrency int
	Timeout     time.Duration
	Env         []string // extra KEY=VALUE on top of the cleaned environment
	Logf        func(format string, args ...any)
}

// Run executes every test in cfg.Tests and returns one row per test, in suite
// order, excluded ones first (as their own rows) so the JSONL is complete.
func Run(ctx context.Context, cfg RunConfig) []Row {
	if cfg.Concurrency < 1 {
		cfg.Concurrency = 1
	}
	if cfg.Timeout <= 0 {
		cfg.Timeout = 60 * time.Second
	}
	if cfg.Logf == nil {
		cfg.Logf = func(string, ...any) {}
	}

	rows := make([]Row, len(cfg.Tests))
	var done atomic.Int64
	var wg sync.WaitGroup
	// slots stands in for Node's worker threads: TEST_THREAD_ID names the slot,
	// and test/common/tmpdir.js:41 keys the test's temp directory off it. Two
	// tests that share a slot run one after the other, never at the same time.
	slots := make(chan int, cfg.Concurrency)
	for i := 0; i < cfg.Concurrency; i++ {
		slots <- i
	}

	for i := range cfg.Tests {
		i := i
		wg.Add(1)
		slot := <-slots
		go func() {
			defer wg.Done()
			defer func() { slots <- slot }()
			rows[i] = runOne(ctx, cfg, &cfg.Tests[i], slot)
			n := done.Add(1)
			if n%100 == 0 {
				cfg.Logf("%s: %d/%d done", cfg.Spec.Name, n, len(cfg.Tests))
			}
		}()
	}
	wg.Wait()

	out := make([]Row, 0, len(cfg.Excluded)+len(rows))
	out = append(out, cfg.Excluded...)
	out = append(out, rows...)
	return out
}

// runOne runs a single test and turns the process result into a Row.
func runOne(parent context.Context, cfg RunConfig, t *Test, slot int) Row {
	argv := cfg.Spec.Argv(t)
	row := Row{
		Runtime: cfg.Spec.Name,
		Test:    t.Name,
		Module:  t.Module,
		Exit:    -1,
	}
	// Labelled before the run, not after: a CLI flag gap is a different fact
	// from a compatibility gap, and the report has to be able to separate them
	// without re-reading stderr.
	if miss := cfg.Spec.MissingFlag(t.Flags); miss != "" {
		row.Class = ClassFlagUnsupported
		row.Reason = cfg.Spec.Name + " does not accept // Flags: " + miss
	}

	ctx, cancel := context.WithTimeout(parent, cfg.Timeout)
	defer cancel()

	// Output goes to temp files, not to pipes, exactly as Node's own runner does
	// it (tools/test.py:763-764 mkstemp for each stream). A pipe would keep the
	// test's stdout open for as long as any grandchild it spawned holds it, and
	// cmd.Wait would then block on a test that has already finished.
	outFile, err := os.CreateTemp("", "nodesuite-out-*")
	if err != nil {
		row.Status = StatusError
		row.Detail = err.Error()
		return row
	}
	defer os.Remove(outFile.Name())
	errFile, err := os.CreateTemp("", "nodesuite-err-*")
	if err != nil {
		outFile.Close()
		row.Status = StatusError
		row.Detail = err.Error()
		return row
	}
	defer os.Remove(errFile.Name())

	cmd := exec.CommandContext(ctx, argv[0], argv[1:]...)
	cmd.Dir = cfg.Suite.Root // Node's own runner passes no cwd (tools/test.py:711)
	cmd.Env = cleanEnv(cfg.Env, slot)
	cmd.Stdout = outFile
	cmd.Stderr = errFile
	cmd.Cancel = func() error { return killTree(cmd) }
	cmd.WaitDelay = 5 * time.Second

	start := time.Now()
	err = cmd.Run()
	row.MS = time.Since(start).Milliseconds()
	outFile.Close()
	errFile.Close()
	stdout := headOf(outFile.Name())
	stderr := headOf(errFile.Name())

	if ctx.Err() == context.DeadlineExceeded {
		row.Status = StatusTimeout
		if err != nil {
			row.Exit = exitCodeOf(err)
		}
		fillOutput(&row, stderr, stdout)
		return row
	}
	if err != nil {
		row.Exit = exitCodeOf(err)
		if row.Exit == -1 {
			// Not a process exit: the runtime could not be started at all.
			row.Status = StatusError
			fillOutput(&row, stderr, stdout)
			if row.Detail == "" {
				row.Detail = truncate(err.Error(), 400)
			}
			return row
		}
	} else {
		row.Exit = 0
	}
	fillOutput(&row, stderr, stdout)
	if row.Exit == 0 {
		row.Status = StatusPass
	} else {
		row.Status = StatusFail
	}
	return row
}

// fillOutput keeps the first useful line of each stream and derives the
// cluster fields from them.
func fillOutput(row *Row, stderr, stdout string) {
	row.Stderr = firstLine(stderr)
	row.Stdout = firstLine(stdout)
	row.Detail = firstErrorLine(stderr)
	if row.Detail == "" {
		row.Detail = eventError(stdout)
	}
	if row.Detail == "" {
		row.Detail = row.Stdout
	}
	row.Code = errorCode(row.Detail, stderr, stdout)
}

// errorLineRe matches the line a failure is named on. A runtime that prints a
// code frame before the error (Bun does) would otherwise cluster by a fragment
// of the test's own source -- "360 |   }", 2,443 times.
var errorLineRe = regexp.MustCompile(`(?i)^\s*(?:uncaught\s+)?(?:[a-z_.$0-9]*(?:error|exception)|error)\b`)

// firstErrorLine is the first line that names a failure, falling back to the
// first non-empty line when the output names none.
func firstErrorLine(s string) string {
	fallback := ""
	for _, line := range strings.Split(s, "\n") {
		t := strings.TrimSpace(line)
		if t == "" {
			continue
		}
		if fallback == "" {
			fallback = truncate(t, 400)
		}
		if errorLineRe.MatchString(line) {
			return truncate(t, 400)
		}
	}
	return fallback
}

func firstLine(s string) string {
	for _, line := range strings.Split(s, "\n") {
		t := strings.TrimSpace(line)
		if len(t) > 0 {
			return truncate(t, 400)
		}
	}
	return ""
}

func truncate(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n] + "…"
}

// cleanEnv is the environment Node's runner gives a test: the runner's own,
// minus the three variables tools/test.py removes, plus the flag-check opt-out
// that stops test/common from re-validating the // Flags: header.
// (tools/test.py:73 pops NODE_OPTIONS; :770-785 removes the other two.)
func cleanEnv(extra []string, slot int) []string {
	drop := map[string]bool{
		"NODE_OPTIONS":              true,
		"NODE_PATH":                 true,
		"NODE_REPL_EXTERNAL_MODULE": true,
	}
	env := make([]string, 0, len(os.Environ())+len(extra)+1)
	for _, kv := range os.Environ() {
		name, _, _ := cut(kv, "=")
		if drop[name] {
			continue
		}
		env = append(env, kv)
	}
	env = append(env, "NODE_SKIP_FLAG_CHECK=true")
	// NODE_TEST_KNOWN_GLOBALS=0 switches off test/common/index.js's leakedGlobals()
	// check, which fires at exit when globalThis holds anything Node's snapshot did
	// not. Every alternative runtime adds globals of its own, so with the check on
	// the whole suite fails for a reason that has nothing to do with the API being
	// tested. Deno's compat runner sets exactly this (tests/node_compat/mod.rs,
	// debugging_command_text: "NODE_TEST_KNOWN_GLOBALS=0 NODE_SKIP_FLAG_CHECK=1").
	env = append(env, "NODE_TEST_KNOWN_GLOBALS=0")
	// TEST_PARALLEL=1 is what tools/test.py:608 passes for the parallel section;
	// it makes common.PORT throw instead of handing two concurrent tests the
	// same fixed port (test/common/index.js:995).
	env = append(env, "TEST_PARALLEL=1")
	env = append(env, fmt.Sprintf("TEST_THREAD_ID=%d", slot))
	return append(env, extra...)
}

func cut(s, sep string) (before, after string, found bool) {
	if i := indexOf(s, sep); i >= 0 {
		return s[:i], s[i+len(sep):], true
	}
	return s, "", false
}

func indexOf(s, sub string) int {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return i
		}
	}
	return -1
}

// exitCodeOf extracts the process exit status; -1 when there was none.
func exitCodeOf(err error) int {
	var ee *exec.ExitError
	if asExitError(err, &ee) {
		return ee.ExitCode()
	}
	return -1
}

func asExitError(err error, target **exec.ExitError) bool {
	for err != nil {
		if ee, ok := err.(*exec.ExitError); ok {
			*target = ee
			return true
		}
		u, ok := err.(interface{ Unwrap() error })
		if !ok {
			return false
		}
		err = u.Unwrap()
	}
	return false
}

// killTree kills the test and anything it spawned. A Node test that hangs has
// usually spawned a child, and on Windows the parent's death does not take the
// child with it -- Node's own runner does the same thing with
// taskkill /T /F (tools/test.py:666).
func killTree(cmd *exec.Cmd) error {
	if cmd.Process == nil {
		return nil
	}
	if runtime.GOOS == "windows" {
		kill := exec.Command("taskkill", "/T", "/F", "/PID", fmt.Sprint(cmd.Process.Pid))
		_ = kill.Run()
		return cmd.Process.Kill()
	}
	return cmd.Process.Kill()
}

// headOf reads the head and, for a long stream, the tail of a captured
// stream. A Node test may print tens of megabytes; the first line is what the
// report needs, and the last lines are what tells a timeout apart from an
// assertion that happened early.
func headOf(path string) string {
	const window = 64 << 10
	f, err := os.Open(path)
	if err != nil {
		return ""
	}
	defer f.Close()
	head := make([]byte, window)
	n, _ := io.ReadFull(f, head)
	head = head[:n]
	if n < window {
		return string(head)
	}
	st, err := f.Stat()
	if err != nil || st.Size() <= window {
		return string(head)
	}
	tail := make([]byte, window/2)
	if _, err := f.ReadAt(tail, st.Size()-int64(len(tail))); err != nil {
		return string(head)
	}
	return string(head) + "\n…\n" + string(tail)
}
