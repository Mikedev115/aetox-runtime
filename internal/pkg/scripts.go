package pkg

// Lifecycle scripts: the commands a package runs when it is installed.
//
// A registry package may carry preinstall, install and postinstall; the
// project itself runs those plus prepare; a linked directory — a workspace or a
// `file:` package — runs prepare, which is where a workspace builds itself.
//
// None of them runs unless the caller names the package. This is an agent
// runtime: an install an agent performs from a registry must not become that
// registry's code running on the machine. So the default is no lifecycle
// scripts at all — install succeeds, the tree is placed, nothing executes — and
// running them takes an explicit allowlist, --allow-scripts, which names
// packages exactly as their package.json names them (or `*` for every one).
// --ignore-scripts is npm's spelling of the default and stays accepted.
//
// What was skipped is never silent. The report lists every package whose
// scripts were left unrun, with the events it declared, and install prints one
// line naming them; a tree that cannot build itself is explained rather than
// mysterious. The lockfile does not record the decision: npm's v3 shape has no
// place for an install-time choice, and whether scripts run belongs to the
// caller who typed the command, not to the tree under them.
//
// A named script runs confined to what it needs: the working directory is the
// package's own, the environment is a short allowlist rather than the caller's
// (nothing of the shell's secrets reaches a script that was merely installed
// from a registry), output is kept to a bounded buffer, and every script has a
// deadline after which its whole process tree is killed.
//
// On Linux with bubblewrap the confinement is a real boundary and not only that
// list: the script runs inside a rebuilt root — its own mount, pid and network
// namespaces — where the project root and the script's own temporary directory
// are the only writable paths, the system directories are read-only, and every
// other host path is absent rather than permission-checked. A postinstall that
// reads ~/.ssh or $HOME/.npmrc now fails with "No such file or directory", and
// no argument to it changes that. verify/sandbox.sh measures the same boundary;
// .aetox-rt/compete/S2 holds the installer's own proof of it, with the
// unconfined run beside it as the control.
//
// The limits of that boundary are internal/sandbox's and are stated there: it
// is which paths exist, not which files the caller may read (the caller's own
// uid is the sandbox's uid, so a granted directory is readable as itself); a
// toolchain a build needs has to live among the system directories or in the
// project, because anything under $HOME is gone; and the network is off unless
// AETOX_SANDBOX_NET=1 asks for the host's.
//
// Elsewhere — Windows, or a Linux machine without bubblewrap — none of that is
// available, the paragraph before the boundary is the whole of it, and a named
// script runs there as a guardrail rather than a boundary. The installer says so
// in one line the first time a named script runs that way, naming the package,
// that --allow-scripts is why it ran, and what the machine lacked.
// AETOX_SANDBOX_SCRIPTS=0 asks for that behaviour deliberately on a machine
// that can do better.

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
	"sync"
	"time"

	"github.com/aetox/aetox-runtime/internal/sandbox"
)

