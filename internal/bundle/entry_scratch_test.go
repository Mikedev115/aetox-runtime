package bundle

import (
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

// The three shapes a caller uses, each with the property that the file it is
// handed back holds that build and no other. All three are silent when they
// break: nothing errors, and the test that runs is a different file's.

// scratchFixture is fixtures/entry-scratch, from the repository root.
func scratchFixture(t *testing.T) string {
	t.Helper()
	root, err := filepath.Abs(filepath.Join("..", "..", "fixtures", "entry-scratch"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(root); err != nil {
		t.Fatalf("fixture: %v", err)
	}
	return root
}

// readMarker reads the bundle a build returned and answers whether it holds the
// marker of the entry it was built from, and which markers it holds instead.
func readMarker(t *testing.T, path, want string, others []string) {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Errorf("%s: %v", path, err)
		return
	}
	if len(data) == 0 {
		t.Errorf("%s is empty: the build returned a file it had not written yet", path)
		return
	}
	if !strings.Contains(string(data), want) {
		var found []string
		for _, o := range others {
			if o != want && strings.Contains(string(data), o) {
				found = append(found, o)
			}
		}
		if len(found) > 0 {
			t.Errorf("%s holds %s, not %s: the path was reused by another build", filepath.Base(path), strings.Join(found, ","), want)
			return
		}
		t.Errorf("%s does not hold %s", filepath.Base(path), want)
	}
}

// TestBuildEntryOneFilePerBuild is the suite's own call shape: several workers
// build at once and every one of them was given the same outFile
// (internal/tests/tests.go builds each file into "<root>/.aetox-rt/tmp/tests/
// bundle.mjs", one path for every worker). Each build has to come back with a
// file of its own, because the caller reads it the moment the build returns.
func TestBuildEntryOneFilePerBuild(t *testing.T) {
	root := scratchFixture(t)
	out := filepath.Join(t.TempDir(), "bundle.mjs")
	entries := []string{"one.test.ts", "two.test.ts", "three.test.ts", "four.test.ts"}
	marks := []string{"ENTRY-ONE", "ENTRY-TWO", "ENTRY-THREE", "ENTRY-FOUR"}

	paths := make([]string, len(entries))
	var wg sync.WaitGroup
	for i, e := range entries {
		wg.Add(1)
		go func(i int, e string) {
			defer wg.Done()
			p, err := BuildEntry(Options{Root: root, Store: root}, filepath.Join(root, e), out)
			if err != nil {
				t.Errorf("%s: %v", e, err)
				return
			}
			paths[i] = p
		}(i, e)
	}
	wg.Wait()
	if t.Failed() {
		return
	}

	owner := map[string]string{}
	for i, p := range paths {
		if prev, dup := owner[p]; dup {
			t.Errorf("%s and %s were handed the same file %s", prev, entries[i], filepath.Base(p))
		}
		owner[p] = entries[i]
		readMarker(t, p, marks[i], marks)
	}
}

// TestBuildEntriesKeepsOutputNamesApart is the batch's call shape across
// chunks: internal/tests/main.go builds the suite in chunks of 64 into one
// outDir, and esbuild lays several entries out relative to their common base,
// which moves with the chunk. A project with no setup files passes its test
// files as entries, so a/dup.test.ts and b/dup.test.ts both come out as
// dup.test.mjs and the second chunk replaces the first file's bundle.
func TestBuildEntriesKeepsOutputNamesApart(t *testing.T) {
	root := scratchFixture(t)
	out := filepath.Join(t.TempDir(), "batch")

	a, err := BuildEntries(Options{Root: root, Store: root}, []string{filepath.Join(root, "a", "dup.test.ts")}, out)
	if err != nil {
		t.Fatalf("first chunk: %v", err)
	}
	b, err := BuildEntries(Options{Root: root, Store: root}, []string{filepath.Join(root, "b", "dup.test.ts")}, out)
	if err != nil {
		t.Fatalf("second chunk: %v", err)
	}
	pa, pb := a[filepath.Join(root, "a", "dup.test.ts")], b[filepath.Join(root, "b", "dup.test.ts")]
	if pa == "" || pb == "" {
		t.Fatalf("a chunk reported no output: %q %q", pa, pb)
	}
	if pa == pb {
		t.Fatalf("both chunks were written to %s: the second replaced the first file's bundle", filepath.Base(pa))
	}
	readMarker(t, pa, "DUP-A", []string{"DUP-A", "DUP-B"})
	readMarker(t, pb, "DUP-B", []string{"DUP-A", "DUP-B"})
}

// TestTestEntryOneWrapperPerCall is the same collision one layer up: the
// wrapper module is written per call and esbuild reads it back, and every
// worker's counter starts at 1.
func TestTestEntryOneWrapperPerCall(t *testing.T) {
	root := scratchFixture(t)
	dir := t.TempDir()
	a, err := TestEntry(root, dir, filepath.Join(root, "one.test.ts"), []string{"setup.ts"}, 1)
	if err != nil {
		t.Fatal(err)
	}
	b, err := TestEntry(root, dir, filepath.Join(root, "two.test.ts"), []string{"setup.ts"}, 1)
	if err != nil {
		t.Fatal(err)
	}
	if a == b {
		t.Fatalf("two entries were written to %s: one worker's wrapper replaces another's", filepath.Base(a))
	}
	first, err := os.ReadFile(a)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(first), "one.test.ts") {
		t.Fatalf("%s no longer imports the test it was written for: %q", filepath.Base(a), string(first))
	}
}
