package runner

import (
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

// TestDiscover checks the walk rules a test run depends on: the four
// extensions only, sorted in byte order, and build output, installed packages
// and dot-directories skipped at every depth.
func TestDiscover(t *testing.T) {
	root := t.TempDir()
	write := func(rel string) {
		p := filepath.Join(root, filepath.FromSlash(rel))
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("// x\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("b.ts")
	write("a.ts")
	write("c.mts")
	write("d.js")
	write("e.mjs")
	write("notes.txt")
	write("node_modules/skip.ts")
	write(".hidden/skip.ts")
	write("sub/z.ts")
	// Build output and generated trees: 553 built .js files under dist/assets
	// were counted as tests once, which is the bug this pins.
	write("dist/assets/bundle.js")
	write("dist/index.js")
	write("build/out.js")
	write(".svelte-kit/generated/server.js")
	write(".aetox-rt/tmp/tests-batch/entry.js")
	write(".git/hooks/pre-commit.js")
	// The same names nested deeper are skipped too, and a file whose name
	// merely contains a skipped name is still a test.
	write("sub/dist/nested.js")
	write("sub/build/nested.mjs")
	write("dist.spec.ts")

	got, err := Discover(root)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{
		filepath.Join(root, "a.ts"),
		filepath.Join(root, "b.ts"),
		filepath.Join(root, "c.mts"),
		filepath.Join(root, "d.js"),
		filepath.Join(root, "dist.spec.ts"),
		filepath.Join(root, "e.mjs"),
		filepath.Join(root, "sub", "z.ts"),
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("Discover =\n%v\nwant\n%v", got, want)
	}
}

// TestDiscoverSingleFile keeps `test one.ts` working.
func TestDiscoverSingleFile(t *testing.T) {
	p := filepath.Join(t.TempDir(), "one.ts")
	if err := os.WriteFile(p, []byte("// x\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	got, err := Discover(p)
	if err != nil || len(got) != 1 || got[0] != p {
		t.Fatalf("Discover(%q) = %v, %v", p, got, err)
	}
}

// TestDiscoverNamedFileInSkippedDir keeps `test dist/one.js` working: the skip
// list is a rule for the walk, not for a file the caller named.
func TestDiscoverNamedFileInSkippedDir(t *testing.T) {
	p := filepath.Join(t.TempDir(), "dist", "one.js")
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte("// x\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	got, err := Discover(p)
	if err != nil || len(got) != 1 || got[0] != p {
		t.Fatalf("Discover(%q) = %v, %v", p, got, err)
	}
}

// TestDiscoverFrontend checks the walk on the real project this runtime is
// measured against. The defect it pins: dist/assets (203 built .js files on
// this tree) and any build directory were walked as tests — 1142 files found
// where the tree holds 939. The run's own 581 is not Discover's number: that
// run filtered the output to *.test.ts, and that count moves whenever a test
// is added to mike's frontend, so a drift is reported and skipped rather than
// failed from this repo. The path only exists on mike's Windows box, so
// elsewhere the test skips.
func TestDiscoverFrontend(t *testing.T) {
	const root = `D:\Aetox\Aetox\desktop\frontend`
	if _, err := os.Stat(root); err != nil {
		t.Skipf("%s is not on this machine: %v", root, err)
	}
	got, err := Discover(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range got {
		rel, err := filepath.Rel(root, f)
		if err != nil {
			t.Fatal(err)
		}
		for _, seg := range strings.Split(rel, string(filepath.Separator)) {
			if skipDirs[seg] || (seg != "." && seg != ".." && strings.HasPrefix(seg, ".")) {
				t.Fatalf("Discover(%s) returned build output %s", root, f)
			}
		}
	}
	var tests []string
	for _, f := range got {
		if strings.HasSuffix(f, ".test.ts") {
			tests = append(tests, f)
		}
	}
	t.Logf("Discover = %d files, of which *.test.ts = %d", len(got), len(tests))
	const recorded = 581
	if len(tests) != recorded {
		t.Skipf("frontend holds %d *.test.ts files; the 2026-12-12 record was %d, so the tree has drifted and the pinned number is not this repo's to assert", len(tests), recorded)
	}
}
