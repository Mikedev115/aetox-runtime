package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
)

// Package scripts and package binaries: `aetox-rt run <script>` and
// `aetox-rt x <bin>`, the two commands that make this runtime usable as the
// thing a person types instead of `npm run` / `npx` (or `bun run` / `bunx`).
//
// The order and the environment are npm's, read from
// https://docs.npmjs.com/cli/v10/using-npm/scripts, and the `node` inside a
// script is Bun's documented default
// (https://bun.com/docs/cli/run#bun): a CLI marked `#!/usr/bin/env node` runs
// under **node**, and `--aetox` — the mirror of `bun --bun` — is what puts this
// runtime there instead. Both decisions are written down with their sources in
// docs/notes/2026-12-10-S-stdio.md.

// lifecycle is one stage of a script's run: the name npm would report and the
// command line it would hand to the shell.
type lifecycle struct {
	event string
	line  string
}

// manifest is the part of package.json this file reads. Everything is a
// json.RawMessage-free string because npm's environment flattens values, and a
// script only ever needs the name and the version.
type manifest struct {
	Name    string            `json:"name"`
	Version string            `json:"version"`
	Scripts map[string]string `json:"scripts"`
}

// findManifest walks up from dir to the first package.json, the way every
// package manager resolves one, and answers its path and contents.
func findManifest(dir string) (string, *manifest, error) {
	for {
		p := filepath.Join(dir, "package.json")
		if b, err := os.ReadFile(p); err == nil {
			var m manifest
			if err := json.Unmarshal(b, &m); err != nil {
				return p, nil, fmt.Errorf("%s: %w", p, err)
			}
			return p, &m, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", nil, fmt.Errorf("no package.json here or in any parent directory")
		}
		dir = parent
	}
}

// binDirs is every node_modules/.bin from dir up to the root, nearest first:
// npm prepends them all, so a workspace's own bin wins over the root's.
func binDirs(dir string) []string {
	var out []string
	for {
		out = append(out, filepath.Join(dir, "node_modules", ".bin"))
		parent := filepath.Dir(dir)
		if parent == dir {
			return out
		}
		dir = parent
	}
}

// shellCommand is the shell npm runs a script line in. On Windows that is
// cmd.exe with the flags Node's own `child_process.exec` uses (`/d` skips the
// AutoRun commands, `/s` makes the quoting one string, `/c` runs and exits); on
// POSIX it is `sh -c`, which is the line the npm docs write down.
func shellCommand(line string) *exec.Cmd {
	if runtime.GOOS == "windows" {
		return exec.Command("cmd.exe", "/d", "/s", "/c", line)
	}
	return exec.Command("sh", "-c", line)
}

// scriptEnv is the environment npm gives a script: the PATH with every
// node_modules/.bin prepended, plus the four variables the docs name
// (`npm_package_name`, `npm_package_version`, `npm_package_json`,
// `npm_lifecycle_event`) and INIT_CWD, which is where the person was standing.
func scriptEnv(cwd, manifestPath string, m *manifest, event string, extraPath []string) []string {
	dirs := append([]string{}, extraPath...)
	dirs = append(dirs, binDirs(cwd)...)
	path := strings.Join(dirs, string(os.PathListSeparator))
	if old := os.Getenv("PATH"); old != "" {
		path = path + string(os.PathListSeparator) + old
	}
	env := []string{}
	for _, kv := range os.Environ() {
		if strings.HasPrefix(kv, "PATH=") {
			continue
		}
		env = append(env, kv)
	}
	env = append(env, "PATH="+path)
	if m != nil {
		env = append(env,
			"npm_package_name="+m.Name,
			"npm_package_version="+m.Version,
			"npm_package_json="+manifestPath,
		)
	}
	env = append(env, "npm_lifecycle_event="+event, "INIT_CWD="+cwd)
	return env
}

