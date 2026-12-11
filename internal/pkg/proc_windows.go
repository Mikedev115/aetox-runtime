//go:build windows

package pkg

// Ending a script that overstayed its deadline. Killing the process the shell
// started leaves whatever it started behind — a build tool, a compiler, a
// watcher — holding the console and the output pipe, so the whole tree goes:
// taskkill /T walks the parent links and /F ends each one.

import (
	"os"
	"os/exec"
	"strconv"
)

// ownProcessGroup leaves cmd as it is: nothing here signals a process group. A
// Windows script is ended by taskkill walking the parent links, which needs no
// group of its own and would not use one.
func ownProcessGroup(cmd *exec.Cmd) {}

// scriptKill is what the deadline ends. It holds no exec.Cmd: that is written
// by Start and Wait, and the deadline runs on another goroutine.
type scriptKill struct {
	proc *os.Process
}

// scriptTarget copies out what killTree needs, in the goroutine that ran Start.
func scriptTarget(cmd *exec.Cmd) scriptKill {
	if cmd == nil {
		return scriptKill{}
	}
	return scriptKill{proc: cmd.Process}
}

// killTree ends the script and everything it started.
func killTree(k scriptKill) {
	if k.proc == nil {
		return
	}
	kill := exec.Command("taskkill", "/T", "/F", "/PID", strconv.Itoa(k.proc.Pid))
	kill.Stdout = nil
	kill.Stderr = nil
	_ = kill.Run()
	_ = k.proc.Kill()
}
