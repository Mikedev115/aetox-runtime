//go:build !windows

package pkg

// Ending a script that overstayed its deadline, with everything it started: the
// shell runs in its own process group, so a single kill of the group reaches
// the build tools it spawned.

import (
	"os/exec"
	"syscall"
)

// killTree ends cmd and everything it started.
func killTree(cmd *exec.Cmd) {
	if cmd == nil || cmd.Process == nil {
		return
	}
	if pgid, err := syscall.Getpgid(cmd.Process.Pid); err == nil {
		_ = syscall.Kill(-pgid, syscall.SIGKILL)
	}
	_ = cmd.Process.Kill()
}
