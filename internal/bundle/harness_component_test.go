package bundle

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aetox/aetox-runtime/internal/rtd"
)

// TestTransformHarnessComponent compiles one real harness component, so a
// component the svelte compiler rejects shows its own line here.
func TestTransformHarnessComponent(t *testing.T) {
	front := "/mnt/d/Aetox/Aetox/desktop/frontend"
	path := filepath.Join(front, "src", "OfficeApp.svelte")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Skipf("component not available: %v", err)
	}
	rtdPath, err := rtd.Discover()
	if err != nil {
		t.Skipf("no host binary: %v", err)
	}
	js, err := stripTS(raw, path)
	if err != nil {
		t.Fatalf("stripTS: %v", err)
	}
	lines := strings.SplitN(string(js), "\n", 340)
	if len(lines) >= 332 {
		t.Logf("stripped 320-332:\n%s", strings.Join(lines[319:332], "\n"))
	}
	out, err := Transform(rtdPath, front, front, []SvelteSource{{File: path, Source: string(js)}})
	if err != nil {
		t.Fatalf("Transform: %v", err)
	}
	if out[0].Err != "" {
		t.Fatalf("compile error: %s", out[0].Err)
	}
}
