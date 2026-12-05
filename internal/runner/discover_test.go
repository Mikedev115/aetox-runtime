package runner

import (
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

// TestDiscover checks the walk rules a test run depends on: the four
// extensions only, sorted in byte order, and .dirs and node_modules skipped.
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

	got, err := Discover(root)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{
		filepath.Join(root, "a.ts"),
		filepath.Join(root, "b.ts"),
		filepath.Join(root, "c.mts"),
		filepath.Join(root, "d.js"),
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
