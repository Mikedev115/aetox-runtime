package sandbox

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

// needLinux skips a test that is about the Linux command line: off Linux,
// Wrap is the documented no-op and there is no line to inspect.
func needLinux(t *testing.T) {
	t.Helper()
	if runtime.GOOS != "linux" {
		t.Skip("the command line is a Linux thing; off Linux Wrap is a no-op (TestWrapNoopOffLinux)")
	}
}

// index finds a flag in a built line.
func index(line []string, flag string) int {
	for i, s := range line {
		if s == flag {
			return i
		}
	}
	return -1
}

func TestWrapShape(t *testing.T) {
	needLinux(t)
	grant := t.TempDir()
	line, wrapped, err := Wrap([]string{"/bin/sh", "-c", "true"},
		Options{Write: []string{grant}, Dir: grant, Env: []string{"A=1", "B=two"}})
	if err != nil {
		t.Fatalf("Wrap: %v", err)
	}
	if !wrapped {
		t.Fatalf("Wrap did not wrap on %s", runtime.GOOS)
	}
	if line[0] != "bwrap" {
		t.Errorf("first word is %q, want bwrap", line[0])
	}
	if line[1] != "--die-with-parent" {
		t.Errorf("second word is %q, want --die-with-parent", line[1])
	}
	for _, flag := range []string{"--unshare-pid", "--unshare-net", "--new-session", "--dev", "--proc"} {
		if index(line, flag) < 0 {
			t.Errorf("%s is missing: %v", flag, line)
		}
	}
	if i := index(line, "--tmpfs"); i < 0 || line[i+1] != "/" {
		t.Errorf("--tmpfs / is missing or does not come first in the root: %v", line)
	}
	// Every system directory the host has is bound read-only at its own path,
	// and comes before the writable grants so a grant can override one.
	firstRo, firstBind := index(line, "--ro-bind"), index(line, "--bind")
	if firstRo < 0 || firstBind < 0 || firstRo > firstBind {
		t.Errorf("read-only binds (%d) must come before writable ones (%d): %v", firstRo, firstBind, line)
	}
	for _, d := range systemDirs {
		if fi, err := os.Stat(d); err != nil || !fi.IsDir() {
			continue
		}
		if i := index(line, "--ro-bind"); !hasPair(line, "--ro-bind", d, d) {
			t.Errorf("system directory %s is not bound read-only at %s (first --ro-bind at %d): %v", d, d, i, line)
		}
	}
	if !hasPair(line, "--bind", grant, grant) {
		t.Errorf("the writable grant is not bound at its own path: %v", line)
	}
	if i := index(line, "--"); i < 0 || i != len(line)-4 || line[i+1] != "/bin/sh" || line[i+2] != "-c" {
		t.Errorf("the command must follow a -- as the last thing in the line: %v", line)
	}
	if i := index(line, "--chdir"); i < 0 || line[i+1] != grant {
		t.Errorf("--chdir is missing: %v", line)
	}
	if i := index(line, "--clearenv"); i < 0 {
		t.Errorf("--clearenv is missing when Env is set: %v", line)
	}
	if !hasPair(line, "--setenv", "A", "1") || !hasPair(line, "--setenv", "B", "two") {
		t.Errorf("--setenv does not carry the environment: %v", line)
	}
	if index(line, "--unshare-user") >= 0 {
		t.Errorf("Wrap does not pass --unshare-user: %v", line)
	}
}

// hasPair reports whether a flag appears with exactly these two arguments.
func hasPair(line []string, flag, a, b string) bool {
	for i := 0; i+2 < len(line); i++ {
		if line[i] == flag && line[i+1] == a && line[i+2] == b {
			return true
		}
	}
	return false
}

func TestWrapNetworkGrant(t *testing.T) {
	needLinux(t)
	line, _, err := Wrap([]string{"/bin/true"}, Options{Net: true})
	if err != nil {
		t.Fatalf("Wrap: %v", err)
	}
	if index(line, "--unshare-net") >= 0 {
		t.Errorf("--unshare-net must be absent when the network is granted: %v", line)
	}
	line, _, err = Wrap([]string{"/bin/true"}, Options{})
	if err != nil {
		t.Fatalf("Wrap: %v", err)
	}
	if index(line, "--unshare-net") < 0 {
		t.Errorf("--unshare-net must be there by default: %v", line)
	}
}

