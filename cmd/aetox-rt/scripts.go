package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
)

// scripts.go is `aetox-rt run <script>` and `aetox-rt x <bin>`: the two
// commands whose whole job is somebody else's program.
//
// Both follow what the tools they replace document:
//
//   - npm runs `pre<name>` then `<name>` then `post<name>`
//     (docs.npmjs.com/cli/v11/using-npm/scripts, "Pre & Post Scripts"), passes
//     the line to `/bin/sh` on POSIX and `cmd.exe` on Windows (same page,
//     "Exiting"), puts every `node_modules/.bin` on PATH, and sets
//     npm_lifecycle_event / npm_lifecycle_script / npm_package_json
//     (npm/run-script's make-spawn-args.js).
//   - Bun respects the shebang by default, so `node` inside a script is real
//     Node, and `--bun` is the flag that changes it (bun.com/docs/runtime
//     #bun). Aetox mirrors that shape: `--aetox` is the flag, and the default
//     is the `node` the project already expects.
//   - `bunx` (bun.com/docs/pm/bunx) checks the locally installed package first
//     and only then installs one: `x <bin>` reads `node_modules/.bin` first.
//
// D5 of the brief decides the grants: the project's own scripts are the
// user's, not an agent's, so anything aetox runs for them runs with all of
// them — said once on stderr, never quietly.

// packageJSON is the part of a manifest these commands read.
type packageJSON struct {
	Name    string            `json:"name"`
	Version string            `json:"version"`
	Scripts map[string]string `json:"scripts"`
}

func readPackage(dir string) (*packageJSON, error) {
	b, err := os.ReadFile(filepath.Join(dir, "package.json"))
	if err != nil {
		return nil, err
	}
	var p packageJSON
	if err := json.Unmarshal(b, &p); err != nil {
		return nil, fmt.Errorf("%s: %w", filepath.Join(dir, "package.json"), err)
	}
	return &p, nil
}

// binDirs is every `node_modules/.bin` from `dir` up to the filesystem root,
// nearest first: the package's own dependencies shadow the ones above it, the
// way npm's set-path adds them.
func binDirs(dir string) []string {
	var out []string
	at, err := filepath.Abs(dir)
	if err != nil {
		return out
	}
	for {
		out = append(out, filepath.Join(at, "node_modules", ".bin"))
		parent := filepath.Dir(at)
		if parent == at {
			return out
		}
		at = parent
	}
}

// runShellLine runs one command line the way npm runs a script: `cmd.exe` on
// Windows with `/d /s /c`, `/bin/sh -c` elsewhere.
//
// On Windows the line goes into a one-line .cmd file first. A quoted program
// path cannot survive being handed to cmd.exe as a single argv element — Go
// escapes the quotes as \" and cmd does not undo that for the command name,
// so `x` of a binary under a path with a space failed with
// `'\"D:\…\tsc.cmd\"' is not recognized`. A file has no such ambiguity, and it
// is the same shape the `node_modules/.bin` shims themselves are.
func runShellLine(line, dir string, env []string) error {
	var c *exec.Cmd
	if runtime.GOOS == "windows" {
		f, err := os.CreateTemp("", "aetox-rt-line-*.cmd")
		if err != nil {
			return err
		}
		name := f.Name()
		defer os.Remove(name)
		if _, err := f.WriteString("@echo off\r\n" + line + "\r\n"); err != nil {
			f.Close()
			return err
		}
		if err := f.Close(); err != nil {
			return err
		}
		com := os.Getenv("ComSpec")
		if com == "" {
			com = "cmd.exe"
		}
		// /d: no AutoRun commands; /s: keep the line exactly as given;
		// /c: run it and exit.
		c = exec.Command(com, "/d", "/s", "/c", name)
	} else {
		shell := "/bin/sh"
		if _, err := os.Stat(shell); err != nil {
			shell = "sh"
		}
		c = exec.Command(shell, "-c", line)
	}
	c.Dir = dir
	c.Env = env
	c.Stdin, c.Stdout, c.Stderr = os.Stdin, os.Stdout, os.Stderr
	return c.Run()
}

// shimDir makes the directory `--aetox` puts in front of PATH: a `node` that
// is this binary with all grants, so a script's `node app.js` runs on aetox-rt.
// It is built only when the flag asked for it — the default leaves `node`
// meaning node, which is what Bun documents for the same choice.
func shimDir() (string, error) {
	self, err := os.Executable()
	if err != nil {
		return "", err
	}
	// The shim calls the host binary beside this one, which is the same file
	// that carries `run`: `aetox-rt -A <args>` is the front door's shorthand.
	dir, err := os.MkdirTemp("", "aetox-rt-shim-")
	if err != nil {
		return "", err
	}
	if runtime.GOOS == "windows" {
		line := fmt.Sprintf("@\"%s\" -A %%*\r\n", self)
		if err := os.WriteFile(filepath.Join(dir, "node.cmd"), []byte(line), 0o755); err != nil {
			return "", err
		}
	} else {
		line := fmt.Sprintf("#!/bin/sh\nexec \"%s\" -A \"$@\"\n", self)
		if err := os.WriteFile(filepath.Join(dir, "node"), []byte(line), 0o755); err != nil {
			return "", err
		}
	}
	return dir, nil
}

