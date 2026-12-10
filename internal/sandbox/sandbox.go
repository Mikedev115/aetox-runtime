// Package sandbox is the Linux boundary this runtime can honestly offer to an
// install lifecycle script: it runs in a mount namespace whose root is rebuilt
// from nothing, so it sees the system directories, the paths it was granted, and
// nothing else.
//
// Why it exists. Inside this runtime a grant is a guardrail: docs/ARENA.md §4
// says in as many words that for a job there is no OS sandbox, that a grant is
// "a guardrail, not a boundary", and that an allowed job can read what the
// process can read — and names this package as the boundary that does exist for
// an install lifecycle script. That is a statement about the in-process
// permission model, not a law of the machine. This package is the other half of
// it. Under bubblewrap the read is refused by the kernel, because the path is
// not in the sandbox's root, or the mount is read-only.
//
// What a rebuilt root hides.
//
//   - Every host path that is not bound in, by absence rather than by a
//     permission check: the command answers "No such file or directory", and
//     no argument to it changes that.
//   - The host's process table: own pid namespace, own /proc.
//   - The network: own network namespace whose only interface is a loopback
//     that is down, unless Options.Net asks for the host's.
//   - Every capability: bubblewrap leaves none in the sandboxed process, and
//     the user namespace it maps holds one uid.
//
// What it does not hide, and the honest limits of a bind root.
//
//   - A granted writable root is the host directory itself, read-write, at its
//     own path. A write inside it is a write to the disk; a write anywhere else
//     fails with EROFS (a read-only bind) or ENOENT (absent), and a write to
//     the sandbox's own tmpfs root succeeds and is discarded when the sandbox
//     exits.
//   - A symlink inside a granted root is resolved inside the sandbox, so it
//     reaches only what the sandbox's root holds: a link to /etc/passwd reads
//     the sandbox's /etc/passwd, and a link to a host path that was not bound
//     in fails with ENOENT. It does not follow a link out. A bind root contains
//     links by containing their targets, never by refusing to walk them.
//   - DAC on the caller's own files. bubblewrap's user namespace maps exactly
//     one uid — the caller's — so inside the sandbox the caller's files are the
//     sandbox's files, and a file the caller owns is readable wherever it is
//     visible. This boundary is which paths exist, not which files the
//     sandbox's uid may read. (Measured, twice, on bubblewrap 0.11.1: see
//     verify/sandbox.sh case S1-a2. Making a caller-owned file unreadable
//     inside needs a second uid in the map, which needs newuidmap and a subuid
//     range that an unprivileged install does not always have.)
//   - The environment, unless Options.Env names it; the wall clock; the
//     hostname (no uts namespace); /sys; the kernel. There is no seccomp filter
//     here, so a kernel bug is a way out and this package makes no promise
//     about one.
//
// On Windows there is no backend and the package says so: Available reports
// None, Wrap hands the argv back unchanged, and the caller knows it is running
// on a guardrail alone. An AppContainer path is a different ticket.
package sandbox

import (
	"errors"
	"fmt"
	"os/exec"
	"runtime"
	"strings"
)

// Backend is what a machine can really do, as a probe found it.
type Backend string

const (
	// Bwrap is bubblewrap: a mount namespace with a rebuilt root, its own pid,
	// network and user namespaces, and no capabilities.
	Bwrap Backend = "bwrap"
	// Unshare is util-linux's unshare: namespaces without a rebuilt root, so
	// the network and the process table can be taken away but the filesystem
	// cannot. A script under it still reads every file the caller can read.
	Unshare Backend = "unshare"
	// None is no backend at all: nothing here can prove a boundary.
	None Backend = "none"
)

// String is the backend's name, which is what a log line should carry.
func (b Backend) String() string { return string(b) }

// Available asks the only question that matters before a boundary is promised:
// can this machine build one, now?
//
// It runs a probe rather than trusting a lookup. A bwrap on PATH proves
// nothing when the kernel refuses unprivileged user namespaces, or an AppArmor
// profile (Ubuntu 24.04's apparmor_restrict_unprivileged_userns) strips the
// capabilities the mount namespace needs: the binary is there and every
// sandboxed command dies with EPERM. So the probe builds the real command line
// and runs it, and a machine that cannot do that answers None with the reason.
//
// Detection order is bwrap, then unshare. Unshare is a weaker answer and says
// so; callers that need the filesystem refused must treat it as no backend.
func Available() (Backend, error) {
	if runtime.GOOS != "linux" {
		// §4 states this sentence for a job and qualifies it for install lifecycle
		// scripts, so the citation names the half that holds. The scripts run under
		// bubblewrap on Linux; the Windows AppContainer is a reachable route nothing
		// in this runtime calls yet (docs/notes/2026-12-11-S3-appcontainer.md).
		return None, fmt.Errorf("no OS sandbox on %s: a grant is a guardrail, not a boundary (docs/ARENA.md §4, \"for a job\")", runtime.GOOS)
	}
	var why []string

	if _, err := exec.LookPath("bwrap"); err != nil {
		why = append(why, "bwrap: not on PATH")
	} else if err := probeBwrap(); err != nil {
		why = append(why, "bwrap: "+err.Error())
	} else {
		return Bwrap, nil
	}

	if _, err := exec.LookPath("unshare"); err != nil {
		why = append(why, "unshare: not on PATH")
	} else if out, err := exec.Command("unshare", "--user", "--map-root-user",
		"--pid", "--fork", "--net", "--", "/bin/true").CombinedOutput(); err != nil {
		why = append(why, "unshare: "+oneLine(out, err))
	} else {
		return Unshare, nil
	}

	return None, fmt.Errorf("no usable Linux backend: %s", strings.Join(why, "; "))
}

// probeBwrap runs the command line Wrap would build, with a command that fails
// unless the root was really rebuilt: /usr and /etc bound, /proc and /dev
// mounted, and an executable reached through them.
func probeBwrap() error {
	line, wrapped, err := wrapBwrap([]string{"/bin/sh", "-c",
		"test -d /usr && test -d /etc && test -d /proc/self && test -d /dev"}, Options{})
	if err != nil {
		return err
	}
	if !wrapped {
		return errors.New("nothing was wrapped")
	}
	out, err := exec.Command(line[0], line[1:]...).CombinedOutput()
	if err != nil {
		return errors.New(oneLine(out, err))
	}
	return nil
}

// oneLine is a failed command's own words on one line: the end of what it
// printed if it printed anything, otherwise the exit error.
func oneLine(out []byte, err error) string {
	s := strings.Join(strings.Fields(string(out)), " ")
	if s == "" {
		return err.Error()
	}
	if len(s) > 200 {
		s = "…" + s[len(s)-200:]
	}
	return s
}
