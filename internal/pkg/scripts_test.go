package pkg

// Lifecycle scripts, held to what they promise: the script runs in its own
// package, sees only the environment the installer allows, and is killed when
// it overstays its deadline.

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// needNode skips a test where no node is on PATH, which is what a lifecycle
// script runs on.
func needNode(t *testing.T) {
	t.Helper()
	if _, err := exec.LookPath("node"); err != nil {
		t.Skip("node is not on PATH")
	}
}

// installed writes a package that is already in node_modules, with the scripts
// it declares, and returns the lockfile entry that describes it.
func installed(t *testing.T, root, name, version string, scripts map[string]string, build string, deps ...string) *LockPackage {
	t.Helper()
	dir := filepath.Join(root, "node_modules", filepath.FromSlash(name))
	writeFile(t, filepath.Join(dir, "build.js"), build)
	entry := map[string]any{"name": name, "version": version}
	if len(scripts) > 0 {
		entry["scripts"] = scripts
	}
	if len(deps) > 0 {
		m := map[string]string{}
		for _, d := range deps {
			m[d] = "^1.0.0"
		}
		entry["dependencies"] = m
	}
	b, err := json.Marshal(entry)
	if err != nil {
		t.Fatal(err)
	}
	writeFile(t, filepath.Join(dir, "package.json"), string(b))
	return &LockPackage{Name: name, Version: version}
}

func TestARunScriptWritesIntoItsOwnPackage(t *testing.T) {
	needNode(t)
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app","version":"1.0.0"}`)
	p := installed(t, root, "probe", "1.0.0",
		map[string]string{"postinstall": "node build.js"},
		"require('node:fs').writeFileSync('built.txt', 'ok\\n');\n")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                   {Name: "app"},
		"node_modules/probe": p,
	}}

	runs, err := RunScripts(lf, ScriptOptions{Root: root})
	if err != nil {
		t.Fatalf("the script failed: %v", err)
	}
	if len(runs) != 1 || runs[0].Script != "postinstall" || !runs[0].OK {
		t.Fatalf("runs are %+v", runs)
	}
	body, err := os.ReadFile(filepath.Join(root, "node_modules", "probe", "built.txt"))
	if err != nil {
		t.Fatalf("the script did not write into its package: %v", err)
	}
	if strings.TrimSpace(string(body)) != "ok" {
		t.Errorf("built.txt holds %q", body)
	}
}

func TestIgnoreScriptsRunsNothing(t *testing.T) {
	needNode(t)
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app"}`)
	p := installed(t, root, "probe", "1.0.0",
		map[string]string{"postinstall": "node build.js"},
		"require('node:fs').writeFileSync('built.txt', 'ok\\n');\n")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                   {Name: "app"},
		"node_modules/probe": p,
	}}
	runs, err := RunScripts(lf, ScriptOptions{Root: root, Ignore: true})
	if err != nil || len(runs) != 0 {
		t.Fatalf("runs are %+v, err %v", runs, err)
	}
	if _, err := os.Stat(filepath.Join(root, "node_modules", "probe", "built.txt")); !os.IsNotExist(err) {
		t.Errorf("a script ran under --ignore-scripts: %v", err)
	}
}

func TestAScriptThatOverrunsItsDeadlineIsKilled(t *testing.T) {
	needNode(t)
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app"}`)
	p := installed(t, root, "slow", "1.0.0",
		map[string]string{"install": "node build.js"},
		"setTimeout(() => {}, 60000);\n")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                  {Name: "app"},
		"node_modules/slow": p,
	}}
	start := time.Now()
	runs, err := RunScripts(lf, ScriptOptions{Root: root, Timeout: 500 * time.Millisecond})
	took := time.Since(start)
	if err == nil {
		t.Fatalf("a script that never ends was reported as done: %+v", runs)
	}
	if took > 20*time.Second {
		t.Fatalf("the deadline did not end the script; it took %s", took)
	}
	if len(runs) != 1 || runs[0].OK {
		t.Errorf("runs are %+v", runs)
	}
	msg := err.Error()
	if !strings.Contains(msg, "slow") || !strings.Contains(msg, "install") {
		t.Errorf("the failure does not name the package and the script: %q", msg)
	}
}

func TestAScriptSeesOnlyTheAllowedEnvironment(t *testing.T) {
	needNode(t)
	t.Setenv("AETOX_TEST_SECRET", "should-not-be-visible")
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app"}`)
	writeFile(t, filepath.Join(root, "node_modules", ".bin", "shim"), "#!/bin/sh\n")
	p := installed(t, root, "probe", "1.0.0",
		map[string]string{"postinstall": "node build.js"},
		`const fs = require('node:fs');
fs.writeFileSync('env.json', JSON.stringify({
  secret: process.env.AETOX_TEST_SECRET || null,
  path: process.env.PATH || '',
  init: process.env.INIT_CWD || null,
  event: process.env.npm_lifecycle_event || null,
}));`+"\n")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                   {Name: "app"},
		"node_modules/probe": p,
	}}
	if _, err := RunScripts(lf, ScriptOptions{Root: root}); err != nil {
		t.Fatalf("the script failed: %v", err)
	}
	b, err := os.ReadFile(filepath.Join(root, "node_modules", "probe", "env.json"))
	if err != nil {
		t.Fatal(err)
	}
	var seen struct {
		Secret *string `json:"secret"`
		Path   string  `json:"path"`
		Init   string  `json:"init"`
		Event  string  `json:"event"`
	}
	if err := json.Unmarshal(b, &seen); err != nil {
		t.Fatal(err)
	}
	if seen.Secret != nil {
		t.Errorf("the caller's AETOX_TEST_SECRET reached the script: %q", *seen.Secret)
	}
	if seen.Init == "" || filepath.Clean(seen.Init) != filepath.Clean(root) {
		t.Errorf("INIT_CWD is %q, want the project root", seen.Init)
	}
	if seen.Event != "postinstall" {
		t.Errorf("npm_lifecycle_event is %q", seen.Event)
	}
	if !strings.Contains(strings.ToLower(seen.Path), strings.ToLower(filepath.Join("node_modules", ".bin"))) {
		t.Errorf("PATH does not lead with the project's .bin: %q", seen.Path)
	}
}

func TestScriptsRunADependencyBeforeWhatDependsOnIt(t *testing.T) {
	needNode(t)
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"), `{"name":"app"}`)
	mark := `const fs = require('node:fs'), path = require('node:path');
fs.appendFileSync(path.join(process.env.INIT_CWD, 'order.txt'), NAME + "\n");`
	write := func(name, body string) string { return strings.ReplaceAll(body, "NAME", `"`+name+`"`) }
	base := installed(t, root, "base", "1.0.0",
		map[string]string{"install": "node build.js"}, write("base", mark))
	top := installed(t, root, "top", "1.0.0",
		map[string]string{"install": "node build.js"}, write("top", mark), "base")
	lf := &Lockfile{Name: "app", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                  {Name: "app"},
		"node_modules/base": base,
		"node_modules/top":  top,
	}}
	if _, err := RunScripts(lf, ScriptOptions{Root: root}); err != nil {
		t.Fatalf("scripts failed: %v", err)
	}
	b, err := os.ReadFile(filepath.Join(root, "order.txt"))
	if err != nil {
		t.Fatal(err)
	}
	if got := strings.Fields(string(b)); len(got) != 2 || got[0] != "base" || got[1] != "top" {
		t.Fatalf("scripts ran in the order %v, want base then top", got)
	}
}
