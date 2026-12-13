package bundle

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/evanw/esbuild/pkg/api"
)

// fixtureRoot is the repository root, the project fixtures/vitest-api is built
// in.
func fixtureRoot(t *testing.T) string {
	t.Helper()
	root, err := filepath.Abs(filepath.Join("..", ".."))
	if err != nil {
		t.Fatal(err)
	}
	return root
}

// fixtureProbe is the probe one fixture build makes: the fixture directory, the
// project plugins a probe shares with its build, and one mock.
func fixtureProbe(t *testing.T, mocks ...Mock) (string, mockProbes) {
	t.Helper()
	root := fixtureRoot(t)
	dir := filepath.Join(root, "fixtures", "vitest-api")
	tmpl := api.BuildOptions{
		Bundle:   true,
		Format:   api.FormatESModule,
		Platform: api.PlatformBrowser,
		Target:   api.ES2022,
		External: []string{"vitest", "node:*"},
	}
	for i := range mocks {
		mocks[i].Dir = dir
	}
	return dir, ProbeMocks(mocks, tmpl)
}

// TestProbeMocks reads the file a specifier resolves to and the export names of
// the module there, without running it. Both are needed before the build that
// answers the mock: the names because a bundle must declare its exports, the
// file because two spellings of one specifier have to answer the same module.
func TestProbeMocks(t *testing.T) {
	_, probes := fixtureProbe(t,
		Mock{Spec: "./automock-shape"},
		Mock{Spec: "./no-such-module"},
	)
	const spec = "./automock-shape"
	got, ok := probes[spec]
	if !ok {
		t.Fatalf("no probe for %s: %v", spec, probes)
	}
	if want := []string{"alpha", "beta", "boots", "gamma", "shape"}; strings.Join(got.names, ",") != strings.Join(want, ",") {
		t.Errorf("names = %v, want %v (default is not one of them: export * drops it)", got.names, want)
	}
	if !strings.HasSuffix(filepath.ToSlash(got.resolved), "fixtures/vitest-api/automock-shape.ts") {
		t.Errorf("resolved = %q, want the fixture's own module", got.resolved)
	}
	// A specifier that does not resolve is left out rather than failed.
	if _, ok := probes["./no-such-module"]; ok {
		t.Error("an unresolvable specifier produced a probe")
	}
}

// TestEntryMocks is the setup-files case: the entry the suite builds is a
// wrapper around the test file, and the mocks are the wrapper's import's.
func TestEntryMocks(t *testing.T) {
	root := fixtureRoot(t)
	test := filepath.Join(root, "fixtures", "vitest-api", "automock.test.ts")
	wrapper := []byte("import \"C:/setup/one.ts\"\nimport \"" + filepath.ToSlash(test) + "\"\n")
	got := entryMocks(wrapper)
	if len(got) != 1 || got[0].Spec != "./automock-shape" || got[0].Factory != "" || got[0].Dir == "" {
		t.Fatalf("mocks = %+v, want the automock of ./automock-shape", got)
	}
	// A plain entry names no imports, so it stands for its own mocks alone.
	if len(entryMocks([]byte("export const a = 1\n"))) != 0 {
		t.Error("a plain entry produced mocks")
	}
}

// TestMockModuleSourceAutomock pins what a factory-less vi.mock is answered
// with: every name the real module exports, one module of spies over the real
// namespace.
func TestMockModuleSourceAutomock(t *testing.T) {
	root := fixtureRoot(t)
	dir := filepath.Join(root, "fixtures", "vitest-api")
	importer := filepath.Join(dir, "automock.test.ts")
	const spec = "./automock-shape"
	target := mockTarget{
		mock:     Mock{Spec: spec},
		spec:     spec,
		importer: importer,
		resolved: filepath.Join(dir, "automock-shape.ts"),
		names:    []string{"alpha", "beta", "boots", "gamma", "shape"},
	}

	got := mockModuleSource(target)
	for _, want := range []string{
		`import { __aetoxAutomock } from 'vitest'`,
		`import * as __aetoxOriginal from ` + strconv.Quote(target.resolved),
		`const __aetoxMock = __aetoxAutomock(__aetoxOriginal, ["alpha","beta","boots","default","gamma","shape"])`,
		`export const alpha = __aetoxMock["alpha"]`,
		`export const boots = __aetoxMock["boots"]`,
		`export default __aetoxMock.default`,
	} {
		if !strings.Contains(got, want) {
			t.Errorf("source is missing %q:\n%s", want, got)
		}
	}
	// A spy for every name, decided at runtime, not a Proxy that invents one per
	// read (that is what this replaced: internal/bundle/mocks.go, before).
	if strings.Contains(got, "Proxy") {
		t.Errorf("automock source still builds a Proxy:\n%s", got)
	}

	// Without a probe the module falls back to the importer's own import clause,
	// and the real module is named by the specifier the test wrote.
	fallback := mockModuleSource(mockTarget{mock: Mock{Spec: spec}, spec: spec, importer: importer})
	if !strings.Contains(fallback, `import * as __aetoxOriginal from "./automock-shape"`) {
		t.Errorf("the unprobed automock does not import the specifier as written:\n%s", fallback)
	}
	if !strings.Contains(fallback, `["alpha","beta","boots","default","gamma","shape"]`) {
		t.Errorf("the unprobed automock does not declare what its importer asks for:\n%s", fallback)
	}
}

