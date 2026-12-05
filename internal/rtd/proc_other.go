//go:build !linux

package rtd

import "os/exec"

// setProcAttr is a no-op outside Linux; this runtime is built and run on WSL.
func setProcAttr(cmd *exec.Cmd) {}

// kill stops the host process.
func kill(cmd *exec.Cmd) {
	if cmd.Process == nil {
		return
	}
	_ = cmd.Process.Kill()
}
