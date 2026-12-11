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

	rep, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"probe"}})
	if err != nil {
		t.Fatalf("the script failed: %v", err)
	}
	if len(rep.Ran) != 1 || rep.Ran[0].Script != "postinstall" || !rep.Ran[0].OK {
		t.Fatalf("runs are %+v", rep.Ran)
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
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Ignore: true})
	if err != nil || len(rep.Ran) != 0 {
		t.Fatalf("runs are %+v, err %v", rep.Ran, err)
	}
	if _, err := os.Stat(filepath.Join(root, "node_modules", "probe", "built.txt")); !os.IsNotExist(err) {
		t.Errorf("a script ran under --ignore-scripts: %v", err)
	}
	// --ignore-scripts is npm's spelling of the default now: it runs nothing,
	// and it still says what it did not run.
	if got := rep.SkippedIDs(); len(got) != 1 || !strings.HasPrefix(got[0], "probe@") {
		t.Errorf("--ignore-scripts did not report the skip: %v", got)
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
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Timeout: 500 * time.Millisecond, Allow: []string{"slow"}})
	took := time.Since(start)
	if err == nil {
		t.Fatalf("a script that never ends was reported as done: %+v", rep.Ran)
	}
	if took > 20*time.Second {
		t.Fatalf("the deadline did not end the script; it took %s", took)
	}
	if len(rep.Ran) != 1 || rep.Ran[0].OK {
		t.Errorf("runs are %+v", rep.Ran)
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
	if _, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"probe"}}); err != nil {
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
	if _, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"base", "top"}}); err != nil {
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

// The gate: a lifecycle script runs only when the caller names its package.
//
// These use no node and no network. A postinstall is one command that cmd.exe
// and /bin/sh both run — `echo ran> marker.txt` — so whether a script happened
// is a file on disk, and the package is a directory this test writes itself.

// gateTree places a project that carries a postinstall of its own, with one
// registry package beside it that carries one too. Both write a marker in the
// directory each script runs in, so what ran is readable from the tree.
func gateTree(t *testing.T) (string, *Lockfile) {
	t.Helper()
	root := t.TempDir()
	writeFile(t, filepath.Join(root, "package.json"),
		`{"name":"app","version":"1.0.0","scripts":{"postinstall":"echo ran> project-marker.txt"}}`)
	p := installed(t, root, "probe", "1.2.3",
		map[string]string{"postinstall": "echo ran> marker.txt"}, "")
	lf := &Lockfile{Name: "app", Version: "1.0.0", LockfileVersion: LockfileVersion, Packages: map[string]*LockPackage{
		"":                   {Name: "app", Version: "1.0.0"},
		"node_modules/probe": p,
	}}
	return root, lf
}

// ran reports whether the script that writes path ran, and fails the test on
// anything but "there" or "not there".
func ran(t *testing.T, path string) bool {
	t.Helper()
	_, err := os.Stat(path)
	if err == nil {
		return true
	}
	if os.IsNotExist(err) {
		return false
	}
	t.Fatalf("stat %s: %v", path, err)
	return false
}

func ids(xs []string) string { return strings.Join(xs, ",") }

// (a) The default: nothing runs, install still succeeds, and the report names
// each package with the event it declared.
func TestNoLifecycleScriptRunsWithoutAnAllowlist(t *testing.T) {
	root, lf := gateTree(t)
	rep, err := RunScripts(lf, ScriptOptions{Root: root})
	if err != nil {
		t.Fatalf("a skipped script must not fail the install: %v", err)
	}
	if len(rep.Ran) != 0 {
		t.Fatalf("scripts ran that nobody named: %+v", rep.Ran)
	}
	if ran(t, filepath.Join(root, "node_modules", "probe", "marker.txt")) {
		t.Error("the package's postinstall ran with no --allow-scripts")
	}
	if ran(t, filepath.Join(root, "project-marker.txt")) {
		t.Error("the project's own postinstall ran with no --allow-scripts")
	}
	// The project is a package too: its scripts are gated by the same rule and
	// come last, as npm and this installer both reach it.
	if got := ids(rep.SkippedIDs()); got != "probe@1.2.3,app@1.0.0" {
		t.Fatalf("scripts_skipped would read %q", got)
	}
	if len(rep.Skipped) != 2 || rep.Skipped[0].Package != "probe" || rep.Skipped[0].Version != "1.2.3" {
		t.Fatalf("skips are %+v", rep.Skipped)
	}
	if got := ids(rep.Skipped[0].Scripts); got != "postinstall" {
		t.Errorf("the skipped package is reported with the events %q, want postinstall", got)
	}
}

// (b) Naming the package runs its script, and only its script.
func TestANamedPackageRunsItsLifecycleScripts(t *testing.T) {
	root, lf := gateTree(t)
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"probe"}})
	if err != nil {
		t.Fatalf("the named script failed: %v", err)
	}
	body, err := os.ReadFile(filepath.Join(root, "node_modules", "probe", "marker.txt"))
	if err != nil {
		t.Fatalf("--allow-scripts=probe did not run its postinstall: %v", err)
	}
	if strings.TrimSpace(string(body)) != "ran" {
		t.Errorf("marker.txt holds %q", body)
	}
	if ran(t, filepath.Join(root, "project-marker.txt")) {
		t.Error("naming a dependency ran the project's own script as well")
	}
	if got := ids(rep.RanIDs()); got != "probe@1.2.3" {
		t.Errorf("scripts_ran would read %q", got)
	}
	if got := ids(rep.SkippedIDs()); got != "app@1.0.0" {
		t.Errorf("scripts_skipped would read %q, want the project the list did not name", got)
	}
}

