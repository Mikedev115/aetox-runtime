package bundle

import (
	"path/filepath"
	"testing"
)

// TestLoadersFixture builds the real fixture through Build, the same call the
// CLI makes, so a failure here is the failure a person sees.
func TestLoadersFixture(t *testing.T) {
	root, err := filepath.Abs(filepath.Join("..", ".."))
	if err != nil {
		t.Fatal(err)
	}
	_, err = Build(Options{
		Root:   filepath.Join(root, "fixtures", "bundle", "loaders"),
		OutDir: filepath.Join(t.TempDir(), "dist"),
		Store:  root,
		Log:    testWriter{t},
	})
	if err != nil {
		t.Fatalf("build: %v", err)
	}
}

type testWriter struct{ t *testing.T }

func (w testWriter) Write(p []byte) (int, error) {
	w.t.Log(string(p))
	return len(p), nil
}
