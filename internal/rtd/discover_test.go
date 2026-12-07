package rtd

import (
	"os"
	"path/filepath"
	"testing"
)

// TestDiscoverInFindsHostBeside is the layout a release archive unpacks to: two
// files in one directory, no target/release anywhere.
func TestDiscoverInFindsHostBeside(t *testing.T) {
	dir := t.TempDir()
	host := filepath.Join(dir, hostBin)
	if err := os.WriteFile(host, []byte("host"), 0o755); err != nil {
		t.Fatal(err)
	}
	if got := discoverIn([]string{dir}); got != host {
		t.Fatalf("discoverIn = %q, want %q", got, host)
	}
}

// TestDiscoverInFindsBuildTree keeps the build tree working: the host cargo
// writes under target/release, found from a directory below the root.
func TestDiscoverInFindsBuildTree(t *testing.T) {
	root := t.TempDir()
	host := filepath.Join(root, "target", "release", hostBin)
	if err := os.MkdirAll(filepath.Dir(host), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(host, []byte("host"), 0o755); err != nil {
		t.Fatal(err)
	}
	below := filepath.Join(root, "fixtures", "pkg")
	if err := os.MkdirAll(below, 0o755); err != nil {
		t.Fatal(err)
	}
	if got := discoverIn([]string{below}); got != host {
		t.Fatalf("discoverIn = %q, want %q", got, host)
	}
}

// TestDiscoverInPrefersBeside: when a directory has both, the host beside it
// wins — that is the one the archive put there.
func TestDiscoverInPrefersBeside(t *testing.T) {
	root := t.TempDir()
	beside := filepath.Join(root, hostBin)
	if err := os.WriteFile(beside, []byte("beside"), 0o755); err != nil {
		t.Fatal(err)
	}
	built := filepath.Join(root, "target", "release", hostBin)
	if err := os.MkdirAll(filepath.Dir(built), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(built, []byte("built"), 0o755); err != nil {
		t.Fatal(err)
	}
	if got := discoverIn([]string{root}); got != beside {
		t.Fatalf("discoverIn = %q, want %q", got, beside)
	}
}

// TestDiscoverInEmpty says nothing is found rather than guessing: the caller
// turns this into ErrNotBuilt, which names the two ways to fix it.
func TestDiscoverInEmpty(t *testing.T) {
	if got := discoverIn([]string{t.TempDir()}); got != "" {
		t.Fatalf("discoverIn = %q, want no answer", got)
	}
}

// TestDiscoverEnvWins pins AETOX_RTD over both layouts: it is the escape hatch
// for a machine that keeps the host somewhere else, so it must not be a hint.
func TestDiscoverEnvWins(t *testing.T) {
	dir := t.TempDir()
	host := filepath.Join(dir, hostBin)
	if err := os.WriteFile(host, []byte("host"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AETOX_RTD", host)
	got, err := Discover()
	if err != nil {
		t.Fatal(err)
	}
	if got != host {
		t.Fatalf("Discover = %q, want %q", got, host)
	}
}
