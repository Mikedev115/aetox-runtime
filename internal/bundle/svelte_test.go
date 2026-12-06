package bundle

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aetox/aetox-runtime/internal/rtd"
)

// TestTransformCompilesSvelte proves the whole path a build depends on: the
// driver runs in the aetox-rtd host, svelte/compiler comes from the project's
// store, and the JavaScript that comes back is a client component that imports
// the runtime's internals.
func TestTransformCompilesSvelte(t *testing.T) {
	root, err := filepath.Abs(filepath.Join("..", ".."))
	if err != nil {
		t.Fatal(err)
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		t.Skipf("no host binary: %v", err)
	}
	src, err := os.ReadFile(filepath.Join(root, "fixtures", "svelte", "10-state-derived.svelte"))
	if err != nil {
		t.Fatal(err)
	}

	out, err := Transform(rtdPath, root, root, []SvelteSource{{
		File:   "fixtures/svelte/10-state-derived.svelte",
		Source: string(src),
	}})
	if err != nil {
		t.Fatalf("Transform: %v", err)
	}
	if len(out) != 1 {
		t.Fatalf("want 1 result, got %d", len(out))
	}
	if out[0].Err != "" {
		t.Fatalf("compile error: %s", out[0].Err)
	}
	if !strings.Contains(out[0].Code, "svelte/internal/client") {
		t.Fatalf("compiled code does not import svelte/internal/client:\n%s", firstLines(out[0].Code, 6))
	}
}

func firstLines(s string, n int) string {
	lines := strings.SplitN(s, "\n", n+1)
	if len(lines) > n {
		lines = lines[:n]
	}
	return strings.Join(lines, "\n")
}
