package bundle

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// TestEntry writes the module a test run bundles when the project named setup
// files: those imports first, in the order vitest runs them, then the test file
// itself. Import order is execution order in an ESM graph, which is what makes
// this the same sequence vitest runs. A project with none is bundled as it
// stands, so nothing changes for a suite that never asked.
//
// The file is the caller's to read and esbuild's to read back, so it is named
// after this call and not after seq: a --workers run gives every worker its own
// suite and its own page, both counting from 1, and one worker's wrapper
// replacing another's between the write and the build is a build of the wrong
// test file with nothing to show for it.
//
// The test API's globals are not set here: a library that registers its cleanup
// against a global afterEach asks while it loads, and a module in this graph
// cannot be sure it runs before the test's own imports. The driver sets them
// before it imports anything, which is the one place the order is fixed.
func TestEntry(root, dir, test string, setup []string, seq int) (string, error) {
	if len(setup) == 0 {
		return test, nil
	}
	var b strings.Builder
	for _, f := range setup {
		p := f
		if !filepath.IsAbs(p) {
			p = filepath.Join(root, p)
		}
		fmt.Fprintf(&b, "import %q\n", filepath.ToSlash(p))
	}
	fmt.Fprintf(&b, "import %q\n", filepath.ToSlash(test))
	call := buildSeq.Add(1)
	out := filepath.Join(dir, fmt.Sprintf("entry-%d-%d-%d.mjs", seq, os.Getpid(), call))
	if err := os.WriteFile(out, []byte(b.String()), 0o644); err != nil {
		return "", err
	}
	if call%64 == 0 {
		// A suite writes one of these a file and reads each once, so what is left
		// is only the run that wrote it: an hour is many runs' worth of margin.
		sweepScratch(dir, "entry-", ".mjs", time.Hour)
	}
	return out, nil
}