// scriptEnv is the environment a script runs in: everything this process has,
// npm's own variables for the event, and PATH rebuilt with every
// `node_modules/.bin` (and the `--aetox` shim) in front.
func scriptEnv(dir string, pkg *packageJSON, event, line string, aetox bool) ([]string, error) {
	env := map[string]string{}
	for _, kv := range os.Environ() {
		if i := strings.IndexByte(kv, '='); i > 0 {
			env[kv[:i]] = kv[i+1:]
		}
	}
	env["npm_lifecycle_event"] = event
	env["npm_lifecycle_script"] = line
	if abs, err := filepath.Abs(filepath.Join(dir, "package.json")); err == nil {
		env["npm_package_json"] = abs
	}
	if pkg != nil {
		if pkg.Name != "" {
			env["npm_package_name"] = pkg.Name
		}
		if pkg.Version != "" {
			env["npm_package_version"] = pkg.Version
		}
	}
	parts := binDirs(dir)
	if aetox {
		shim, err := shimDir()
		if err != nil {
			return nil, err
		}
		parts = append([]string{shim}, parts...)
	}
	if old := env["PATH"]; old != "" {
		parts = append(parts, old)
	}
	env["PATH"] = strings.Join(parts, string(os.PathListSeparator))
	if old := env["Path"]; old != "" {
		// Windows keeps a second spelling of the same variable in Go's map when
		// the process was started with it; both have to say the same thing.
		parts2 := binDirs(dir)
		if aetox {
			parts2 = append([]string{parts[0]}, parts2...)
		}
		parts2 = append(parts2, old)
		env["Path"] = strings.Join(parts2, string(os.PathListSeparator))
	}
	out := make([]string, 0, len(env))
	keys := make([]string, 0, len(env))
	for k := range env {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		out = append(out, k+"="+env[k])
	}
	return out, nil
}

