//go:build !windows

package mcpserver

// The Unix half of run_node's process control: the child leads its own process
// group, a kill takes the whole group, and the peak resident set is the one the
// kernel recorded for the process.

import (
	"bufio"
	"os"
	"strconv"
	"strings"
	"syscall"
)

func procAttr() *syscall.SysProcAttr {
	// The child becomes the leader of a new group, so its own children inherit
	// the group id and one kill reaches all of them.
	return &syscall.SysProcAttr{Setpgid: true}
}

// killTree kills the process group the child leads: its pid is the group id, so
// a job that forks still dies whole.
func killTree(p *os.Process, pid int) error {
	if pid <= 0 {
		if p != nil {
			return p.Kill()
		}
		return nil
	}
	if err := syscall.Kill(-pid, syscall.SIGKILL); err == nil {
		return nil
	}
	if p != nil {
		return p.Kill()
	}
	return nil
}

// peakRSSMB is the process's peak resident set in MB, 0 when it cannot be read.
// VmHWM is the kernel's own high-water mark, so one read is the whole history.
func peakRSSMB(pid int) int64 {
	f, err := os.Open("/proc/" + strconv.Itoa(pid) + "/status")
	if err != nil {
		return 0
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	for s.Scan() {
		line := s.Text()
		if !strings.HasPrefix(line, "VmHWM:") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 2 {
			return 0
		}
		kb, err := strconv.ParseInt(fields[1], 10, 64)
		if err != nil {
			return 0
		}
		return kb / 1024
	}
	return 0
}
