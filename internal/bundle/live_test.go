package bundle

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanw/esbuild/pkg/api"
)

const liveTestSource = `import { describe, it, expect, vi } from 'vitest'
import * as workbenchStore from '../lib/stores/workbench.svelte'
import * as other from '../lib/stores/cockpit.svelte'

describe('x', () => {
  it('y', () => {
    const spy = vi.spyOn(workbenchStore, 'openGitTab')
    const url = vi.spyOn(workbenchStore, "openUrlTab", 'get')
    const nope = vi.spyOn(workbenchStoreX, 'openFileTab')
  })
})
`

func TestScanLiveSpies(t *testing.T) {
	got := ScanLiveSpies([]byte(liveTestSource))
	if len(got) != 1 {
		t.Fatalf("want one spied module, got %d: %+v", len(got), got)
	}
	if got[0].Spec != "../lib/stores/workbench.svelte" {
		t.Errorf("spec = %q", got[0].Spec)
	}
	want := []string{"openGitTab", "openUrlTab"}
	if strings.Join(got[0].Names, ",") != strings.Join(want, ",") {
		t.Errorf("names = %v, want %v", got[0].Names, want)
	}
}

func TestScanLiveSpiesIgnoresPlainObjects(t *testing.T) {
	src := `import { store } from './store'
const spy = vi.spyOn(store, 'openFileTab')
`
	if got := ScanLiveSpies([]byte(src)); len(got) != 0 {
		t.Fatalf("a spy on an imported object is not this class: %+v", got)
	}
}

const liveModule = `export function openGitTab(focusPath?: string): void {
  calls.push(focusPath ?? '')
}

export async function openFileTab(path: string): Promise<void> {
  await later()
}

// export function openGitTab(a: string): void;
// export function openGitTab(a: any) {}

export const untouched = 1
`

func TestWrapLiveExports(t *testing.T) {
	out, changed := WrapLiveExports([]byte(liveModule), []string{"openGitTab", "openFileTab", "missing"})
	if !changed {
		t.Fatal("nothing was rewritten")
	}
	s := string(out)
	for _, want := range []string{
		"function __aetoxLiveImpl1 (focusPath?: string): void {",
		"async function __aetoxLiveImpl2 (path: string): Promise<void> {",
		"export function openGitTab(...args) { return __aetoxLive(openGitTab, __aetoxLiveImpl1, this, args) }",
		"export function openFileTab(...args) { return __aetoxLive(openFileTab, __aetoxLiveImpl2, this, args) }",
		"function __aetoxLive(fn, impl, self, args) {",
	} {
		if !strings.Contains(s, want) {
			t.Errorf("missing %q in:\n%s", want, s)
		}
	}
	// The name the test spies on has no declaration left of its own: the only
	// `export function openGitTab` is the wrapper at the end.
	if strings.Count(s, "\nexport function openGitTab(...args)") != 1 {
		t.Errorf("the wrapper is not the one export of openGitTab:\n%s", s)
	}
	if strings.Contains(s, "export function openGitTab(focusPath") {
		t.Error("the original declaration was left exported")
	}
	if !strings.Contains(s, "export const untouched = 1") {
		t.Error("a name the test does not spy on was touched")
	}
	// An overload signature before its implementation is not renamed in half.
	if !strings.Contains(s, "// export function openGitTab(a: string): void;") {
		t.Error("comment text was rewritten")
	}
}

func TestWrapLiveExportsSkipsOverloadSignature(t *testing.T) {
	src := "export function f(a: string): void;\nexport function f(a: any): void {}\n"
	out, changed := WrapLiveExports([]byte(src), []string{"f"})
	if changed {
		t.Fatalf("an overload pair has no body to wrap: %s", out)
	}
}

func TestLiveTargetsResolveRuneStore(t *testing.T) {
	dir := t.TempDir()
	stores := filepath.Join(dir, "src", "lib", "stores")
	if err := os.MkdirAll(stores, 0o755); err != nil {
		t.Fatal(err)
	}
	store := filepath.Join(stores, "workbench.svelte.ts")
	if err := os.WriteFile(store, []byte("export function openGitTab() {}\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	testFile := filepath.Join(dir, "src", "test", "x.test.ts")
	if err := os.MkdirAll(filepath.Dir(testFile), 0o755); err != nil {
		t.Fatal(err)
	}
	src := "import * as workbenchStore from '../lib/stores/workbench.svelte'\nvi.spyOn(workbenchStore, 'openGitTab')\n"
	if err := os.WriteFile(testFile, []byte(src), 0o644); err != nil {
		t.Fatal(err)
	}
	got := liveTargets(map[string]bool{testFile: true})
	names := got[store]
	if len(names) != 1 || names[0] != "openGitTab" {
		t.Fatalf("targets = %+v, want %s -> [openGitTab]", got, store)
	}
}

func TestLivePluginRewritesOnlyTheSpiedModule(t *testing.T) {
	dir := t.TempDir()
	spied := filepath.Join(dir, "a.ts")
	plain := filepath.Join(dir, "b.ts")
	files := map[string]string{
		spied: "export function f(a: number) { return a }\n",
		plain: "export function f(a: number) { return a }\n",
	}
	for path, src := range files {
		if err := os.WriteFile(path, []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	entry := filepath.Join(dir, "main.ts")
	if err := os.WriteFile(entry, []byte("import { f } from './a'\nimport { f as g } from './b'\nconsole.log(f(1), g(2))\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	out := buildLive(t, dir, entry, livePlugin(map[string][]string{spied: {"f"}}))
	// The spied module's `f` is the wrapper, and its body is the impl: two
	// mentions, and exactly one live call.
	// the declaration, the wrapper's call, and the cell made at module init
	if strings.Count(out, "__aetoxLiveImpl1") != 3 || strings.Count(out, "return __aetoxLive(") != 1 {
		t.Errorf("the spied module was not wrapped as one wrapper over one impl:\n%s", out)
	}
	if strings.Count(out, "__aetoxLiveImpl2") != 0 {
		t.Errorf("a module nothing spies on was wrapped:\n%s", out)
	}
}

// buildLive bundles one entry with the plugin under test and returns the JS.
func buildLive(t *testing.T, dir, entry string, plugin api.Plugin) string {
	t.Helper()
	res := api.Build(api.BuildOptions{
		AbsWorkingDir: dir,
		EntryPoints:   []string{entry},
		Bundle:        true,
		Write:         false,
		Format:        api.FormatESModule,
		Platform:      api.PlatformBrowser,
		Target:        api.ES2022,
		Plugins:       []api.Plugin{plugin},
		LogLevel:      api.LogLevelSilent,
	})
	if len(res.Errors) > 0 {
		t.Fatalf("build failed: %s", formatMessages(res.Errors))
	}
	if len(res.OutputFiles) != 1 {
		t.Fatalf("want one output, got %d", len(res.OutputFiles))
	}
	return string(res.OutputFiles[0].Contents)
}
