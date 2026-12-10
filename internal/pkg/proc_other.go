//go:build !windows

package pkg

// Ending a script that overstayed its deadline, with everything it started: the
// shell runs in a process group of its own, so a single kill of that group
// reaches the build tools it spawned.

import (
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

// killTree ends cmd and everything it started.
func killTree(cmd *exec.Cmd) {
	if cmd == nil || cmd.Process == nil {
		return
	}
	// Only a group this process put the child into is one it may signal, and
	// then the child leads it, so its own pid names the group. Signalling -pid
	// of a group this process does not own reaches the caller itself: on Linux
	// SIGKILL to -pid of the shared group takes the installer down with the
	// script it meant to end.
	if cmd.SysProcAttr != nil && cmd.SysProcAttr.Setpgid {
		if err := syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL); err == nil {
			return
		}
	}
	_ = cmd.Process.Kill()
}