// cmdRunScript is `aetox-rt run <script>`: the project's own script, run the
// way npm and Bun run it.
func cmdRunScript(args []string) int {
	fs := newFlagSet("run-script")
	dir := fs.String("dir", "", "the package directory whose scripts are run")
	aetox := fs.Bool("aetox", false, "run `node` in the script on aetox-rt instead of node (Bun's --bun)")
	_ = fs.Parse(args)
	rest := fs.Args()
	if len(rest) == 0 {
		failf("run-script: missing the script name")
		return 2
	}
	name, scriptArgs := rest[0], rest[1:]
	if *dir == "" {
		cwd, err := os.Getwd()
		if err != nil {
			failf("run-script: %v", err)
			return 2
		}
		*dir = cwd
	}
	pkg, err := readPackage(*dir)
	if err != nil {
		failf("run-script: %v", err)
		return 2
	}
	if _, ok := pkg.Scripts[name]; !ok {
		names := make([]string, 0, len(pkg.Scripts))
		for k := range pkg.Scripts {
			names = append(names, k)
		}
		sort.Strings(names)
		failf("run-script: %q is not a script of %s (scripts: %s)", name, *dir, strings.Join(names, ", "))
		return 2
	}
	// D5, said once and on stderr: these are the user's own scripts, and they
	// run with everything — the same sentence Deno's docs use for -A.
	which := "real node"
	if *aetox {
		which = "aetox-rt"
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: %s: the project's own script, all grants (-A) to anything it starts; `node` is %s\n", name, which)
	// npm's order, and the rule that a failing pre-script stops the run.
	for _, event := range []string{"pre" + name, name, "post" + name} {
		cmdLine, ok := pkg.Scripts[event]
		if !ok {
			continue
		}
		if event == name && len(scriptArgs) > 0 {
			cmdLine = cmdLine + " " + strings.Join(scriptArgs, " ")
		}
		env, err := scriptEnv(*dir, pkg, event, cmdLine, *aetox)
		if err != nil {
			failf("run-script: %v", err)
			return 2
		}
		if err := runShellLine(cmdLine, *dir, env); err != nil {
			if ee, ok := err.(*exec.ExitError); ok {
				code := ee.ExitCode()
				if code <= 0 {
					code = 1
				}
				fmt.Fprintf(os.Stderr, "aetox-rt: %s failed (exit %d)\n", event, code)
				return code
			}
			failf("run-script: %s: %v", event, err)
			return 2
		}
	}
	return 0
}

// findBin looks for an executable in `<dir>/node_modules/.bin`, trying the
// extensions Windows uses before the bare name.
func findBin(name string) string {
	var names []string
	if runtime.GOOS == "windows" {
		names = []string{name + ".cmd", name + ".exe", name + ".bat", name + ".ps1", name}
	} else {
		names = []string{name}
	}
	cwd, err := os.Getwd()
	if err != nil {
		return ""
	}
	for _, dir := range binDirs(cwd) {
		for _, n := range names {
			p := filepath.Join(dir, n)
			if st, err := os.Stat(p); err == nil && !st.IsDir() {
				return p
			}
		}
	}
	return ""
}

// cacheProject is where `x <bin>` installs a package it does not have: the
// user's own cache directory, one project per binary, so a second run finds
// what the first one installed (bunx keeps its packages in a global cache for
// the same reason).
func cacheProject(bin string) (string, error) {
	base, err := os.UserCacheDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(base, "aetox-rt", "x", bin), nil
}

// cmdX is `aetox-rt x <bin> [args...]`: run a package's executable from
// `node_modules/.bin`, installing the package first only when it is absent.
func cmdX(args []string) int {
	fs := newFlagSet("x")
	pkgName := fs.String("package", "", "the package to install when the binary's name is not the package's (npx -p)")
	noInstall := fs.Bool("no-install", false, "refuse instead of installing a package that is not here")
	aetox := fs.Bool("aetox", false, "run the binary on aetox-rt instead of node")
	dash := 0
	for i, a := range args {
		if a == "--" {
			dash = i + 1
			break
		}
	}
	_ = fs.Parse(args)
	rest := fs.Args()
	if dash > 0 && dash <= len(args) {
		rest = args[dash:]
	}
	if len(rest) == 0 {
		failf("x: missing the binary to run")
		return 2
	}
	bin, binArgs := rest[0], rest[1:]
	path := findBin(bin)
	installed := ""
	if path == "" {
		if *noInstall {
			failf("x: %q is not in node_modules/.bin, and --no-install was given", bin)
			return 2
		}
		want := bin
		if *pkgName != "" {
			want = *pkgName
		}
		dir, err := cacheProject(bin)
		if err != nil {
			failf("x: %v", err)
			return 2
		}
		if err := os.MkdirAll(dir, 0o755); err != nil {
			failf("x: %v", err)
			return 2
		}
		manifest := filepath.Join(dir, "package.json")
		if _, err := os.Stat(manifest); err != nil {
			body := fmt.Sprintf("{\n  \"name\": \"aetox-rt-x\",\n  \"private\": true,\n  \"dependencies\": {\"%s\": \"latest\"}\n}\n", want)
			if err := os.WriteFile(manifest, []byte(body), 0o644); err != nil {
				failf("x: %v", err)
				return 2
			}
		}
		fmt.Fprintf(os.Stderr, "aetox-rt: x: %q is not installed here; installing %s into %s\n", bin, want, dir)
		// The project's own installer, called and not edited: one implementation
		// of resolve, fetch and link is one place for a bug to live.
		here, _ := os.Getwd()
		if err := os.Chdir(dir); err != nil {
			failf("x: %v", err)
			return 2
		}
		code := cmdInstall(nil)
		_ = os.Chdir(here)
		if code != 0 {
			failf("x: installing %s failed", want)
			return code
		}
		installed = dir
		path = findBin(bin)
		if path == "" {
			// findBin walks from the current directory; the fresh install is
			// somewhere else entirely.
			for _, n := range []string{bin + ".cmd", bin + ".exe", bin + ".ps1", bin} {
				p := filepath.Join(installed, "node_modules", ".bin", n)
				if st, err := os.Stat(p); err == nil && !st.IsDir() {
					path = p
					break
				}
			}
		}
		if path == "" {
			failf("x: %s was installed but has no %q in node_modules/.bin", want, bin)
			return 2
		}
	}
	fmt.Fprintf(os.Stderr, "aetox-rt: x %s: the package's own binary, all grants (-A) to anything it starts\n", bin)
	// The shim decides whether a shebang's `node` is node or aetox-rt, exactly
	// as `run <script>` does.
	env, err := scriptEnv(filepath.Dir(filepath.Dir(filepath.Dir(path))), nil, "x:"+bin, path, *aetox)
	if err != nil {
		failf("x: %v", err)
		return 2
	}
	cwd, _ := os.Getwd()
	if installed != "" {
		cwd = installed
	}
	line := quote(path) + " " + strings.Join(quoteAll(binArgs), " ")
	if err := runShellLine(line, cwd, env); err != nil {
		if ee, ok := err.(*exec.ExitError); ok && ee.ExitCode() > 0 {
			return ee.ExitCode()
		}
		failf("x: %v", err)
		return 2
	}
	return 0
}

// quote puts one argument back the way a shell will read it as one argument.
func quote(s string) string {
	if runtime.GOOS == "windows" {
		return "\"" + s + "\""
	}
	return "'" + strings.ReplaceAll(s, "'", "'\\''") + "'"
}

func quoteAll(args []string) []string {
	out := make([]string, len(args))
	for i, a := range args {
		out[i] = quote(a)
	}
	return out
}