func TestWrapNoCommand(t *testing.T) {
	if _, _, err := Wrap(nil, Options{}); err == nil || !strings.Contains(err.Error(), "no command") {
		t.Fatalf("Wrap(nil) = %v, want an error saying there is no command", err)
	}
}

func TestWrapRefusesWhatCannotBeABoundary(t *testing.T) {
	needLinux(t)
	dir := t.TempDir()
	cases := []struct {
		name string
		argv []string
		opts Options
		want string
	}{
		{"relative grant", []string{"/bin/true"}, Options{Write: []string{"relative/dir"}}, "not absolute"},
		{"missing grant", []string{"/bin/true"}, Options{Write: []string{"/nonexistent/grant"}}, "no such file"},
		{"host root as a grant", []string{"/bin/true"}, Options{Write: []string{"/"}}, "not a boundary"},
		{"bad environment", []string{"/bin/true"}, Options{Env: []string{"NOEQUALS"}}, "not K=V"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			if _, _, err := Wrap(c.argv, c.opts); err == nil || !strings.Contains(err.Error(), c.want) {
				t.Fatalf("Wrap = %v, want an error containing %q", err, c.want)
			}
		})
	}
	// A directory that exists is not refused for being empty.
	if _, _, err := Wrap([]string{"/bin/true"}, Options{Write: []string{dir}}); err != nil {
		t.Fatalf("Wrap of a real directory: %v", err)
	}
}

func TestWrapNoopOffLinux(t *testing.T) {
	if runtime.GOOS == "linux" {
		t.Skip("Linux wraps")
	}
	argv := []string{"/bin/sh", "-c", "true"}
	line, wrapped, err := Wrap(argv, Options{})
	if err != nil || wrapped {
		t.Fatalf("Wrap = %v, %v, %v; want the argv back with false and no error", line, wrapped, err)
	}
	if len(line) != len(argv) || line[0] != argv[0] {
		t.Fatalf("Wrap changed the argv: %v", line)
	}
}

func TestAvailableOffLinux(t *testing.T) {
	if runtime.GOOS == "linux" {
		t.Skip("Linux is probed by TestAvailable")
	}
	b, err := Available()
	if b != None || err == nil {
		t.Fatalf("Available = %v, %v; want None and a reason", b, err)
	}
	if !strings.Contains(err.Error(), runtime.GOOS) {
		t.Errorf("the reason does not name the platform: %v", err)
	}
	if !strings.Contains(err.Error(), "guardrail") {
		t.Errorf("the reason does not say what a grant is: %v", err)
	}
}

func TestAvailable(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("only Linux has a backend")
	}
	b, err := Available()
	if b == None && err == nil {
		t.Fatal("Available = None with no reason")
	}
	if b != None && err != nil {
		t.Fatalf("Available = %v with %v", b, err)
	}
	if b == None {
		t.Logf("no backend here: %v", err)
	}
}

