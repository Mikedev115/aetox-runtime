package tests

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestNeedsDOMFor(t *testing.T) {
	svelte := []byte("import { render } from '@testing-library/svelte'\nimport { it } from 'vitest'\n")
	plain := []byte("import { it } from 'vitest'\n")
	nodeDoc := []byte("// @vitest-environment node\nimport { render } from '@testing-library/svelte'\n")
	jsdomDoc := []byte("/* @vitest-environment jsdom */\nimport { it } from 'vitest'\n")
	lateDoc := []byte("import { it } from 'vitest'\n// @vitest-environment node\n")

	cases := []struct {
		name string
		src  []byte
		env  string
		want bool
	}{
		{"config jsdom", plain, "jsdom", true},
		{"docblock node beats jsdom config", nodeDoc, "jsdom", false},
		{"no env, svelte import", svelte, "", true},
		{"no env, no import", plain, "", false},
		{"docblock jsdom beats node config", jsdomDoc, "node", true},
		{"config node with svelte import", svelte, "node", false},
		{"a comment after code is not a docblock", lateDoc, "jsdom", true},
	}
	for _, c := range cases {
		got, why := NeedsDOMFor(c.src, c.env)
		if got != c.want {
			t.Errorf("%s: NeedsDOMFor = %v (%s), want %v", c.name, got, why, c.want)
		}
		if why == "" {
			t.Errorf("%s: NeedsDOMFor answered with no reason", c.name)
		}
	}
}

