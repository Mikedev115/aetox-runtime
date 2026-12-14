package bundle

import (
	"strings"
	"testing"
)

func TestRewriteEpochImports(t *testing.T) {
	src := []byte(`import { vi } from 'vitest'
let E: typeof import('../a').E
// await import('./commented')
beforeEach(() => { vi.resetModules() })
const a = await import('../a')
const b = await import( "./b" )
const again = await import('../a')
const dyn = await import(name)
`)
	out, specs, ok := RewriteEpochImports(src, "D:/x/epoch.mjs")
	if !ok {
		t.Fatal("not rewritten")
	}
	if strings.Join(specs, ",") != "../a,./b" {
		t.Fatalf("specs %q", specs)
	}
	got := string(out)
	for _, want := range []string{
		`typeof import('../a').E`,
		`// await import('./commented')`,
		`globalThis.__aetoxEpochImport("D:/x/epoch.mjs", 0, () => import("../a"))`,
		`globalThis.__aetoxEpochImport("D:/x/epoch.mjs", 1, () => import("./b"))`,
		`import(name)`,
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
	if strings.Count(got, `, 0, () =>`) != 2 {
		t.Errorf("the second import of ../a is not index 0:\n%s", got)
	}
	if _, _, ok := RewriteEpochImports([]byte(`const a = await import('./a')`), "e"); ok {
		t.Error("a file that never resets was rewritten")
	}
}
