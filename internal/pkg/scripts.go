package pkg

// Lifecycle scripts: the commands a package runs when it is installed.
//
// A registry package may carry preinstall, install and postinstall; the
// project itself runs those plus prepare; a linked directory — a workspace or a
// `file:` package — runs prepare, which is where a workspace builds itself.
//
// They are run confined to what they need: the working directory is the
// package's own, the environment is a short allowlist rather than the caller's
// (nothing of the shell's secrets reaches a script that was merely installed
// from a registry), output is kept to a bounded buffer, and every script has a
// deadline after which its whole process tree is killed. That is the sandbox
// this installer can honestly promise without a container; --ignore-scripts
// skips them all.

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"time"
)

// ScriptOptions says how scripts may run.
type ScriptOptions struct {
	// Root is the project directory the scripts belong to.
	Root string
	// Timeout bounds one script; zero takes the default.
	Timeout time.Duration
	// Ignore skips every script, leaving the package as it was unpacked.
	Ignore bool
	// Log receives one line per script that runs; nil is silent.
	Log func(format string, a ...any)
	// Stderr receives a script's output when it fails, or when Log is verbose.
	Stderr io.Writer
	// Verbose also streams the output of scripts that pass.
	Verbose bool
}

// ScriptRun is one script's outcome, as the report carries it: which package,
// which lifecycle event, how long, the exit code, and the end of what it said.
type ScriptRun struct {
	Package string `json:"package"`
	Script  string `json:"script"`
	Dir     string `json:"dir"`
	Command string `json:"command,omitempty"`
	MS      int64  `json:"ms"`
	Code    int    `json:"code"`
	OK      bool   `json:"ok"`
	Error   string `json:"error,omitempty"`
	// Stderr is the last lines the script wrote, which is where its failure is
	// explained. It is kept for a passing script too, in case a warning there
	// matters later.
	Stderr string `json:"stderr,omitempty"`
}

// stderrLines is how much of a script's own words the report keeps: npm shows
// a screenful, and twenty lines is what a failure usually needs.
const stderrLines = 20

// defaultScriptTimeout bounds one lifecycle script. npm has none, and a package
// whose install script hangs would otherwise hang the installer with it.
const defaultScriptTimeout = 300 * time.Second

// scriptOutputCap is how much of a script's output is kept for the failure
// message: enough to say what broke, not enough to fill a report.
const scriptOutputCap = 64 << 10

// scriptPkg is one package that may have scripts to run.
type scriptPkg struct {
	Path string // lockfile key it is known by
	Dir  string // slash path from the project root
	Name string
	Kind scriptKind
}

type scriptKind int

const (
	scriptRegistry scriptKind = iota
	scriptLink
	scriptRoot
)

// scriptManifest is the part of a package.json the script runner reads.
type scriptManifest struct {
	Name    string            `json:"name"`
	Version string            `json:"version"`
	Scripts map[string]string `json:"scripts"`
}

// RunScripts runs the lifecycle scripts the installed packages ask for, in
// dependency order, and returns one result per script that ran.
//
// The whole run stops at the first failure, as npm does: a package whose build
// did not happen leaves a tree that does not work, and carrying on would only
// make the failure harder to find.
func RunScripts(lf *Lockfile, opt ScriptOptions) ([]ScriptRun, error) {
	if opt.Ignore {
		return nil, nil
	}
	if opt.Timeout <= 0 {
		opt.Timeout = defaultScriptTimeout
	}
	if opt.Root == "" {
		return nil, fmt.Errorf("scripts: no project directory")
	}
	pkgs := scriptPackages(lf, opt.Root)
	var runs []ScriptRun
	for _, p := range pkgs {
		dir := filepath.Join(opt.Root, filepath.FromSlash(p.Dir))
		m, err := readScriptManifest(filepath.Join(dir, "package.json"))
		if err != nil {
			if p.Kind == scriptRoot {
				return runs, err
			}
			opt.logf("skip scripts for %s: %v", p.Path, err)
			continue
		}
		if m.Name == "" {
			m.Name = p.Name
		}
		for _, name := range scriptsFor(p.Kind) {
			body := strings.TrimSpace(m.Scripts[name])
			if body == "" {
				continue
			}
			run, err := runScript(dir, m.Name, name, body, opt)
			runs = append(runs, run)
			if err != nil {
				return runs, fmt.Errorf("%s %s: %v", m.Name, name, err)
			}
		}
	}
	return runs, nil
}

