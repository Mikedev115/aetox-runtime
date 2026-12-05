//go:build linux

package rtd

import (
	"os/exec"
	"syscall"
)

// setProcAttr puts the host in its own process group so a kill reaches
// everything it started.
func setProcAttr(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
}

// kill rejects the host's process group; fall back to the process alone.
func kill(cmd *exec.Cmd) {
	if cmd.Process == nil {
		return
	}
	if err := syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL); err != nil {
		_ = cmd.Process.Kill()
	}
}
