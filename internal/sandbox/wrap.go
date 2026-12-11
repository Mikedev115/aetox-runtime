package sandbox

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

// Options says what a sandboxed job may reach. The zero value gets the system
// directories read-only, no network, and nothing else.
type Options struct {
	// Write lists host paths the job may change: each is bind-mounted
	// read-write at its own path. Everything not named here, in Read, or among
	// the system directories is not in the sandbox at all.
	Write []string

	// Read lists further host paths to bind read-only, at their own paths.
	Read []string

	// Net keeps the host's network namespace. The zero value gets a network
	// namespace of its own, where the only interface is a loopback and it is
	// down, so a job can neither reach out nor be reached.
	Net bool

	// Dir is the working directory inside the sandbox. Empty is /. It has to
	// exist inside the sandbox, which means being inside a grant.
	Dir string

	// Env is the whole environment, in exec.Cmd.Env's "K=V" form. nil passes
	// the caller's environment through, which is what an ad-hoc job wants and
	// what an install script must not be given.
	Env []string
}

// systemDirs are the read-only system directories every sandbox gets, those of
// them the host has. /bin, /sbin, /lib and /lib64 are symlinks on a merged-/usr
// distribution; bubblewrap resolves the source and binds what it names, so
// binding the path is enough and the sandbox's /bin works.
var systemDirs = []string{"/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc"}

// Wrap returns the argv that runs argv inside the boundary, and whether it
// wrapped. On a machine with no backend — Windows, or Linux without bubblewrap
// — it returns argv unchanged and false, and the caller decides whether
// running unconfined is acceptable (an install script has to run either way;
// a model-written script does not).
//
// The line it builds, in order: --die-with-parent so nothing outlives the
// caller; --unshare-pid and --new-session, so the job is pid 1 of its own
// process table and cannot reach the caller's terminal through TIOCSTI;
// --unshare-net unless Net is granted; --tmpfs / to start from an empty root;
// a read-only bind of each system directory that exists; Options.Read, then
// Options.Write; --dev /dev and --proc /proc; --chdir and --clearenv with
// --setenv when asked; then -- and argv.
func Wrap(argv []string, opts Options) ([]string, bool, error) {
	if len(argv) == 0 {
		return nil, false, errors.New("sandbox: no command to wrap")
	}
	if runtime.GOOS != "linux" {
		return argv, false, nil
	}
	return wrapBwrap(argv, opts)
}

// wrapBwrap is Wrap without the platform guess, so Available can build the real
// line for its probe.
func wrapBwrap(argv []string, opts Options) ([]string, bool, error) {
	if len(argv) == 0 {
		return nil, false, errors.New("sandbox: no command to wrap")
	}
	read, err := grants(opts.Read, "read")
	if err != nil {
		return nil, false, err
	}
	write, err := grants(opts.Write, "write")
	if err != nil {
		return nil, false, err
	}

	out := []string{"bwrap", "--die-with-parent", "--unshare-pid", "--new-session"}
	if !opts.Net {
		out = append(out, "--unshare-net")
	}
	out = append(out, "--tmpfs", "/")
	for _, d := range systemDirs {
		if fi, err := os.Stat(d); err != nil || !fi.IsDir() {
			continue
		}
		out = append(out, "--ro-bind", d, d)
	}
	for _, p := range read {
		out = append(out, "--ro-bind", p, p)
	}
	for _, p := range write {
		out = append(out, "--bind", p, p)
	}
	out = append(out, "--dev", "/dev", "--proc", "/proc")

	if opts.Dir != "" {
		if !filepath.IsAbs(opts.Dir) {
			return nil, false, fmt.Errorf("sandbox: working directory %q is not absolute", opts.Dir)
		}
		out = append(out, "--chdir", opts.Dir)
	}
	if opts.Env != nil {
		out = append(out, "--clearenv")
		for _, kv := range opts.Env {
			k, v, ok := strings.Cut(kv, "=")
			if !ok || k == "" {
				return nil, false, fmt.Errorf("sandbox: environment entry %q is not K=V", kv)
			}
			out = append(out, "--setenv", k, v)
		}
	}

	out = append(out, "--")
	return append(out, argv...), true, nil
}

// grants checks the paths before bubblewrap does, because a grant that names a
// path the host does not have is a mistake in the caller, not a sandbox that
// failed to start. Each path must be absolute and present, and no grant may be
// the host root: binding / read-write over the rebuilt root leaves nothing to
// be a boundary.
func grants(paths []string, kind string) ([]string, error) {
	seen := make(map[string]bool, len(paths))
	out := make([]string, 0, len(paths))
	for _, p := range paths {
		if !filepath.IsAbs(p) {
			return nil, fmt.Errorf("sandbox: %s grant %q is not absolute", kind, p)
		}
		p = filepath.Clean(p)
		if p == "/" {
			return nil, fmt.Errorf("sandbox: %s grant / would bind the host root over the rebuilt root — that is not a boundary", kind)
		}
		if _, err := os.Lstat(p); err != nil {
			return nil, fmt.Errorf("sandbox: %s grant %q: %w", kind, p, err)
		}
		if seen[p] {
			continue
		}
		seen[p] = true
		out = append(out, p)
	}
	return out, nil
}