// ScriptOptions says how scripts may run.
type ScriptOptions struct {
	// Root is the project directory the scripts belong to.
	Root string
	// Timeout bounds one script; zero takes the default.
	Timeout time.Duration
	// Allow names the packages whose lifecycle scripts may run, exactly as
	// each package.json names it and case for case. A package that is not
	// named keeps its scripts unrun: an install is not permission to execute
	// a registry's code.
	Allow []string
	// AllowAll runs every package's scripts, which is what `*` asks for.
	AllowAll bool
	// Ignore leaves every package as it was unpacked, and stands above Allow:
	// it is npm's --ignore-scripts, which is now the default and is kept
	// accepted and harmless.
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
	Version string `json:"version,omitempty"`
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

// ScriptSkip is one package whose lifecycle scripts were left unrun, and the
// events it declared: what a person needs to know that a step was missing and
// which one it was.
type ScriptSkip struct {
	Package string   `json:"package"`
	Version string   `json:"version,omitempty"`
	Scripts []string `json:"scripts"`
}

// ID is the package as the report names it, "name@version".
func (s ScriptSkip) ID() string { return packageID(s.Package, s.Version) }

// ScriptReport is what one install decided and did about lifecycle scripts:
// what ran because the caller named it, and what it left unrun.
type ScriptReport struct {
	Ran     []ScriptRun  `json:"ran,omitempty"`
	Skipped []ScriptSkip `json:"skipped,omitempty"`
}

// RanIDs and SkippedIDs are the packages as install's report names them,
// "name@version", once each and in the order the installer reached them.
func (r ScriptReport) RanIDs() []string {
	out := []string{}
	seen := map[string]bool{}
	for _, run := range r.Ran {
		id := packageID(run.Package, run.Version)
		if seen[id] {
			continue // one package may run three events; it is still one package
		}
		seen[id] = true
		out = append(out, id)
	}
	return out
}

func (r ScriptReport) SkippedIDs() []string {
	out := make([]string, 0, len(r.Skipped))
	for _, s := range r.Skipped {
		out = append(out, s.ID())
	}
	return out
}

// packageID is how a package is named in the report and in install's own line.
// The project itself may have no name; it is still named rather than blank.
func packageID(name, version string) string {
	if name == "" {
		name = "(the project)"
	}
	if version == "" {
		return name
	}
	return name + "@" + version
}

// allows answers whether this package may run its lifecycle scripts.
func (o ScriptOptions) allows(name string) bool {
	if o.Ignore {
		return false
	}
	if o.AllowAll {
		return true
	}
	for _, a := range o.Allow {
		if a == name {
			return true
		}
	}
	return false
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
	Path    string // lockfile key it is known by
	Dir     string // slash path from the project root
	Name    string
	Version string
	Kind    scriptKind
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

// RunScripts runs the lifecycle scripts of the packages the caller named, in
// dependency order, and reports both what ran and what it left unrun.
//
// A package nobody named is not an error and not a silence: its scripts are
// listed as skipped, with the events it declared, so the caller can see what a
// tree it placed will not have done for itself.
//
// The whole run stops at the first failure, as npm does: a package whose build
// did not happen leaves a tree that does not work, and carrying on would only
// make the failure harder to find.
func RunScripts(lf *Lockfile, opt ScriptOptions) (ScriptReport, error) {
	var rep ScriptReport
	if opt.Timeout <= 0 {
		opt.Timeout = defaultScriptTimeout
	}
	if opt.Root == "" {
		return rep, fmt.Errorf("scripts: no project directory")
	}
	for _, p := range scriptPackages(lf, opt.Root) {
		dir := filepath.Join(opt.Root, filepath.FromSlash(p.Dir))
		m, err := readScriptManifest(filepath.Join(dir, "package.json"))
		if err != nil {
			if p.Kind == scriptRoot {
				return rep, err
			}
			opt.logf("skip scripts for %s: %v", p.Path, err)
			continue
		}
		name, version := m.Name, m.Version
		if name == "" {
			name = p.Name
		}
		if version == "" {
			version = p.Version
		}
		events := declaredScripts(scriptsFor(p.Kind), m)
		if len(events) == 0 {
			continue
		}
		if !opt.allows(name) {
			rep.Skipped = append(rep.Skipped, ScriptSkip{Package: name, Version: version, Scripts: events})
			opt.logf("scripts of %s not run: --allow-scripts does not name it", packageID(name, version))
			continue
		}
		for _, event := range events {
			run, err := runScript(dir, name, version, event, strings.TrimSpace(m.Scripts[event]), opt)
			rep.Ran = append(rep.Ran, run)
			if err != nil {
				return rep, fmt.Errorf("%s %s: %v", name, event, err)
			}
		}
	}
	return rep, nil
}

// declaredScripts is the events a package actually declares, in the order npm
// runs them.
func declaredScripts(events []string, m *scriptManifest) []string {
	var out []string
	for _, event := range events {
		if strings.TrimSpace(m.Scripts[event]) != "" {
			out = append(out, event)
		}
	}
	return out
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
			pkgs = append(pkgs, scriptPkg{Path: p, Dir: p, Name: entry.Name, Version: entry.Version, Kind: scriptLink})
			continue
		}
		if entry.Link {
			continue // the directory it points at is the entry that runs
		}
		if entry.Name == "" {
			continue
		}
		pkgs = append(pkgs, scriptPkg{Path: p, Dir: p, Name: entry.Name, Version: entry.Version, Kind: scriptRegistry})
	}
	pkgs = orderByDependency(lf, pkgs)
	pkgs = append(pkgs, scriptPkg{Path: "", Dir: "", Name: lf.Name, Version: lf.Version, Kind: scriptRoot})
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
func runScript(dir, pkgName, version, name, body string, opt ScriptOptions) (ScriptRun, error) {
	run := ScriptRun{Package: pkgName, Version: version, Script: name, Dir: filepath.ToSlash(dir), Command: body}
	start := time.Now()
	tmp, cleanup := scriptTemp(opt.Root, pkgName)
	if cleanup != nil {
		defer cleanup()
	}
	env := scriptEnv(dir, opt.Root, pkgName, name, body, tmp)
	shell, args := scriptCommand(body)
	argv, wrapErr := confineScript(append([]string{shell}, args...), pkgName, dir, opt.Root, tmp, env, opt)
	if wrapErr != nil {
		run.MS = time.Since(start).Milliseconds()
		run.Code = -1
		run.Error = strings.TrimSpace(wrapErr.Error())
		return run, fmt.Errorf("%s %s %s", pkgName, name, run.Error)
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir = dir
	cmd.Env = env
	out := &boundedBuffer{limit: scriptOutputCap}
	cmd.Stdout = out
	cmd.Stderr = out
	if opt.Verbose && opt.Stderr != nil {
		cmd.Stdout = io.MultiWriter(out, opt.Stderr)
		cmd.Stderr = cmd.Stdout
	}
	ownProcessGroup(cmd)
	err := cmd.Start()
	if err == nil {
		// The deadline fires on a goroutine of its own, so what it ends is
		// copied out here, by the goroutine that ran Start: exec.Cmd writes its
		// Process field while it runs and is not safe to read from anywhere
		// else — the timer's read is a data race -race reports.
		target := scriptTarget(cmd)
		timer := time.AfterFunc(opt.Timeout, func() { killTree(target) })
		err = cmd.Wait()
		timer.Stop()
	}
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

// confineScript is the command line one lifecycle script runs under: the shell
// command npm would run, wrapped in the Linux boundary when this machine can
// build one.
//
// The project root and the script's own temporary directory are the only
// writable paths. The system directories are read-only, and every other host
// path is absent from the sandbox rather than refused by a permission check, so
// a postinstall that reaches for ~/.ssh gets "No such file or directory". (When
// the project's own temporary directory cannot be created, scriptTemp hands the
// script the machine's temporary directory instead, and that is granted too: a
// build has to have somewhere to write, and by then the install is failing on
// its own.) The
// network is off unless AETOX_SANDBOX_NET=1 asks for the host's: a build that
// has to fetch something is a decision for the person running install, not one
// a package makes on their behalf.
//
// On a machine with no backend this returns the command line unchanged, and the
// reason it had to is said in the caller's output once per run. A named script
// has to run either way; what must not happen is that it runs unconfined
// quietly.
func confineScript(argv []string, pkgName, dir, root, tmp string, env []string, opt ScriptOptions) ([]string, error) {
	backend, why := scriptBackend()
	if backend != sandbox.Bwrap {
		sayUnconfined(opt, pkgName, why)
		return argv, nil
	}
	write := []string{root}
	if tmp != "" {
		write = append(write, tmp)
	}
	line, wrapped, err := sandbox.Wrap(argv, sandbox.Options{
		Write: write,
		Dir:   dir,
		Env:   env,
		Net:   os.Getenv("AETOX_SANDBOX_NET") == "1",
	})
	if err != nil {
		return nil, err
	}
	if !wrapped {
		sayUnconfined(opt, pkgName, fmt.Errorf("%s has no backend that rebuilds a root", runtime.GOOS))
		return argv, nil
	}
	return line, nil
}

var (
	scriptBackendOnce sync.Once
	scriptBackendKind sandbox.Backend
	scriptBackendWhy  error
)

// scriptBackend answers, once per process, whether a lifecycle script can be
// confined here, and why not when it cannot. The probe builds and runs a real
// sandbox, so it is asked once and remembered rather than once per script.
//
// AETOX_SANDBOX_SCRIPTS=0 is an answer of its own: the machine may well be able
// to confine and the caller said not to. Unshare is not an answer: it takes the
// network and the process table away but leaves the filesystem whole, so a
// script would still read every file the caller can read, which is the one thing
// this is here to stop.
func scriptBackend() (sandbox.Backend, error) {
	scriptBackendOnce.Do(func() {
		if os.Getenv("AETOX_SANDBOX_SCRIPTS") == "0" {
			scriptBackendKind = sandbox.None
			scriptBackendWhy = errors.New("AETOX_SANDBOX_SCRIPTS=0")
			return
		}
		kind, err := sandbox.Available()
		if kind == sandbox.Unshare {
			kind = sandbox.None
			err = errors.New("only unshare is available, which rebuilds no filesystem: a script would still read every file the caller can read")
		}
		scriptBackendKind, scriptBackendWhy = kind, err
	})
	return scriptBackendKind, scriptBackendWhy
}

var sayUnconfinedOnce sync.Once

// sayUnconfined says it once per process, in the caller's own output: a person
// who ran install should learn from that run, and not from a document, that the
// script a package was allowed to run was unconfined and what the machine
// lacked. Nothing reaches this function unless the caller named the package, so
// the line says that too: this is not a general warning about install.
func sayUnconfined(opt ScriptOptions, pkgName string, why error) {
	reason := "the reason is unknown"
	if why != nil {
		reason = why.Error()
	}
	if pkgName == "" {
		pkgName = "the project"
	}
	sayUnconfinedOnce.Do(func() {
		line := fmt.Sprintf("aetox-rt install: %s ran its lifecycle script unconfined, because --allow-scripts named it; this machine gives no boundary: %s", pkgName, reason)
		if opt.Stderr != nil {
			fmt.Fprintln(opt.Stderr, line)
			return
		}
		opt.logf("%s", line)
	})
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
