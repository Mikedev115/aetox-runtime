// Package nodesuite turns Node's own test suite into a compatibility
// instrument: it enumerates test/parallel, parses each test's "// Flags:"
// header, classifies what can be decided before anything runs, executes the
// survivors against one runtime, and reports the result.
//
// The semantics implemented here are those of Node's own tools/test.py, read
// from v22.23.2 rather than guessed. Line references are to that tag; the
// reasoning is in docs/notes/2026-12-10-T-node-suite.md.
//
//	enumeration  test/testpy/__init__.py:36   ^test-.*\.m?js$ over one directory
//	flags        test/testpy/__init__.py:35   first //\s+Flags: only, whitespace split
//	argv         test/testpy/__init__.py:59   [binary, flags..., abs test path]
//	cwd          tools/test.py:711            no cwd= is passed, so the child
//	                                          inherits the runner's directory,
//	                                          which is the Node checkout root
//	pass         tools/test.py:584            exit code 0, and not killed
//	env          tools/test.py:770-785        NODE_PATH and
//	                                          NODE_REPL_EXTERNAL_MODULE are
//	                                          removed, NODE_SKIP_FLAG_CHECK is
//	                                          set, so test/common does not
//	                                          re-validate the flags
package nodesuite

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
)

// Suite is a sparse checkout of a Node release, plus the facts the runner
// needs about it.
type Suite struct {
	Root       string // the Node checkout root; the child's working directory
	ParallelDir string // Root/test/parallel
	Version    string // "v22.23.2" when it can be read from git
}

// Test is one enumerated test file.
type Test struct {
	Name   string   // test-fs-read-stream.js
	Rel    string   // test/parallel/test-fs-read-stream.js (slash-separated)
	Abs    string   // absolute path
	Module string   // fs
	Flags  []string // from the // Flags: header, in order
	FlagsSet bool   // whether a // Flags: line was found at all
	// NodeTest is true when the file imports node:test, which decides whether
	// a runtime is invoked through its test subcommand (see Spec.NodeTestPrefix).
	NodeTest bool
}

// testNamePattern is Node's own filter (testpy/__init__.py:36). Node only
// enumerates .js and .mjs; .cjs is included here because it costs nothing and
// is what a re-target at v24+ will need. v22.23.2 has no .cjs in
// test/parallel, so the set is identical to Node's.
var testNamePattern = regexp.MustCompile(`^test-.*\.(c|m)?js$`)

// flagsPattern is testpy/__init__.py:35 verbatim. search semantics: the first
// match anywhere in the file wins, and the rest of that line is the flag list.
var flagsPattern = regexp.MustCompile(`//\s+Flags:(.*)`)

// OpenSuite validates a Node checkout and returns it.
func OpenSuite(root string) (*Suite, error) {
	abs, err := filepath.Abs(root)
	if err != nil {
		return nil, err
	}
	parallel := filepath.Join(abs, "test", "parallel")
	if st, err := os.Stat(parallel); err != nil || !st.IsDir() {
		return nil, fmt.Errorf("nodesuite: %s does not look like a Node checkout: no test/parallel", abs)
	}
	return &Suite{Root: abs, ParallelDir: parallel}, nil
}

// Enumerate lists test/parallel the way Node's own runner does: one
// directory, no recursion (Ls() in testpy/__init__.py:110 calls os.listdir).
func (s *Suite) Enumerate() ([]Test, error) {
	entries, err := os.ReadDir(s.ParallelDir)
	if err != nil {
		return nil, err
	}
	tests := make([]Test, 0, len(entries))
	for _, e := range entries {
		if e.IsDir() || !testNamePattern.MatchString(e.Name()) {
			continue
		}
		abs := filepath.Join(s.ParallelDir, e.Name())
		src, err := os.ReadFile(abs)
		if err != nil {
			return nil, fmt.Errorf("nodesuite: read %s: %w", e.Name(), err)
		}
		flags, found := parseFlags(src)
		tests = append(tests, Test{
			Name:     e.Name(),
			Rel:      "test/parallel/" + e.Name(),
			Abs:      abs,
			Module:   Module(e.Name()),
			Flags:    flags,
			FlagsSet: found,
			NodeTest: usesNodeTest(src),
		})
	}
	sort.Slice(tests, func(i, j int) bool { return tests[i].Name < tests[j].Name })
	return tests, nil
}

// parseFlags returns the argv words of the test's "// Flags:" header.
// Node takes the first match only and splits on whitespace; a flag value with
// a space in it cannot be expressed, and none in the suite is.
func parseFlags(src []byte) ([]string, bool) {
	m := flagsPattern.FindSubmatch(src)
	if m == nil {
		return nil, false
	}
	return strings.Fields(string(m[1])), true
}

// usesNodeTest is Deno's own detection, byte for byte
// (tests/node_compat/mod.rs:514).
func usesNodeTest(src []byte) bool {
	s := string(src)
	return strings.Contains(s, "'node:test'") || strings.Contains(s, "\"node:test\"")
}

// Module is the compatibility module a test belongs to: the token after
// "test-", so test-fs-read-stream.js -> fs and test-assert-deep.js -> assert.
// A name with no second dash (test-whatwg-url.js is a grouping name) keeps its
// whole token.
func Module(name string) string {
	base := strings.TrimSuffix(name, filepath.Ext(name))
	base = strings.TrimPrefix(base, "test-")
	if i := strings.IndexByte(base, '-'); i > 0 {
		return base[:i]
	}
	return base
}