// cmdRunScript is `aetox-rt run-script <name> [-- args...]`, which is what
// `aetox-rt run <name>` forwards to when the name is a package.json script and
// not a file.
//
// npm's order, from the Life Cycle Operation Order table: pre<name>, <name>,
// post<name>. A stage that fails stops the run — npm aborts there and so does
// this, because a post script that runs after a failed one is a report of
// success nobody earned.
func cmdRunScript(args []string) int {
	fs := newFlagSet("run-script")
	useAetox := fs.Bool("aetox", false, "run node inside the script with aetox-rt instead of node (bun's --bun)")
	if err := fs.Parse(args); err != nil {
		failf("run-script: %v", err)
		return 2
	}
	rest := fs.Args()
	if len(rest) == 0 {
		failf("run-script: missing <script>")
		return 2
	}
	name, scriptArgs := rest[0], rest[1:]
	cwd, err := os.Getwd()
	if err != nil {
		failf("run-script: %v", err)
		return 2
	}
	manifestPath, m, err := findManifest(cwd)
	if err != nil {
		failf("run-script: %v", err)
		return 2
	}
	line, ok := m.Scripts[name]
	if !ok {
		// The list is what a person needs: bun run with no noun prints it, and
		// a name that is not there is the same question.
		failf("run-script: no script %q in %s", name, manifestPath)
		for k := range m.Scripts {
			fmt.Fprintf(os.Stderr, "  %s\n", k)
		}
		return 1
	}
	stages := []lifecycle{}
	if pre, ok := m.Scripts["pre"+name]; ok {
		stages = append(stages, lifecycle{"pre" + name, pre})
	}
	stages = append(stages, lifecycle{name, line})
	if post, ok := m.Scripts["post"+name]; ok {
		stages = append(stages, lifecycle{"post" + name, post})
	}
	extraPath, cleanup := aetoxShim(*useAetox)
	defer cleanup()
	// D5: a person's own script runs with everything granted, said once, on the
	// error stream where it cannot be mistaken for the program's output.
	fmt.Fprintf(os.Stderr, "aetox-rt: run-script %q: runs with all grants%s\n",
		name, map[bool]string{true: "; node inside it is aetox-rt (--aetox)"}[*useAetox])
	for _, st := range stages {
		full := st.line
		if len(scriptArgs) > 0 {
			// npm appends what came after `--`; so does this, quoted for the
			// shell it is about to be handed to.
			quoted := make([]string, 0, len(scriptArgs))
			for _, a := range scriptArgs {
				quoted = append(quoted, shellQuote(a))
			}
			full = full + " " + strings.Join(quoted, " ")
		}
		cmd := shellCommand(full)
		cmd.Dir = cwd
		cmd.Env = scriptEnv(cwd, manifestPath, m, st.event, extraPath)
		cmd.Stdin = os.Stdin
		cmd.Stdout = os.Stdout
		cmd.Stderr = os.Stderr
		if err := cmd.Run(); err != nil {
			if ee, ok := err.(*exec.ExitError); ok {
				return ee.ExitCode()
			}
			failf("run-script: %s: %v", st.event, err)
			return 2
		}
	}
	return 0
}

// cmdX is `aetox-rt x <bin> [args...]`: the bin from node_modules/.bin when the
// project has it, and otherwise the package installed into a cache project and
// the bin run from there — bunx's rule, "checks for a locally installed package
// first, then falls back to auto-installing it from npm"
// (https://bun.com/docs/pm/bunx).
func cmdX(args []string) int {
	fs := newFlagSet("x")
	useAetox := fs.Bool("aetox", false, "run a #!/usr/bin/env node bin with aetox-rt instead of node (bun's --bun)")
	noInstall := fs.Bool("no-install", false, "do not install a package that is not in node_modules")
	pkgName := fs.String("p", "", "package to install when the binary's name is not the package's")
	pkgLong := fs.String("package", "", "package to install when the binary's name is not the package's")
	if err := fs.Parse(args); err != nil {
		failf("x: %v", err)
		return 2
	}
	rest := fs.Args()
	if len(rest) == 0 {
		failf("x: missing <bin>")
		return 2
	}
	bin, binArgs := rest[0], rest[1:]
	cwd, err := os.Getwd()
	if err != nil {
		failf("x: %v", err)
		return 2
	}
	extraPath, cleanup := aetoxShim(*useAetox)
	defer cleanup()
	fmt.Fprintf(os.Stderr, "aetox-rt: x %q: runs with all grants%s\n",
		bin, map[bool]string{true: "; node inside it is aetox-rt (--aetox)"}[*useAetox])
	path, err := findBin(cwd, bin)
	if err != nil {
		if *noInstall {
			failf("x: %s", err)
			return 1
		}
		pkgName := *pkgName
		if pkgName == "" {
			pkgName = *pkgLong
		}
		if pkgName == "" {
			pkgName = bin
		}
		if path, err = installBin(pkgName, bin); err != nil {
			failf("x: %v", err)
			return 1
		}
	}
	manifestPath, m, _ := findManifest(cwd)
	cmd := runBin(path, binArgs)
	cmd.Dir = cwd
	env := scriptEnv(cwd, manifestPath, m, "npx", extraPath)
	if manifestPath == "" {
		// No manifest above us: the environment is only the shell's.
		env = scriptEnv(cwd, "", nil, "npx", extraPath)
	}
	cmd.Env = env
	cmd.Stdin = os.Stdin
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		if ee, ok := err.(*exec.ExitError); ok {
			return ee.ExitCode()
		}
		failf("x: %s: %v", path, err)
		return 2
	}
	return 0
}

