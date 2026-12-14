package bundle

import (
	"encoding/json"
	"path/filepath"
	"testing"
)

// esm-env's own shape: a test build must take "development", a production
// build must not, and both fall back to "default" when the key is absent.
func TestExportTargetDevelopmentCondition(t *testing.T) {
	raw := json.RawMessage(`{"development":"./true.js","production":"./false.js","default":"./dev-fallback.js"}`)
	if got, _ := exportTarget(raw, true); got != "./true.js" {
		t.Fatalf("dev: got %q, want ./true.js", got)
	}
	if got, _ := exportTarget(raw, false); got != "./dev-fallback.js" {
		t.Fatalf("prod: got %q, want ./dev-fallback.js", got)
	}
	// "browser" still wins over "development": the client build is chosen first.
	both := json.RawMessage(`{"browser":"./client.js","development":"./dev.js","default":"./x.js"}`)
	if got, _ := exportTarget(both, true); got != "./client.js" {
		t.Fatalf("browser first: got %q", got)
	}
}

// A dev and a production compile of one component must never answer for each
// other: the disk entry is keyed by path, mtime and size only.
func TestTestSvelteCacheHasItsOwnDirectory(t *testing.T) {
	t.Setenv("AETOX_NO_SVELTE_CACHE", "")
	root := t.TempDir()
	t.Setenv("AETOX_SVELTE_DEV", "")
	dev := NewTestSvelteCache(root, "", "")
	prod := NewSvelteCache(root, "", "")
	if !dev.Dev() || prod.Dev() {
		t.Fatalf("Dev(): test=%v plain=%v", dev.Dev(), prod.Dev())
	}
	if dev.disk == prod.disk {
		t.Fatalf("one directory for both compiles: %s", dev.disk)
	}
	if filepath.Base(dev.disk) != "svelte-cache-dev" {
		t.Fatalf("dev cache at %s", dev.disk)
	}
	t.Setenv("AETOX_SVELTE_DEV", "0")
	if off := NewTestSvelteCache(root, "", ""); off.Dev() || off.disk != prod.disk {
		t.Fatalf("AETOX_SVELTE_DEV=0 kept dev=%v disk=%s", off.Dev(), off.disk)
	}
}
