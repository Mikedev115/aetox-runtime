package tests

import (
	"os"
	"path/filepath"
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