func TestProjectEnvironment(t *testing.T) {
	// Nothing declared anywhere: the caller keeps the import scan.
	dir := t.TempDir()
	if got := ProjectEnvironment(dir); got != "" {
		t.Fatalf("no config: ProjectEnvironment = %q, want empty", got)
	}

	// The vite config's test block supplies the environment.
	vite := "import { defineConfig } from 'vite'\n" +
		"export default defineConfig({\n" +
		"  test: {\n" +
		"    environment: 'jsdom',\n" +
		"    setupFiles: ['./src/test/setup.ts'],\n" +
		"  },\n" +
		"})\n"
	if err := os.WriteFile(filepath.Join(dir, "vite.config.ts"), []byte(vite), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := ProjectEnvironment(dir); got != "jsdom" {
		t.Fatalf("vite.config.ts: ProjectEnvironment = %q, want jsdom", got)
	}

	// aetox.config.json is the project's own word and wins over the scan.
	cfg := `{"test":{"environment":"node"}}`
	if err := os.WriteFile(filepath.Join(dir, "aetox.config.json"), []byte(cfg), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := ProjectEnvironment(dir); got != "node" {
		t.Fatalf("aetox.config.json: ProjectEnvironment = %q, want node", got)
	}
}

func TestProjectEnvironmentToleratesShapesItCannotRead(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "vite.config.js"), []byte("export default {{{ not a config\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := ProjectEnvironment(dir); got != "" {
		t.Fatalf("broken config: ProjectEnvironment = %q, want empty", got)
	}
}

func TestEnvironmentFromViteConfig(t *testing.T) {
	cases := []struct {
		name string
		src  string
		want string
	}{
		{
			name: "jsdom in the test block",
			src:  "export default defineConfig({\n  test: {\n    environment: 'jsdom',\n  },\n})\n",
			want: "jsdom",
		},
		{
			name: "double quotes and a nested object before the key",
			src:  "export default { test: { server: { deps: { inline: [] } }, environment: \"happy-dom\" } }",
			want: "happy-dom",
		},
		{
			name: "environment outside the test block is not the test environment",
			src:  "export default { build: { environment: 'x' }, test: { globals: true } }",
			want: "",
		},
		{
			name: "no test block",
			src:  "export default { plugins: [] }",
			want: "",
		},
	}
	for _, c := range cases {
		if got := environmentFromViteConfig([]byte(c.src)); got != c.want {
			t.Errorf("%s: environmentFromViteConfig = %q, want %q", c.name, got, c.want)
		}
	}
}

// writePackage plants one installed package: a package.json whose main is the
// entry, and the entry itself. A lookup reads both.
func writePackage(t *testing.T, dir, name, version, main string) {
	t.Helper()
	entry := filepath.Join(dir, filepath.FromSlash(main))
	if err := os.MkdirAll(filepath.Dir(entry), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(entry, []byte("module.exports = {}\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	pkg := `{"name":"` + name + `","version":"` + version + `","main":"./` + main + `"}`
	if err := os.WriteFile(filepath.Join(dir, "package.json"), []byte(pkg), 0o644); err != nil {
		t.Fatal(err)
	}
}

// isolateCache points the runtime's own package store at a directory this test
// owns: the machine's real store may hold a DOM library, and a lookup that
// found it would answer for the machine instead of for the fixture.
func isolateCache(t *testing.T) {
	t.Helper()
	t.Setenv("LocalAppData", t.TempDir())   // os.UserCacheDir on Windows
	t.Setenv("XDG_CACHE_HOME", t.TempDir()) // os.UserCacheDir elsewhere
}

func TestDOMLibrary(t *testing.T) {
	t.Run("project has jsdom", func(t *testing.T) {
		isolateCache(t)
		root := t.TempDir()
		writePackage(t, filepath.Join(root, "node_modules", "jsdom"), "jsdom", "29.1.1", "lib/api.js")

		l, err := DOMLibrary(root, "jsdom")
		if err != nil {
			t.Fatalf("DOMLibrary: %v", err)
		}
		if l.Name != "jsdom" || l.Version != "29.1.1" {
			t.Fatalf("library = %s@%s, want jsdom@29.1.1", l.Name, l.Version)
		}
		// The driver cannot import jsdom's entry itself: it exports JSDOM, not
		// Window. The spec is the wrapper written beside the driver, and the
		// wrapper imports the package the project has.
		wrapper := fileURL(filepath.Join(root, ".aetox-rt", "tmp", "tests", "jsdom-window.mjs"))
		if l.Spec != wrapper {
			t.Fatalf("spec = %s, want the Window wrapper %s", l.Spec, wrapper)
		}
		raw, err := os.ReadFile(filepath.Join(root, ".aetox-rt", "tmp", "tests", "jsdom-window.mjs"))
		if err != nil {
			t.Fatalf("wrapper: %v", err)
		}
		if !strings.Contains(string(raw), "lib/api.js") || !strings.Contains(string(raw), "export class Window") {
			t.Fatalf("wrapper does not import the package and export Window:\n%s", raw)
		}
		if l.Fallback {
			t.Fatalf("jsdom was found but the lookup says it fell back")
		}
	})

	t.Run("only happy-dom, jsdom wanted", func(t *testing.T) {
		isolateCache(t)
		root := t.TempDir()
		writePackage(t, filepath.Join(root, "node_modules", "happy-dom"), "happy-dom", "21.0.4", "index.js")

		l, err := DOMLibrary(root, "jsdom")
		if err != nil {
			t.Fatalf("DOMLibrary: %v", err)
		}
		if l.Name != "happy-dom" || !l.Fallback || l.Wanted != "jsdom" {
			t.Fatalf("library = %s (fallback=%v wanted=%q), want happy-dom falling back from jsdom", l.Name, l.Fallback, l.Wanted)
		}
		if !strings.HasSuffix(strings.ReplaceAll(l.Spec, "\\", "/"), "/index.js") {
			t.Fatalf("spec = %s, want happy-dom's own entry", l.Spec)
		}
	})

	t.Run("neither installed", func(t *testing.T) {
		isolateCache(t)
		if _, err := DOMLibrary(t.TempDir(), "jsdom"); err == nil {
			t.Fatalf("DOMLibrary found a library for an empty project")
		}
	})

	t.Run("AETOX_DOM_MODULE wins", func(t *testing.T) {
		isolateCache(t)
		root := t.TempDir()
		writePackage(t, filepath.Join(root, "node_modules", "jsdom"), "jsdom", "29.1.1", "lib/api.js")
		explicit := filepath.Join(t.TempDir(), "pinned-dom")
		writePackage(t, explicit, "happy-dom", "9.9.9", "index.js")
		t.Setenv("AETOX_DOM_MODULE", explicit)

		l, err := DOMLibrary(root, "jsdom")
		if err != nil {
			t.Fatalf("DOMLibrary: %v", err)
		}
		if l.Name != "happy-dom" || l.Version != "9.9.9" {
			t.Fatalf("library = %s@%s, want the pinned happy-dom@9.9.9", l.Name, l.Version)
		}
	})

	t.Run("no page needed", func(t *testing.T) {
		isolateCache(t)
		root := t.TempDir()
		writePackage(t, filepath.Join(root, "node_modules", "jsdom"), "jsdom", "29.1.1", "lib/api.js")
		for _, env := range []string{"", "node"} {
			l, err := DOMLibrary(root, env)
			if err != nil || l.Spec != "" {
				t.Fatalf("DOMLibrary(%q) = %+v, %v; want no library", env, l, err)
			}
		}
	})

	t.Run("an environment the host cannot give", func(t *testing.T) {
		isolateCache(t)
		if _, err := DOMLibrary(t.TempDir(), "edge-runtime"); err == nil {
			t.Fatalf("DOMLibrary accepted edge-runtime as an in-host environment")
		}
	})
}

func TestDOMRoute(t *testing.T) {
	cases := []struct {
		name string
		mode string
		env  string
		want bool
	}{
		{"auto with a jsdom project", "auto", "jsdom", true},
		{"auto with a happy-dom project", "auto", "happy-dom", true},
		{"auto with no declared environment", "auto", "", false},
		{"auto with a docblock that names node", "auto", "node", false},
		{"auto with an environment only a page can give", "auto", "edge-runtime", false},
		{"browser pins the page", "browser", "jsdom", false},
		{"host runs in the host", "host", "", true},
		{"hybrid starts in the host", "hybrid", "jsdom", true},
		{"always keeps the page", "always", "jsdom", false},
	}
	for _, c := range cases {
		if got := DOMRoute(c.mode, c.env); got != c.want {
			t.Errorf("%s: DOMRoute(%q, %q) = %v, want %v", c.name, c.mode, c.env, got, c.want)
		}
	}
}

func TestDOMEnvironment(t *testing.T) {
	doc := []byte("// @vitest-environment happy-dom\nimport { it } from 'vitest'\n")
	if got := DOMEnvironment(doc, "jsdom"); got != "happy-dom" {
		t.Fatalf("docblock: DOMEnvironment = %q, want happy-dom", got)
	}
	plain := []byte("import { it } from 'vitest'\n")
	if got := DOMEnvironment(plain, "jsdom"); got != "jsdom" {
		t.Fatalf("project: DOMEnvironment = %q, want jsdom", got)
	}
	if got := DOMEnvironment(plain, ""); got != "" {
		t.Fatalf("nothing declared: DOMEnvironment = %q, want empty", got)
	}
}

// AETOX_TEST_GRANT is the one way a test run reads outside its project root, so
// what it accepts decides what a run can reach. A wildcard is refused rather
// than read as every path, and a relative path rather than resolved against the
// directory the run happened to start in; both failures name the entry.
func TestParseTestGrant(t *testing.T) {
	one, two := t.TempDir(), t.TempDir()
	cases := []struct {
		name  string
		value string
		want  []string
	}{
		{"unset", "", nil},
		{"blank entries", " ; , ;", nil},
		{"two absolute", one + ";" + two, []string{one, two}},
		{"comma separates too", one + "," + two, []string{one, two}},
		{"spaces around an entry", "  " + one + " ;  " + two + "  ", []string{one, two}},
	}
	for _, c := range cases {
		got, err := ParseTestGrant(c.value)
		if err != nil {
			t.Errorf("%s: ParseTestGrant(%q) = %v", c.name, c.value, err)
			continue
		}
		if len(got) != len(c.want) {
			t.Errorf("%s: ParseTestGrant(%q) = %v, want %v", c.name, c.value, got, c.want)
			continue
		}
		for i := range got {
			if got[i] != c.want[i] {
				t.Errorf("%s: ParseTestGrant(%q)[%d] = %q, want %q", c.name, c.value, i, got[i], c.want[i])
			}
		}
	}

	relative := filepath.Join("rel", "dir")
	for _, bad := range []string{"*", relative, one + ";" + "*", one + ";" + relative} {
		got, err := ParseTestGrant(bad)
		if err == nil {
			t.Errorf("ParseTestGrant(%q) = %v, want an error", bad, got)
			continue
		}
		if len(got) != 0 {
			t.Errorf("ParseTestGrant(%q) returned %v beside its error, want nothing", bad, got)
		}
		// The message has to name the variable and the entry that was wrong:
		// it is the only thing the person has to act on.
		if !strings.Contains(err.Error(), TestGrantEnv) {
			t.Errorf("ParseTestGrant(%q) = %q, want the variable named", bad, err)
		}
		offending := "*"
		if bad != "*" && bad != one+";*" {
			offending = relative
		}
		if !strings.Contains(err.Error(), offending) {
			t.Errorf("ParseTestGrant(%q) = %q, want the bad entry %q named", bad, err, offending)
		}
	}
}

// The grant a host gets is [root] unless something asked for more: that is the
// behaviour every run had before the variable existed, and it stays the default.
func TestSuiteGrant(t *testing.T) {
	root, outside := t.TempDir(), t.TempDir()

	got := suiteGrant(root, "", nil)
	if len(got) != 1 || got[0] != root {
		t.Errorf("suiteGrant(root, \"\", nil) = %v, want [%s]", got, root)
	}

	got = suiteGrant(root, "", []string{outside, root, outside})
	if len(got) != 2 || got[0] != root || got[1] != outside {
		t.Errorf("suiteGrant(root, \"\", [outside root outside]) = %v, want [%s %s]", got, root, outside)
	}

	// The DOM library outside the root is still granted beside it, as before.
	got = suiteGrant(root, outside, nil)
	if len(got) != 2 || got[1] != outside {
		t.Errorf("suiteGrant(root, outside, nil) = %v, want [%s %s]", got, root, outside)
	}
}

// A run told to grant something it may not read is an error before a host is
// started: it must not silently drop the entry and run as if nothing was asked.
func TestNewSuiteWithRefusesBadTestGrant(t *testing.T) {
	t.Setenv(TestGrantEnv, "*")
	if s, err := NewSuiteWith(SuiteOptions{Root: t.TempDir()}); err == nil {
		s.Close()
		t.Fatal("a wildcard grant was accepted")
	} else if !strings.Contains(err.Error(), TestGrantEnv) {
		t.Errorf("NewSuiteWith = %q, want the variable named", err)
	}

	t.Setenv(TestGrantEnv, t.TempDir())
	s, err := NewSuiteWith(SuiteOptions{Root: t.TempDir()})
	if err != nil {
		t.Fatalf("NewSuiteWith with one absolute grant = %v", err)
	}
	s.Close()
}