// TestMockModuleSourceFactory pins the factory route: awaited when it is async,
// handed the real module when it names importOriginal, and read as TypeScript so
// that a type argument in the factory parses.
func TestMockModuleSourceFactory(t *testing.T) {
	root := fixtureRoot(t)
	importer := filepath.Join(root, "fixtures", "vitest-api", "factory-original.test.ts")
	const spec = "./automock-shape"
	target := mockTarget{mock: Mock{Spec: spec, Factory: "async (importOriginal) => ({})"}, spec: spec, importer: importer}
	got := mockModuleSource(target)
	for _, want := range []string{
		`import { vi } from 'vitest'`,
		`import * as __aetoxOriginal from "./automock-shape"`,
		`const __aetoxMock = await (async (importOriginal) => ({}))(() => Promise.resolve(__aetoxOriginal))`,
		`export const alpha = __aetoxMock["alpha"]`,
		`export default __aetoxMock`,
	} {
		if !strings.Contains(got, want) {
			t.Errorf("source is missing %q:\n%s", want, got)
		}
	}
	// A factory that does not name importOriginal must not drag the real module
	// into the bundle.
	plain := mockModuleSource(mockTarget{mock: Mock{Spec: spec, Factory: "() => ({ alpha: vi.fn() })"}, spec: spec, importer: importer})
	if strings.Contains(plain, "__aetoxOriginal") {
		t.Errorf("a factory without importOriginal imported the real module:\n%s", plain)
	}
	if !strings.Contains(plain, `const __aetoxMock = await (() => ({ alpha: vi.fn() }))()`) {
		t.Errorf("a factory is not awaited, so a factory that answers a promise (import('./mocks/x')) is undefined:\n%s", plain)
	}
}

// TestMockPluginBuild builds a fixture through Build, the same call the CLI
// makes, so a failure here is the failure a person sees.
func TestMockPluginBuild(t *testing.T) {
	root := fixtureRoot(t)
	cases := []struct {
		file   string
		spies  bool // the module is answered with __aetoxAutomock
		reason string
	}{
		{"automock.test.ts", true, "vi.mock without a factory"},
		{"factory-original.test.ts", false, "vi.mock with a factory that asks for the original"},
	}
	for _, c := range cases {
		t.Run(c.file, func(t *testing.T) {
			entry := filepath.Join(root, "fixtures", "vitest-api", c.file)
			tmp := t.TempDir()
			e, err := TestEntry(root, tmp, entry, nil, 1)
			if err != nil {
				t.Fatal(err)
			}
			out, err := BuildEntry(Options{Root: root, Store: root, Log: testWriter{t}}, e, filepath.Join(tmp, "bundle.mjs"))
			if err != nil {
				t.Fatalf("build: %v", err)
			}
			src, err := os.ReadFile(out)
			if err != nil {
				t.Fatal(err)
			}
			s := string(src)
			if got := strings.Contains(s, "__aetoxAutomock("); got != c.spies {
				t.Errorf("spies = %v, want %v (%s)", got, c.spies, c.reason)
			}
			// The real module is in the bundle, because vitest's automock runs
			// the module it doubles and this one does the same.
			if !strings.Contains(s, "boots++") {
				t.Error("the real module was not bundled: automock needs its values")
			}
			// The mock is keyed by the file the specifier resolved to, not by the
			// specifier's text: that is what lets a component written with a
			// different spelling of the same module reach the same spy.
			if !strings.Contains(s, "// aetox-vitest-mock:") {
				t.Error("the bundle does not name the module it answered from")
			}
			if strings.Contains(s, "new Proxy({}, {get: (t, k) => vi.fn()})") {
				t.Error("the bundle still carries the Proxy automock this replaced")
			}
		})
	}
}