// (c) `*` is every package, the project included.
func TestAllowScriptsStarRunsEveryPackage(t *testing.T) {
	root, lf := gateTree(t)
	rep, err := RunScripts(lf, ScriptOptions{Root: root, AllowAll: true})
	if err != nil {
		t.Fatalf("scripts failed: %v", err)
	}
	if !ran(t, filepath.Join(root, "node_modules", "probe", "marker.txt")) {
		t.Error("--allow-scripts=* did not run the package's postinstall")
	}
	if !ran(t, filepath.Join(root, "project-marker.txt")) {
		t.Error("--allow-scripts=* did not run the project's own postinstall")
	}
	if got := ids(rep.RanIDs()); got != "probe@1.2.3,app@1.0.0" {
		t.Errorf("scripts_ran would read %q", got)
	}
	if len(rep.Skipped) != 0 {
		t.Errorf("nothing was skipped, yet the report says %+v", rep.Skipped)
	}
}

// (d) --ignore-scripts alone is the default, in what it does and in what it
// reports.
func TestIgnoreScriptsBehavesExactlyLikeTheDefault(t *testing.T) {
	root, lf := gateTree(t)
	plain, err := RunScripts(lf, ScriptOptions{Root: root})
	if err != nil {
		t.Fatalf("the default run failed: %v", err)
	}
	ignored, err := RunScripts(lf, ScriptOptions{Root: root, Ignore: true})
	if err != nil {
		t.Fatalf("--ignore-scripts failed the install: %v", err)
	}
	if len(ignored.Ran) != 0 || len(plain.Ran) != 0 {
		t.Fatalf("scripts ran: plain %+v, ignored %+v", plain.Ran, ignored.Ran)
	}
	if a, b := ids(plain.SkippedIDs()), ids(ignored.SkippedIDs()); a != b {
		t.Errorf("--ignore-scripts reports %q where the default reports %q", b, a)
	}
	if ran(t, filepath.Join(root, "node_modules", "probe", "marker.txt")) || ran(t, filepath.Join(root, "project-marker.txt")) {
		t.Error("a script ran under --ignore-scripts")
	}
}

// An allowlist and --ignore-scripts together are --ignore-scripts: npm's flag
// says no, and a package that is named anyway does not run.
func TestIgnoreScriptsWinsOverAnAllowlist(t *testing.T) {
	root, lf := gateTree(t)
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"probe"}, AllowAll: true, Ignore: true})
	if err != nil || len(rep.Ran) != 0 {
		t.Fatalf("runs are %+v, err %v", rep.Ran, err)
	}
	if ran(t, filepath.Join(root, "node_modules", "probe", "marker.txt")) {
		t.Error("--ignore-scripts did not stop a named package's script")
	}
}

// The name is the package.json name, case for case: "Probe" is not "probe".
func TestAllowScriptsMatchesTheNameExactly(t *testing.T) {
	root, lf := gateTree(t)
	rep, err := RunScripts(lf, ScriptOptions{Root: root, Allow: []string{"Probe"}})
	if err != nil || len(rep.Ran) != 0 {
		t.Fatalf("runs are %+v, err %v", rep.Ran, err)
	}
	if ran(t, filepath.Join(root, "node_modules", "probe", "marker.txt")) {
		t.Error("--allow-scripts=Probe ran package probe")
	}
	if got := ids(rep.SkippedIDs()); got != "probe@1.2.3,app@1.0.0" {
		t.Errorf("scripts_skipped would read %q", got)
	}
}