func (o ScriptOptions) logf(format string, a ...any) {
	if o.Log != nil {
		o.Log(format, a...)
	}
}

// scriptsFor is the set of lifecycle scripts each kind of package runs, in the
// order npm runs them.
func scriptsFor(k scriptKind) []string {
	switch k {
	case scriptRoot:
		return []string{"preinstall", "install", "postinstall", "prepare"}
	case scriptLink:
		return []string{"prepare"}
	}
	return []string{"preinstall", "install", "postinstall"}
}

// scriptPackages lists the packages whose scripts may run, dependencies first
// and the project itself last.
func scriptPackages(lf *Lockfile, root string) []scriptPkg {
	var pkgs []scriptPkg
	seenDir := map[string]bool{}
	for _, p := range lf.Paths() {
		entry := lf.Packages[p]
		if entry == nil {
			continue
		}
		if !installPath(p) {
			// A workspace directory: its own entry, and the package that runs
			// prepare. It is described here rather than linked.
			if entry.Name == "" || seenDir[p] {
				continue
			}
			seenDir[p] = true
			pkgs = append(pkgs, scriptPkg{Path: p, Dir: p, Name: entry.Name, Kind: scriptLink})
			continue
		}
		if entry.Link {
			continue // the directory it points at is the entry that runs
		}
		if entry.Name == "" {
			continue
		}
		pkgs = append(pkgs, scriptPkg{Path: p, Dir: p, Name: entry.Name, Kind: scriptRegistry})
	}
	pkgs = orderByDependency(lf, pkgs)
	pkgs = append(pkgs, scriptPkg{Path: "", Dir: "", Name: lf.Name, Kind: scriptRoot})
	return pkgs
}

// orderByDependency sorts packages so that a package runs after everything it
// depends on: a native addon has to be built before the package that loads it.
// rank is the longest chain of dependencies below a package, which is the order
// npm's installer works in as well.
func orderByDependency(lf *Lockfile, pkgs []scriptPkg) []scriptPkg {
	byDir := make(map[string]scriptPkg, len(pkgs))
	for _, p := range pkgs {
		byDir[p.Dir] = p
	}
	rank := map[string]int{}
	var depth func(dir string, seen map[string]bool) int
	depth = func(dir string, seen map[string]bool) int {
		if r, ok := rank[dir]; ok {
			return r
		}
		if seen[dir] {
			return 0 // a cycle; the entry above it is already being counted
		}
		seen[dir] = true
		entry := lf.Packages[dir]
		best := 0
		if entry != nil {
			names := make([]string, 0, len(entry.Dependencies))
			for name := range entry.Dependencies {
				names = append(names, name)
			}
			sort.Strings(names)
			for _, name := range names {
				dep := lf.answer(dir, name)
				if dep == nil || !installPath(depPathOf(lf, dir, name)) {
					continue
				}
				if _, ok := byDir[depPathOf(lf, dir, name)]; !ok {
					continue
				}
				if d := depth(depPathOf(lf, dir, name), seen); d+1 > best {
					best = d + 1
				}
			}
		}
		delete(seen, dir)
		rank[dir] = best
		return best
	}
	out := append([]scriptPkg(nil), pkgs...)
	for _, p := range out {
		depth(p.Dir, map[string]bool{})
	}
	sort.SliceStable(out, func(i, j int) bool {
		ri, rj := rank[out[i].Dir], rank[out[j].Dir]
		if ri != rj {
			return ri < rj // dependencies first
		}
		return out[i].Dir < out[j].Dir
	})
	return out
}