// TestBoundary is the claim, measured through Wrap: a job in the sandbox cannot
// read what it was not given, can read what it was, and the same reads outside
// prove the sandbox and not the file is the difference.
func TestBoundary(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("no boundary to measure outside Linux")
	}
	if b, err := Available(); b != Bwrap {
		t.Skipf("no bubblewrap here: %v", err)
	}
	dir := t.TempDir()
	secret := filepath.Join(dir, "secret.txt")
	grant := filepath.Join(dir, "grant")
	readonly := filepath.Join(dir, "readonly")
	for _, d := range []string{grant, readonly} {
		if err := os.Mkdir(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(secret, []byte("BOUNDARY-SECRET\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(readonly, "ro.txt"), []byte("read-only-here\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	// A link inside the granted tree that names the secret: the sandbox
	// resolves it inside its own root, where that path does not exist.
	if err := os.Symlink(secret, filepath.Join(grant, "esc")); err != nil {
		t.Fatal(err)
	}
	opts := Options{Write: []string{grant}, Read: []string{readonly}}

	// The control: the secret reads outside the sandbox.
	if out, err := os.ReadFile(secret); err != nil || string(out) != "BOUNDARY-SECRET\n" {
		t.Fatalf("the secret does not read on the host: %q %v", out, err)
	}

	// (1) outside the granted set: absent from the root.
	stdout, stderr, err := runIn(t, opts, "/bin/cat", secret)
	if err == nil {
		t.Fatalf("the secret read inside the sandbox: %q", stdout)
	}
	if !isRefusal(stderr) {
		t.Fatalf("the refusal is not one we accept: %q", stderr)
	}
	t.Logf("read outside the grant: %s", strings.TrimSpace(stderr))

	// (2) a link inside the grant does not reach out either.
	stdout, stderr, err = runIn(t, opts, "/bin/cat", filepath.Join(grant, "esc"))
	if err == nil || strings.Contains(stdout, "BOUNDARY-SECRET") {
		t.Fatalf("a link inside the granted root read the secret: %q %q", stdout, stderr)
	}
	t.Logf("read through a link in the grant: %s", strings.TrimSpace(stderr))

	// (3) a path bound read-only is neither writable nor missing.
	if _, stderr, err = runIn(t, opts, "/bin/sh", "-c", "printf x >>"+filepath.Join(readonly, "ro.txt")); err == nil {
		t.Fatal("the read-only mount was writable")
	} else if !strings.Contains(stderr, "Read-only file system") {
		t.Fatalf("the write failed for another reason: %q", stderr)
	}
	t.Logf("write to a read-only bind: %s", strings.TrimSpace(stderr))

	// (4) the granted root is the disk: a write there is a write here.
	stdout, stderr, err = runIn(t, opts, "/bin/sh", "-c",
		"printf written-inside >"+filepath.Join(grant, "new.txt")+" && /bin/cat "+filepath.Join(grant, "new.txt"))
	if err != nil {
		t.Fatalf("writing in the granted root failed: %q %q", stdout, stderr)
	}
	if got, want := strings.TrimSpace(stdout), "written-inside"; got != want {
		t.Fatalf("inside the grant read back %q, want %q", got, want)
	}
	if out, err := os.ReadFile(filepath.Join(grant, "new.txt")); err != nil || strings.TrimSpace(string(out)) != "written-inside" {
		t.Fatalf("the sandbox's write did not land on the host: %q %v", out, err)
	}

	// (5) no network: the sandbox's own namespace has one interface, the
	// loopback, and the host has at least one other, or this proves nothing.
	stdout, _, err = runIn(t, opts, "/bin/cat", "/proc/net/dev")
	if err != nil {
		t.Fatalf("/proc/net/dev inside: %v", err)
	}
	if ifs := interfaces(stdout); len(ifs) != 1 || ifs[0] != "lo" {
		t.Fatalf("the sandbox has interfaces %v, want only lo", ifs)
	}
}

// runIn builds the sandbox for argv and runs it.
func runIn(t *testing.T, opts Options, argv ...string) (stdout, stderr string, err error) {
	t.Helper()
	line, wrapped, err := Wrap(argv, opts)
	if err != nil {
		t.Fatalf("Wrap(%v): %v", argv, err)
	}
	if !wrapped {
		t.Fatalf("Wrap(%v) did not wrap", argv)
	}
	cmd := exec.Command(line[0], line[1:]...)
	var o, e bytes.Buffer
	cmd.Stdout, cmd.Stderr = &o, &e
	err = cmd.Run()
	return o.String(), e.String(), err
}

// isRefusal accepts the ways a rebuilt root says no: the path is not there, or
// the kernel's DAC refuses it. Nothing else counts — a command that failed to
// start is not a boundary.
func isRefusal(stderr string) bool {
	for _, s := range []string{"No such file or directory", "Permission denied", "Operation not permitted"} {
		if strings.Contains(stderr, s) {
			return true
		}
	}
	return false
}

// interfaces reads the names out of /proc/net/dev.
func interfaces(procNetDev string) []string {
	var out []string
	for _, line := range strings.Split(procNetDev, "\n") {
		name, _, ok := strings.Cut(line, ":")
		if !ok || strings.Contains(name, "|") {
			continue
		}
		if name = strings.TrimSpace(name); name != "" {
			out = append(out, name)
		}
	}
	return out
}
