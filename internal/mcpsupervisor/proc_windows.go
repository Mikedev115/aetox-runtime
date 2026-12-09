//go:build windows

package mcpsupervisor

import (
	"os/exec"
	"strconv"
	"syscall"
)

// createNewProcessGroup is CREATE_NEW_PROCESS_GROUP from processthreadsapi.h.
// Windows has no SIGKILL for a group, so the tree is stopped with taskkill /T;
// the flag still keeps a Ctrl+C on the console from reaching the children.
const createNewProcessGroup = 0x00000200

func setProcAttr(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: createNewProcessGroup}
}

// killTree stops the child and everything it started. The root is killed first
// and synchronously: TerminateProcess is the only instant stop on Windows, and
// a server that is allocating memory must not keep allocating while taskkill
// starts up (a fixture grew 1.4 GB in the 200 ms that took). taskkill /T then
// sweeps anything the child forked, which is best effort once the root is gone.
func killTree(cmd *exec.Cmd) {
	if cmd.Process == nil {
		return
	}
	pid := strconv.Itoa(cmd.Process.Pid)
	_ = cmd.Process.Kill()
	go exec.Command("taskkill", "/T", "/F", "/PID", pid).Run()
}