// depPathOf is the install path that answers name for the package at dir, which
// is the nested copy when there is one and the hoisted copy otherwise.
func depPathOf(lf *Lockfile, dir, name string) string {
	if dir != "" {
		if p := dir + "/node_modules/" + name; lf.Packages[p] != nil {
			return p
		}
	}
	return "node_modules/" + name
}

func readScriptManifest(p string) (*scriptManifest, error) {
	b, err := os.ReadFile(p)
	if err != nil {
		return nil, fmt.Errorf("read %s: %v", p, err)
	}
	var m scriptManifest
	if err := json.Unmarshal(b, &m); err != nil {
		return nil, fmt.Errorf("%s is not JSON: %v", p, err)
	}
	return &m, nil
}

// runScript runs one script in its package's directory and reports what
// happened. A non-zero exit is an error; the output is kept for the message.
func runScript(dir, pkgName, name, body string, opt ScriptOptions) (ScriptRun, error) {
	run := ScriptRun{Package: pkgName, Script: name, Dir: filepath.ToSlash(dir), Command: body}
	start := time.Now()
	shell, args := scriptCommand(body)
	cmd := exec.Command(shell, args...)
	cmd.Dir = dir
	tmp, cleanup := scriptTemp(opt.Root, pkgName)
	if cleanup != nil {
		defer cleanup()
	}
	cmd.Env = scriptEnv(dir, opt.Root, pkgName, name, body, tmp)
	out := &boundedBuffer{limit: scriptOutputCap}
	cmd.Stdout = out
	cmd.Stderr = out
	if opt.Verbose && opt.Stderr != nil {
		cmd.Stdout = io.MultiWriter(out, opt.Stderr)
		cmd.Stderr = cmd.Stdout
	}
	timer := time.AfterFunc(opt.Timeout, func() { killTree(cmd) })
	err := cmd.Run()
	timer.Stop()
	run.MS = time.Since(start).Milliseconds()
	run.Stderr = lastLines(out.String(), stderrLines)
	if err != nil {
		var exit *exec.ExitError
		if errors.As(err, &exit) {
			run.Code = exit.ExitCode()
			run.Error = fmt.Sprintf("exited with code %d", run.Code)
		} else {
			run.Code = -1
			run.Error = strings.TrimSpace(err.Error())
		}
		if run.Stderr != "" && opt.Stderr != nil {
			fmt.Fprintf(opt.Stderr, "aetox-rt install: %s %s failed: %s\n%s\n", pkgName, name, run.Error, run.Stderr)
		}
		return run, fmt.Errorf("%s %s %s (%dms)", pkgName, name, run.Error, run.MS)
	}
	run.OK = true
	opt.logf("ran %s %s (%dms)%s", pkgName, name, run.MS, firstLine(run.Stderr))
	return run, nil
}

