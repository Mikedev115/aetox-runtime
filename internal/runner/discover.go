package runner

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/aetox/aetox-runtime/internal/protocol"
)

// testExts are the file kinds `aetox-rt test` runs.
var testExts = map[string]bool{
	".ts":  true,
	".mts": true,
	".js":  true,
	".mjs": true,
}

// Discover walks root for test files, skipping directories whose name starts
// with "." and node_modules, and returns them sorted by path in byte order.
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
			if strings.HasPrefix(name, ".") || name == "node_modules" {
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
}

// Test runs every file, one job at a time, over as few host processes as the
// budget allows. It is sequential on purpose: Slice 1 has no scheduler, and
// reporting --workers as if it did would be a lie.
func (r *Runner) Test(files []string) ([]TestResult, error) {
	out := make([]TestResult, 0, len(files))
	for _, f := range files {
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
		out = append(out, res)
		if term.Ev != "internal" {
			continue
		}
		fmt.Fprintf(r.opts.Stderr, "aetox-rt: %s: %s\n", f, term.Internal)
		if err := r.ensureHost(); err != nil {
			return out, fmt.Errorf("restart aetox-rtd: %v", err)
		}
	}
	return out, nil
}
