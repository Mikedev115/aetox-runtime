package runner

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// testExts are the file kinds `aetox-rt test` runs.
var testExts = map[string]bool{
	".ts":  true,
	".mts": true,
	".js":  true,
	".mjs": true,
}

// skipDirs are directory names Discover never walks into. They hold generated
// or installed code — a built dist/assets is .js files that look exactly like
// tests — and walking them made a run report 1139 files where the project had
// 581. A dot-prefixed directory is skipped as well, which is why .svelte-kit,
// .aetox-rt and .git are both listed here and covered by that rule.
var skipDirs = map[string]bool{
	"node_modules": true,
	"dist":         true,
	"build":        true,
	".svelte-kit":  true,
	".aetox-rt":    true,
	".git":         true,
}

// Discover walks root for test files, skipping skipDirs and any directory whose
// name starts with ".", and returns them sorted by path in byte order. The skip
// list governs the walk only: a file named on the command line is run whatever
// directory it lives in.
func Discover(root string) ([]string, error) {
	st, err := os.Stat(root)
	if err != nil {
		return nil, err
	}
	if !st.IsDir() {
		if !testExts[strings.ToLower(filepath.Ext(root))] {
			return nil, fmt.Errorf("%s is not a .ts/.mts/.js/.mjs file", root)
		}
		return []string{root}, nil
	}
	var files []string
	err = filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			if p == root {
				return nil
			}
			name := d.Name()
			if strings.HasPrefix(name, ".") || skipDirs[name] {
				return fs.SkipDir
			}
			return nil
		}
		if testExts[strings.ToLower(filepath.Ext(p))] {
			files = append(files, p)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	sort.Strings(files)
	return files, nil
}

// emitResult hands one finished file to Options.OnResult, when one is set.
func (r *Runner) emitResult(res TestResult) {
	if r.opts.OnResult != nil {
		r.opts.OnResult(res)
	}
}

// TestResult is one file's outcome.
type TestResult struct {
	File     string
	OK       bool
	MS       int64
	Code     string
	Reason   string
	Internal string
	// Loc is the source location the host put on the job's terminal event,
	// passed through unchanged so a refused form reports its file:line.
	Loc *protocol.Loc
	// Via names where the file ran when it is not simply the host: "browser"
	// for a file --dom=hybrid fell back to a page. Empty is the ordinary case
	// and stays out of the output.
	Via string
	// Skipped is how many tests the file skipped, when a shim that reports them
	// ran it. It is reported beside the pass and is not one: a file whose tests
	// were all skipped still ran and still passed.
	Skipped int
}

// testFile runs one file and folds the host's terminal event into a result.
func (r *Runner) testFile(f string) (TestResult, error) {
	term := r.Job(f, nil)
	res := TestResult{File: f, MS: term.MS}
	switch term.Ev {
	case "job.result":
		res.OK = term.OK
		if !term.OK {
			res.Code = "not-ok"
		}
	case "job.error":
		res.Code = term.Code
		res.Loc = term.Loc
		if res.Code == "" {
			res.Code = "error"
		}
	case "job.killed":
		res.Reason = term.Reason
		res.Code = "killed:" + term.Reason
	default:
		res.Code = "internal"
		res.Internal = term.Internal
	}
	if !res.OK && res.Code == "" {
		res.Code = "failed"
	}
	if term.Ev == "internal" {
		fmt.Fprintf(r.opts.Stderr, "aetox-rt: %s: %s\n", f, term.Internal)
		if err := r.ensureHost(); err != nil {
			return res, fmt.Errorf("restart aetox-rtd: %v", err)
		}
	}
	return res, nil
}

// Test runs every file. With --workers=N it drives N host processes at once,
// each with its own isolate, so one file's globals cannot reach another's; the
// results come back in the order Discover gave the files, whatever order they
// finished in. A single host is used when the count is 1.
func (r *Runner) Test(files []string) ([]TestResult, error) {
	n := r.opts.Workers
	if n < 1 {
		n = 1
	}
	if n > len(files) {
		n = len(files)
	}
	if n <= 1 {
		out := make([]TestResult, 0, len(files))
		for _, f := range files {
			res, err := r.testFile(f)
			r.emitResult(res)
			out = append(out, res)
			if err != nil {
				return out, err
			}
		}
		return out, nil
	}
	return r.testParallel(files, n)
}

// testParallel hands files to n runners from one queue. Each runner owns a host
// process, so the isolation is the operating system's, not a promise in a
// scheduler; the peak is the sum, because the hosts ran side by side.
func (r *Runner) testParallel(files []string, n int) ([]TestResult, error) {
	runners := make([]*Runner, n)
	runners[0] = r
	for i := 1; i < n; i++ {
		opts := r.opts
		opts.Workers = 1
		runners[i] = New(opts)
	}
	out := make([]TestResult, len(files))
	var (
		mu       sync.Mutex
		next     int
		firstErr error
		wg       sync.WaitGroup
	)
	wg.Add(n)
	for _, rn := range runners {
		go func(rn *Runner) {
			defer wg.Done()
			for {
				mu.Lock()
				if next >= len(files) || firstErr != nil {
					mu.Unlock()
					return
				}
				i := next
				next++
				mu.Unlock()
				res, err := rn.testFile(files[i])
				out[i] = res
				r.emitResult(res)
				if err != nil {
					mu.Lock()
					if firstErr == nil {
						firstErr = err
					}
					mu.Unlock()
					return
				}
			}
		}(rn)
	}
	wg.Wait()
	for i := 1; i < n; i++ {
		runners[i].Close()
		r.peak += runners[i].peak
		r.hosts++
	}
	return out, firstErr
}
