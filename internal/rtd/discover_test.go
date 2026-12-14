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

// TestHostDirOfFollowsSymlink pins the macOS archive's layout: what a person
// runs is a symlink at the archive root, and the host sits beside the real
// binary inside Aetox Runtime.app/Contents/MacOS. Looking beside the link
// would find nothing, so the bundle would unpack with a CLI that cannot start.
func TestHostDirOfFollowsSymlink(t *testing.T) {
	root := t.TempDir()
	mac := filepath.Join(root, "Aetox Runtime.app", "Contents", "MacOS")
	if err := os.MkdirAll(mac, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(mac, "aetox-rt"), []byte("cli"), 0o755); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(root, "aetox-rt")
	if err := os.Symlink(filepath.Join("Aetox Runtime.app", "Contents", "MacOS", "aetox-rt"), link); err != nil {
		t.Skipf("symlinks are not available here: %v", err)
	}
	// The answer is a resolved path, so the expectation is too: on Windows
	// t.TempDir() can hand back an 8.3 short name (NRITRO~1) that
	// EvalSymlinks expands to the long one.
	want, err := filepath.EvalSymlinks(mac)
	if err != nil {
		t.Fatal(err)
	}
	if got := hostDirOf(link); got != want {
		t.Fatalf("hostDirOf = %q, want %q", got, want)
	}
}
