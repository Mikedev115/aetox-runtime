package bundle

// The patch in reset.go rewrites text esbuild generated, so the test builds a
// real bundle with esbuild and reads the bytes back: a hand-written string would
// agree with the regexp by construction and prove nothing.

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanw/esbuild/pkg/api"
)

func buildForReset(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	files := map[string]string{
		"state.ts": "export const born = {}\n" +
			"export const boots = ((globalThis as any).boots = ((globalThis as any).boots ?? 0) + 1)\n",
		// A dynamic import, because that is what makes esbuild keep a module as a
		// wrapper with an initializer at all: a static-only module is inlined into
		// its importer, and an inlined module has no instance to reset.
		"main.ts": "const m = await import('./state')\nconsole.log(m.born)\n",
	}
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out := filepath.Join(dir, "bundle.mjs")
	res := api.Build(api.BuildOptions{
		EntryPoints: []string{filepath.Join(dir, "main.ts")},
		Outfile:     out,
		Bundle:      true,
		Format:      api.FormatESModule,
		Platform:    api.PlatformBrowser,
		Target:      api.ES2022,
		Write:       true,
		LogLevel:    api.LogLevelSilent,
	})
	if len(res.Errors) > 0 {
		t.Fatalf("build: %v", res.Errors)
	}
	return out
}

func TestArmResetsKeepsEveryInitializer(t *testing.T) {
	out := buildForReset(t)
	before, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	if i, _ := findEsm(before, 0); i < 0 {
		t.Fatalf("esbuild changed its __esm helper; reset.go no longer matches:\n%s", before)
	}
	after, err := armResets(before)
	if err != nil {
		t.Fatalf("armResets: %v", err)
	}
	if i, _ := findEsm(after, 0); i >= 0 {
		t.Error("a helper was left in esbuild's one-shot shape")
	}
	// One arm list registered with the shim per bundle, however many modules it
	// holds; a second registration would arm the same modules twice.
	if n := strings.Count(string(after), "push(__aetoxArms)"); n != 1 {
		t.Errorf("%d arm registrations, want 1", n)
	}
	if n := strings.Count(string(after), "__aetoxArms.push(arm)"); n != 1 {
		t.Errorf("%d module arms, want 1", n)
	}
	// The modules still have to be there, and still initialise once each: the
	// helper's own contract, which the arm must not change.
	for _, want := range []string{"var init_state", "var state_exports", "born = {}"} {
		if !strings.Contains(string(after), want) {
			t.Errorf("the patched bundle lost %q", want)
		}
	}
	// A bundle the patch already armed is a bundle with a helper it no longer
	// matches, so a second pass is a no-op rather than a second arm.
	twice, err := armResets(after)
	if err != nil {
		t.Fatalf("armResets twice: %v", err)
	}
	if string(after) != string(twice) {
		t.Error("a second pass rewrote an armed bundle")
	}
}

func TestArmResetsLeavesAPlainFileAlone(t *testing.T) {
	const src = "export const x = 1\n"
	got, err := armResets([]byte(src))
	if err != nil {
		t.Fatalf("armResets: %v", err)
	}
	if string(got) != src {
		t.Errorf("a file with no module helper was rewritten:\n%s", got)
	}
}
