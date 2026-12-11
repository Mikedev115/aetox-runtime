//go:build !windows

package pkg

// Ending a script that overstayed its deadline, with everything it started: the
// shell runs in a process group of its own, so a single kill of that group
// reaches the build tools it spawned.

import (
	"os"
	"os/exec"
	"syscall"
)

// ownProcessGroup puts cmd at the head of a process group of its own, which is
// what lets the deadline end the script with everything it started. Without it
// the script is born into this process's group, and there is no group to signal
// that holds the script and not the installer.
func ownProcessGroup(cmd *exec.Cmd) {
	if cmd == nil {
		return
	}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
}

// scriptKill is what the deadline ends: the started process, and whether this
// process put it at the head of a group of its own. It holds no exec.Cmd: that
// is written by Start and Wait, and the deadline runs on another goroutine.
type scriptKill struct {
	proc     *os.Process
	ownGroup bool
}

// scriptTarget copies out what killTree needs, in the goroutine that ran Start.
func scriptTarget(cmd *exec.Cmd) scriptKill {
	if cmd == nil {
		return scriptKill{}
	}
	return scriptKill{proc: cmd.Process, ownGroup: cmd.SysProcAttr != nil && cmd.SysProcAttr.Setpgid}
}

// killTree ends the script and everything it started.
func killTree(k scriptKill) {
	if k.proc == nil {
		return
	}
	// Only a group this process put the child into is one it may signal, and
	// then the child leads it, so its own pid names the group. Signalling -pid
	// of a group this process does not own reaches the caller itself: on Linux
	// SIGKILL to -pid of the shared group takes the installer down with the
	// script it meant to end.
	if k.ownGroup {
		if err := syscall.Kill(-k.proc.Pid, syscall.SIGKILL); err == nil {
			return
		}
	}
	_ = k.proc.Kill()
}
