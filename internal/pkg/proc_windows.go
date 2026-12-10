//go:build windows

package pkg

// Ending a script that overstayed its deadline. Killing the process the shell
// started leaves whatever it started behind — a build tool, a compiler, a
// watcher — holding the console and the output pipe, so the whole tree goes:
// taskkill /T walks the parent links and /F ends each one.

import (
	"os/exec"
	"strconv"
)

// ownProcessGroup leaves cmd as it is: nothing here signals a process group. A
// Windows script is ended by taskkill walking the parent links, which needs no
// group of its own and would not use one.
func ownProcessGroup(cmd *exec.Cmd) {}

// killTree ends cmd and everything it started.
func killTree(cmd *exec.Cmd) {
	if cmd == nil || cmd.Process == nil {
		return
	}
	kill := exec.Command("taskkill", "/T", "/F", "/PID", strconv.Itoa(cmd.Process.Pid))
	kill.Stdout = nil
	kill.Stderr = nil
	_ = kill.Run()
	_ = cmd.Process.Kill()
}
