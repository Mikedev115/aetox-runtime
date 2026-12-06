package bundle

import (
	"fmt"
	"os"
	"strings"
	"testing"
)

// TestStripTSHarnessComponent runs the preprocess step on a real component from
// the harness: whatever the svelte compiler rejects must be visible here first.
func TestStripTSHarnessComponent(t *testing.T) {
	path := "/mnt/d/Aetox/Aetox/desktop/frontend/src/OfficeApp.svelte"
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Skipf("component not available: %v", err)
	}
	js, err := stripTS(raw, path)
	if err != nil {
		t.Fatalf("stripTS: %v", err)
	}
	lines := strings.SplitN(string(js), "\n", 45)
	fmt.Println(strings.Join(lines[:min(len(lines), 45)], "\n"))
}

func min(a, b int) int {
	if a < b {
		return a
	}
	return b
}