// runBin is the command that runs a resolved bin. A `.cmd`/`.bat` is a cmd.exe
// script and cannot be started as an image, so it goes through the shell with
// the arguments quoted the way Windows expects; everything else is executed
// directly.
func runBin(path string, args []string) *exec.Cmd {
	ext := strings.ToLower(filepath.Ext(path))
	if runtime.GOOS == "windows" && (ext == ".cmd" || ext == ".bat") {
		line := shellQuote(path)
		for _, a := range args {
			line += " " + shellQuote(a)
		}
		return exec.Command("cmd.exe", "/d", "/s", "/c", line)
	}
	return exec.Command(path, args...)
}

// findBin resolves a bin name against every node_modules/.bin up the tree.
// Windows keeps four spellings for one command; the order below is the one that
// runs, because `.cmd` is what npm writes for a JS bin and `.exe` for a native
// one, and the extensionless sh file is for msys.
func findBin(cwd, name string) (string, error) {
	exts := []string{""}
	if runtime.GOOS == "windows" {
		exts = []string{".cmd", ".exe", ".bat", ""}
	}
	tried := 0
	for _, dir := range binDirs(cwd) {
		for _, ext := range exts {
			p := filepath.Join(dir, name+ext)
			st, err := os.Stat(p)
			if err != nil || st.IsDir() {
				continue
			}
			tried++
			return p, nil
		}
	}
	return "", fmt.Errorf("%s is not in node_modules/.bin (looked in %d directories)", name, len(binDirs(cwd)))
}

// installBin puts `pkgName` into a cache project and answers the bin's path in
// it. The package manager is this repo's own (`internal/pkg`, through
// `cmdInstall`), called and not edited: the same resolver, the same lockfile,
// the same store, so a bin run this way is the bin a project would install.
func installBin(pkgName, bin string) (string, error) {
	cache, err := os.UserCacheDir()
	if err != nil {
		return "", err
	}
	dir := filepath.Join(cache, "aetox-rt", "x", sanitize(pkgName))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	manifestPath := filepath.Join(dir, "package.json")
	if _, err := os.Stat(manifestPath); err != nil {
		body := fmt.Sprintf("{\n  \"name\": \"aetox-rt-x\",\n  \"private\": true,\n  \"dependencies\": {\n    %q: \"*\"\n  }\n}\n", pkgName)
		if err := os.WriteFile(manifestPath, []byte(body), 0o644); err != nil {
			return "", err
		}
	}
	prev, err := os.Getwd()
	if err != nil {
		return "", err
	}
	if err := os.Chdir(dir); err != nil {
		return "", err
	}
	code := cmdInstall(nil)
	if err := os.Chdir(prev); err != nil {
		return "", err
	}
	if code != 0 {
		return "", fmt.Errorf("installing %s into %s failed (exit %d)", pkgName, dir, code)
	}
	return findBin(dir, bin)
}

// sanitize makes a package name safe as one directory name: a scope's slash is
// not a separator here, it is part of what the package is called.
func sanitize(name string) string {
	return strings.NewReplacer("/", "+", "\\", "+", ":", "_", "@", "").Replace(name)
}

// aetoxShim puts a `node` on the PATH that is this runtime, for `--aetox`.
//
// The shim is a real file because that is what a script's shell looks up: a
// `node.cmd` on Windows and a `node` script elsewhere, both calling this
// executable with `run -A --`, which is `node <file> <args>` with every grant.
// Nothing is written when the flag is not given.
func aetoxShim(on bool) ([]string, func()) {
	if !on {
		return nil, func() {}
	}
	dir, err := os.MkdirTemp("", "aetox-node-")
	if err != nil {
		return nil, func() {}
	}
	exe, err := os.Executable()
	if err != nil {
		os.RemoveAll(dir)
		return nil, func() {}
	}
	if runtime.GOOS == "windows" {
		body := "@echo off\r\n\"" + exe + "\" run -A -- %*\r\n"
		_ = os.WriteFile(filepath.Join(dir, "node.cmd"), []byte(body), 0o755)
	} else {
		body := "#!/bin/sh\nexec \"" + exe + "\" run -A -- \"$@\"\n"
		_ = os.WriteFile(filepath.Join(dir, "node"), []byte(body), 0o755)
	}
	return []string{dir}, func() { os.RemoveAll(dir) }
}

// shellQuote wraps an argument so the shell it is handed to sees one word. On
// POSIX that is single quotes with the inner ones escaped; on Windows it is the
// double-quote rule cmd.exe and CommandLineToArgvW agree on.
func shellQuote(s string) string {
	if s == "" {
		return `""`
	}
	if runtime.GOOS == "windows" {
		if !strings.ContainsAny(s, " \t\"&|<>^") {
			return s
		}
		var b strings.Builder
		b.WriteByte('"')
		for _, r := range s {
			if r == '"' {
				b.WriteString(`\"`)
				continue
			}
			b.WriteRune(r)
		}
		b.WriteByte('"')
		return b.String()
	}
	if !strings.ContainsAny(s, " \t\n\"'\\$&|;<>()*?[]#~=%") {
		return s
	}
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}