// lastLines keeps the end of what a script wrote: the lines a person reads to
// see why it failed. A script that wrote nothing gives "".
func lastLines(s string, n int) string {
	s = strings.TrimRight(s, "\r\n")
	if s == "" {
		return ""
	}
	lines := strings.Split(s, "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	out := make([]string, 0, len(lines))
	for _, l := range lines {
		out = append(out, strings.TrimRight(l, "\r"))
	}
	return strings.Join(out, "\n")
}

// scriptTemp gives a script a temporary directory of its own, under the
// project, and removes it afterwards: a build that spills into TMPDIR leaves
// nothing behind in the caller's.
func scriptTemp(root, pkgName string) (string, func()) {
	base := filepath.Join(root, ".aetox-rt", "tmp", "scripts")
	if err := os.MkdirAll(base, 0o755); err != nil {
		return os.TempDir(), nil
	}
	dir, err := os.MkdirTemp(base, sanitizePath(pkgName)+"-")
	if err != nil {
		return os.TempDir(), nil
	}
	return dir, func() { os.RemoveAll(dir) }
}

// sanitizePath makes a package name safe to use as a directory name.
func sanitizePath(name string) string {
	var b strings.Builder
	for _, r := range name {
		switch {
		case r >= 'a' && r <= 'z', r >= 'A' && r <= 'Z', r >= '0' && r <= '9', r == '-', r == '_', r == '.':
			b.WriteRune(r)
		default:
			b.WriteByte('_')
		}
	}
	if b.Len() == 0 {
		return "package"
	}
	return b.String()
}

// scriptCommand wraps a script body in the shell npm uses: cmd.exe on Windows,
// /bin/sh everywhere else.
func scriptCommand(body string) (string, []string) {
	if runtime.GOOS == "windows" {
		return "cmd.exe", []string{"/d", "/s", "/c", body}
	}
	return "/bin/sh", []string{"-c", body}
}

// scriptEnv is the environment a lifecycle script gets: what a build needs to
// find its tools and its own temporary directory, and nothing else. The
// caller's own environment is not passed through, so a token in the shell that
// ran install does not reach a script the registry supplied; and the temporary
// directory is the script's own, not the machine's.
func scriptEnv(pkgDir, root, pkgName, event, body, tmp string) []string {
	env := []string{
		"INIT_CWD=" + root,
		"npm_lifecycle_event=" + event,
		"npm_lifecycle_script=" + body,
		"npm_package_name=" + pkgName,
		"npm_config_user_agent=aetox-rt",
		"PATH=" + binPaths(pkgDir, root),
	}
	if tmp != "" {
		env = append(env, "TEMP="+tmp, "TMP="+tmp, "TMPDIR="+tmp)
	}
	if runtime.GOOS == "windows" {
		env = append(env, "PATHEXT=.COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC")
	}
	for _, name := range envAllowlist() {
		if v := os.Getenv(name); v != "" {
			env = append(env, name+"="+v)
		}
	}
	return env
}

// envAllowlist names what a script may inherit from the caller: the platform's
// own paths and temporary directories, never credentials or configuration.
func envAllowlist() []string {
	if runtime.GOOS == "windows" {
		return []string{
			"SystemRoot", "SystemDrive", "windir", "COMSPEC", "ComSpec", "PATHEXT",
			"USERPROFILE", "HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA",
			"PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMDATA",
			"NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS",
		}
	}
	return []string{
		"HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "SHELL", "TZ",
		"LD_LIBRARY_PATH", "PYTHON", "PYTHONPATH",
	}
}

// binPaths is the PATH a script sees: the package's own node_modules/.bin and
// the project's, ahead of the machine's, so a script that calls a build tool
// gets the version the project installed.
func binPaths(pkgDir, root string) string {
	sep := string(os.PathListSeparator)
	var parts []string
	for _, dir := range []string{
		filepath.Join(pkgDir, "node_modules", ".bin"),
		filepath.Join(root, "node_modules", ".bin"),
	} {
		if _, err := os.Stat(dir); err == nil {
			parts = append(parts, dir)
		}
	}
	if p := os.Getenv("PATH"); p != "" {
		parts = append(parts, p)
	}
	return strings.Join(parts, sep)
}

// boundedBuffer keeps the last limit bytes written to it.
type boundedBuffer struct {
	buf   bytes.Buffer
	limit int
}

func (b *boundedBuffer) Write(p []byte) (int, error) {
	n := len(p)
	b.buf.Write(p)
	if b.buf.Len() > b.limit {
		b.buf.Next(b.buf.Len() - b.limit)
	}
	return n, nil
}

func (b *boundedBuffer) String() string { return b.buf.String() }
func (b *boundedBuffer) Len() int       { return b.buf.Len() }

// tail keeps the end of a script's output, which is where the error is.
func tail(s string, max int) string {
	if len(s) <= max {
		return s
	}
	return "…" + s[len(s)-max:]
}

func firstLine(s string) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return ""
	}
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		return ": " + strings.TrimSpace(strings.SplitN(s, "\n", 2)[0])
	}
	return ": " + s
}
